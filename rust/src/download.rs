//! Background downloader: HLS (segments decrypted and appended in order to one file, see
//! `write_plan`) and progressive MP4. Tasks persist in downloads.json.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use serde::{Deserialize, Serialize};

use crate::adskip;
use crate::engine::{self, VideoSource};
use crate::host::{self, info, JoinHandle};
use crate::http::{self, url_resolve};
use crate::rule;
use crate::storage;
use crate::sync::{Condvar, Lazy, Mutex};
use crate::ts;
use crate::util::{ext_of, fnv1a, split_lines};

pub const QUEUED: i32 = 0;
pub const RESOLVING: i32 = 1;
pub const RUNNING: i32 = 2;
pub const PAUSED: i32 = 3;
pub const DONE: i32 = 4;
pub const FAILED: i32 = 5;

/// Field names match downloads.json from the C++ version.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: String, // hash of rule + episode URL
    #[serde(rename = "rule")]
    pub rule_name: String,
    pub title: String,
    #[serde(rename = "episode")]
    pub episode_name: String,
    #[serde(rename = "url")]
    pub episode_url: String,
    pub state: i32,
    pub error: String,
    #[serde(rename = "done")]
    pub segments_done: i32,
    #[serde(rename = "total")]
    pub segments_total: i32,
    pub bytes: u64,
    #[serde(skip)]
    pub speed: u64, // bytes/s while running
    #[serde(skip)]
    pub merging: bool, // converting an old download
    // HLS progress inside video{part_ext}.part: bytes valid on disk and the timestamp state there.
    #[serde(default)]
    pub written: u64,
    #[serde(default)]
    pub part_ext: String,
    #[serde(default)]
    pub clock: ts::Fixer,
    #[serde(default)]
    pub ts_fixed: bool, // timestamps already continuous (all downloads from this version on)
    #[serde(rename = "file")]
    pub local_file: String, // video.ts / video.mp4 once done (index.m3u8 when segments could not be joined)
    #[serde(rename = "created")]
    pub created_at: i64,
    // Detail page of the source the episode came from: offline playback records history under
    // it (empty for downloads made before this field existed).
    #[serde(default)]
    pub detail: String,
    // Ads left out (indexes in the full playlist), decided once so a resumed download keeps
    // the same segment list.
    #[serde(default)]
    pub ads: Vec<u32>,
    #[serde(default)]
    pub ads_checked: bool,
}

impl Task {
    pub fn progress(&self) -> f64 {
        if self.state == DONE {
            return 1.0;
        }
        if self.segments_total <= 0 {
            return 0.0;
        }
        self.segments_done as f64 / self.segments_total as f64
    }

    pub fn state_text(&self) -> String {
        let pct = format!("{}%", (self.progress() * 100.0) as i32);
        let size = format!("{:.1} MB", self.bytes as f64 / 1048576.0);
        if self.merging {
            let done = if self.segments_total > 0 { self.segments_done * 100 / self.segments_total } else { 0 };
            return format!("整理中 {done}%");
        }
        match self.state {
            QUEUED => String::from("等待中"),
            RESOLVING => String::from("解析地址…"),
            RUNNING => {
                let mut r = format!("下载中 {pct} · {size}");
                if self.speed > 0 {
                    if self.speed >= 1048576 {
                        r += &format!(" · {:.1} MB/s", self.speed as f64 / 1048576.0);
                    } else {
                        r += &format!(" · {} KB/s", self.speed / 1024);
                    }
                }
                r
            }
            PAUSED => format!("已暂停 {pct}"),
            DONE => format!("已完成 · {size}"),
            FAILED => format!("失败：{}", self.error),
            _ => String::new(),
        }
    }
}

pub fn make_id(rule_name: &str, episode_url: &str) -> String {
    fnv1a(&format!("{rule_name}|{episode_url}"))
}

/// ASCII-only folders: creating folders with CJK names fails on the Switch SD card.
/// Titles and episode names live in downloads.json.
pub fn task_dir(t: &Task) -> String {
    storage::data_path(&format!("downloads/{}/{}", fnv1a(&t.title), t.id))
}

struct State {
    list: Vec<Task>,
    current_id: String,
    merge_tried: Vec<String>, // ids whose old-style playlist was already tried this run
}

struct Manager {
    state: Mutex<State>,
    cv: Condvar,
    running: AtomicBool,
    thread: Mutex<Option<JoinHandle>>,
}

/// Local files open in a player: ad removal leaves them alone (an open file cannot be
/// replaced on the Switch).
static PLAYING: Lazy<Mutex<Vec<String>>> = Lazy::new(|| Mutex::new(Vec::new()));

pub fn set_playing(path: &str) {
    if !path.is_empty() {
        PLAYING.lock().push(String::from(path));
    }
}

/// Forgets one `set_playing(path)`.
pub fn stop_playing(path: &str) {
    let mut p = PLAYING.lock();
    if let Some(i) = p.iter().position(|x| x == path) {
        p.remove(i);
    }
}

fn is_playing(path: &str) -> bool {
    !path.is_empty() && PLAYING.lock().iter().any(|x| x == path)
}

/// A video is playing (any source). Playback and downloads share the app's memory: on the
/// Switch, 12 segment connections next to the hardware decoder ran the GPU out of memory and
/// mpv crashed. While this is set, downloads use at most `PLAYBACK_CONNECTIONS` connections and
/// idle tidying (which reads whole files) waits.
static PLAYBACK: AtomicBool = AtomicBool::new(false);
const PLAYBACK_CONNECTIONS: usize = 2;

pub fn set_playback(on: bool) {
    if PLAYBACK.swap(on, SeqCst) != on {
        info!("download: playback {}, segment connections {}", if on { "on" } else { "off" }, if on { "capped" } else { "restored" });
    }
}

fn playback() -> bool {
    PLAYBACK.load(SeqCst)
}

static M: Lazy<Manager> = Lazy::new(|| Manager {
    state: Mutex::new(State { list: Vec::new(), current_id: String::new(), merge_tried: Vec::new() }),
    cv: Condvar::new(),
    running: AtomicBool::new(false),
    thread: Mutex::new(None),
});

fn save(st: &State) {
    let text = serde_json::to_string_pretty(&st.list).unwrap_or_default();
    storage::write_file(&storage::data_path("downloads.json"), text.as_bytes());
}

fn load() {
    let mut st = M.state.lock();
    st.list.clear();
    let Some(text) = storage::read_string(&storage::data_path("downloads.json")) else { return };
    let Ok(list) = serde_json::from_str::<Vec<Task>>(&text) else { return };
    let root = storage::data_path("downloads/");
    let mut rebased = 0;
    for mut t in list {
        // Paths saved under another data folder (sdmc:/switch/KazumiNX/... before the VidFox
        // rename) point nowhere now; the files were moved with the folder into task_dir.
        if !t.id.is_empty() && !t.local_file.is_empty() && !t.local_file.starts_with(&root) {
            if let Some(name) = t.local_file.rsplit('/').next().filter(|n| !n.is_empty()) {
                t.local_file = format!("{}/{name}", task_dir(&t));
                rebased += 1;
            }
        }
        // Interrupted tasks go back to the queue.
        if t.state == RUNNING || t.state == RESOLVING {
            t.state = QUEUED;
        }
        // Older versions failed to create CJK-named folders on the Switch; retry those.
        if t.state == FAILED && t.error.starts_with("无法创建目录") {
            t.state = QUEUED;
            t.error.clear();
        }
        if !t.id.is_empty() {
            st.list.push(t);
        }
    }
    if rebased > 0 {
        info!("downloads: {rebased} saved file paths moved to {root}");
        save(&st);
    }
}

pub fn start() {
    if M.running.swap(true, SeqCst) {
        return;
    }
    load();
    *M.thread.lock() = Some(host::spawn(256 * 1024, worker));
}

pub fn stop() {
    if !M.running.swap(false, SeqCst) {
        return;
    }
    // Abort transfers in flight so quitting does not wait for a slow server.
    http::abort_all();
    M.cv.notify_all();
    let t = M.thread.lock().take();
    if let Some(t) = t {
        t.join();
    }
}

/// False if the episode is already queued or downloaded.
pub fn enqueue(rule_name: &str, title: &str, episode_name: &str, episode_url: &str) -> bool {
    enqueue_from(rule_name, "", title, episode_name, episode_url)
}

/// `enqueue`, remembering the source's detail page (`detail_url`) for offline history.
pub fn enqueue_from(rule_name: &str, detail_url: &str, title: &str, episode_name: &str, episode_url: &str) -> bool {
    let mut st = M.state.lock();
    let id = make_id(rule_name, episode_url);
    if let Some(t) = st.list.iter_mut().find(|t| t.id == id) {
        let mut changed = false;
        if t.detail.is_empty() && !detail_url.is_empty() {
            t.detail = String::from(detail_url);
            changed = true;
        }
        let requeue = t.state == FAILED || t.state == PAUSED;
        if requeue {
            t.state = QUEUED;
            t.error.clear();
        }
        if requeue || changed {
            save(&st);
        }
        if requeue {
            M.cv.notify_all();
        }
        return requeue;
    }
    st.list.push(Task {
        id,
        rule_name: String::from(rule_name),
        title: String::from(title),
        episode_name: String::from(episode_name),
        episode_url: String::from(episode_url),
        created_at: host::unix_secs(),
        detail: String::from(detail_url),
        ..Default::default()
    });
    save(&st);
    M.cv.notify_all();
    true
}

pub fn pause(id: &str) {
    let mut st = M.state.lock();
    for t in st.list.iter_mut().filter(|t| t.id == id && t.state != DONE) {
        t.state = PAUSED;
    }
    save(&st);
}

pub fn resume(id: &str) {
    let mut st = M.state.lock();
    for t in st.list.iter_mut().filter(|t| t.id == id && (t.state == PAUSED || t.state == FAILED)) {
        t.state = QUEUED;
        t.error.clear();
    }
    save(&st);
    M.cv.notify_all();
}

pub fn toggle(id: &str) {
    let state = M.state.lock().list.iter().find(|t| t.id == id).map(|t| t.state);
    match state {
        Some(PAUSED) | Some(FAILED) => resume(id),
        Some(DONE) | None => {}
        Some(_) => pause(id),
    }
}

/// Removes the task and deletes its files.
pub fn remove(id: &str) {
    let dir = {
        let mut st = M.state.lock();
        let Some(i) = st.list.iter().position(|t| t.id == id) else { return };
        let t = st.list.remove(i);
        save(&st);
        // Downloads made by older versions live in a name-based folder next to their file.
        match t.local_file.rfind('/') {
            Some(slash) if !t.local_file.is_empty() => String::from(&t.local_file[..slash]),
            _ => task_dir(&t),
        }
    };
    // If the worker is on this task it notices at its next cancellation check.
    storage::remove_tree(&dir);
}

/// Batch operation on one anime's tasks ("" = all anime): "pause", "resume",
/// "delete_done", "delete_failed" or "delete_all". Returns how many tasks it touched.
pub fn batch(title: &str, op: &str) -> usize {
    let ids: Vec<(String, i32)> = {
        let st = M.state.lock();
        st.list.iter().filter(|t| title.is_empty() || t.title == title).map(|t| (t.id.clone(), t.state)).collect()
    };
    let mut n = 0;
    for (id, state) in ids {
        let hit = match op {
            "pause" => state == QUEUED || state == RESOLVING || state == RUNNING,
            "resume" => state == PAUSED || state == FAILED,
            "delete_done" => state == DONE,
            "delete_failed" => state == FAILED,
            "delete_all" => true,
            _ => false,
        };
        if !hit {
            continue;
        }
        match op {
            "pause" => pause(&id),
            "resume" => resume(&id),
            _ => remove(&id),
        }
        n += 1;
    }
    n
}

/// Tests: mark a task finished (no worker runs in tests).
#[cfg(test)]
pub fn test_finish(id: &str, file: &str) {
    let mut st = M.state.lock();
    if let Some(t) = st.list.iter_mut().find(|t| t.id == id) {
        t.state = DONE;
        t.local_file = String::from(file);
    }
}

pub fn tasks() -> Vec<Task> {
    M.state.lock().list.clone()
}

/// Local playable file for an episode, or "" when not downloaded.
pub fn local_file_for(rule_name: &str, episode_url: &str) -> String {
    let id = make_id(rule_name, episode_url);
    let mut st = M.state.lock();
    match st.list.iter().position(|t| t.id == id && t.state == DONE) {
        Some(i) => playable_at(&mut st, i),
        None => String::new(),
    }
}

/// The playable file of finished task `i` (lock held), or "". A saved path that no longer
/// exists is repaired from the video in the task's own folder (and saved), so a stale path
/// never hides a download that is still on the SD card.
fn playable_at(st: &mut State, i: usize) -> String {
    let t = &st.list[i];
    if !t.local_file.is_empty() && storage::file_exists(&t.local_file) {
        return t.local_file.clone();
    }
    let dir = task_dir(t);
    for ext in [".ts", ".mp4"] {
        let p = format!("{dir}/video{ext}");
        if storage::file_exists(&p) {
            st.list[i].local_file = p.clone();
            save(st);
            return p;
        }
    }
    String::new()
}

/// A finished download of this episode: this source's, else the same title's with the same
/// episode URL or episode name (downloaded from another source).
pub fn local_file_for_episode(rule_name: &str, episode_url: &str, title: &str, episode_name: &str) -> String {
    let f = local_file_for(rule_name, episode_url);
    if !f.is_empty() {
        return f;
    }
    find_done_episode(title, episode_url, episode_name).map(|t| t.local_file).unwrap_or_default()
}

/// The playable file of a finished task. Repairs a stale `local_file` (the data folder was
/// moved on the KazumiNX -> VidFox rename, or an older build saved a different path) by looking
/// for the joined video in the task's own folder. Returns "" when there is no file at all.
pub fn repair_local_file(id: &str) -> String {
    let mut st = M.state.lock();
    match st.list.iter().position(|t| t.id == id && t.state == DONE) {
        Some(i) => playable_at(&mut st, i),
        None => String::new(),
    }
}

/// The finished download of an episode of `title`, by URL first, then by name. The returned
/// task's `local_file` is the repaired, existing file.
pub fn find_done_episode(title: &str, episode_url: &str, episode_name: &str) -> Option<Task> {
    let mut st = M.state.lock();
    let name = episode_name.trim();
    let by_url: Vec<usize> = (0..st.list.len())
        .filter(|&i| { let t = &st.list[i]; t.title == title && t.state == DONE && !episode_url.is_empty() && t.episode_url == episode_url })
        .collect();
    let by_name: Vec<usize> = (0..st.list.len())
        .filter(|&i| { let t = &st.list[i]; t.title == title && t.state == DONE && !name.is_empty() && t.episode_name.trim() == name })
        .collect();
    for i in by_url.into_iter().chain(by_name) {
        if !playable_at(&mut st, i).is_empty() {
            return Some(st.list[i].clone());
        }
    }
    None
}

/// The first finished download of `title` whose file is still there.
pub fn first_done_of(title: &str) -> Option<Task> {
    let mut st = M.state.lock();
    let ids: Vec<usize> = (0..st.list.len()).filter(|&i| st.list[i].title == title && st.list[i].state == DONE).collect();
    for i in ids {
        if !playable_at(&mut st, i).is_empty() {
            return Some(st.list[i].clone());
        }
    }
    None
}

fn cancelled(id: &str) -> bool {
    let st = M.state.lock();
    let from_worker = id == st.current_id;
    if from_worker && !M.running.load(SeqCst) {
        return true; // shutting down
    }
    match st.list.iter().find(|t| t.id == id) {
        Some(t) => t.state == PAUSED,
        None => from_worker, // removed while the worker had it; direct calls are never cancelled
    }
}

fn update(t: &Task) {
    let mut st = M.state.lock();
    let mut persist = false;
    for x in st.list.iter_mut().filter(|x| x.id == t.id) {
        if x.state == PAUSED && t.state != DONE {
            return;
        }
        persist = t.segments_done / 25 != x.segments_done / 25; // keep progress across restarts
        *x = t.clone();
    }
    if persist {
        save(&st);
    }
}

fn worker() {
    while M.running.load(SeqCst) {
        let mut task = {
            let mut st = M.state.lock();
            if !st.list.iter().any(|t| t.state == QUEUED) {
                st = M.cv.wait_timeout(st, 2000);
            }
            if !M.running.load(SeqCst) {
                break;
            }
            let Some(t) = st.list.iter_mut().find(|t| t.state == QUEUED) else {
                if playback() {
                    continue; // tidying reads whole files: not while a video plays
                }
                // Idle: tidy downloads made by older versions, one per pass: playlists of
                // segment files become one file; joined .ts files get continuous timestamps.
                let old = st.list.iter().find(|t| {
                    t.state == DONE
                        && !st.merge_tried.contains(&t.id)
                        && !is_playing(&t.local_file)
                        && (t.local_file.ends_with(".m3u8")
                            || (t.local_file.ends_with(".ts") && !t.ts_fixed))
                });
                if let Some(t) = old.cloned() {
                    st.merge_tried.push(t.id.clone());
                    drop(st);
                    let mut t = t;
                    let r = if t.local_file.ends_with(".m3u8") {
                        convert_playlist(&mut t)
                    } else {
                        fix_ts_file(&mut t)
                    };
                    if let Err(e) = r {
                        host::warning!("download: tidying {} failed: {e}", t.id);
                    }
                    let st = M.state.lock();
                    save(&st);
                }
                continue;
            };
            t.state = RESOLVING;
            let task = t.clone();
            st.current_id = task.id.clone();
            task
        };

        let result = match rule::find(&task.rule_name) {
            None => Err(format!("规则不存在：{}", task.rule_name)),
            Some(r) => engine::resolve(&r, &task.episode_url).and_then(|src| {
                task.state = RUNNING;
                update(&task);
                info!("download: {} {} -> {}", task.title, task.episode_name, src.url);
                download_source(&mut task, &src)
            }),
        };
        if cancelled(&task.id) {
            let mut st = M.state.lock();
            st.current_id.clear();
            save(&st);
            continue;
        }
        match result {
            Ok(()) => {
                task.state = DONE;
                task.error.clear();
            }
            Err(e) => {
                host::warning!("download failed: {} {}: {e}", task.title, task.episode_name);
                task.state = FAILED;
                task.error = e;
            }
        }
        update(&task);
        let mut st = M.state.lock();
        st.current_id.clear();
        save(&st);
    }
}

/// Synchronous download of a resolved source into the task folder (worker and CLI).
pub fn download_source(task: &mut Task, src: &VideoSource) -> Result<(), String> {
    let dir = task_dir(task);
    if let Err(e) = storage::make_dirs(&dir) {
        return Err(format!("无法创建目录（{}）{dir}", host::strerror(e)));
    }
    if !src.hls {
        return download_mp4(task, src, &dir);
    }
    download_hls(task, src, &dir)
}

fn download_mp4(task: &mut Task, src: &VideoSource, dir: &str) -> Result<(), String> {
    let out = format!("{dir}/video{}", ext_of(&src.url, ".mp4"));
    task.segments_total = 1000;
    let mut last_push = host::now_ms();
    let mut last_bytes = 0u64;
    let id = task.id.clone();
    let mut t = task.clone();
    let r = http::download_file(&src.url, &src.headers(), &out, &mut |now, total| {
        t.bytes = now;
        if total > 0 {
            t.segments_done = (now * 1000 / total) as i32;
        }
        let ms = host::now_ms();
        if ms - last_push > 500 {
            let dt = (ms - last_push) as f64 / 1000.0;
            if last_bytes > 0 && now >= last_bytes {
                t.speed = ((now - last_bytes) as f64 / dt) as u64;
            }
            last_bytes = now;
            last_push = ms;
            update(&t);
        }
        !cancelled(&id)
    });
    task.bytes = t.bytes;
    task.segments_done = t.segments_done;
    task.speed = 0;
    r?;
    task.local_file = out;
    task.segments_done = task.segments_total;
    Ok(())
}

pub(crate) fn attr_value(line: &str, key: &str) -> String {
    let pat = format!("{key}=");
    let Some(p) = line.find(&pat) else { return String::new() };
    let rest = &line[p + pat.len()..];
    if let Some(q) = rest.strip_prefix('"') {
        return String::from(&q[..q.find('"').unwrap_or(q.len())]);
    }
    String::from(&rest[..rest.find(',').unwrap_or(rest.len())])
}

// ---------- HLS: segments written straight into one file ---------------------------------------
//
// Segments are fetched a few at a time and appended in order to video.ts.part (decrypted,
// with fake image headers removed and timestamps made continuous), so a finished download
// is already one file: no separate join pass. `written` / `segments_done` / `clock` record
// how far the file is valid, so an interrupted download truncates and continues.

fn parse_hex16(s: &str) -> Option<[u8; 16]> {
    let h = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    if h.is_empty() || h.len() > 32 {
        return None;
    }
    Some(u128::from_str_radix(h, 16).ok()?.to_be_bytes())
}

/// AES-128-CBC with PKCS#7 padding, in place.
pub(crate) fn aes128_cbc_decrypt(key: &[u8; 16], iv: [u8; 16], data: &mut Vec<u8>) -> Result<(), String> {
    use aes::cipher::{generic_array::GenericArray, BlockDecrypt, KeyInit};
    if data.is_empty() || data.len() % 16 != 0 {
        return Err(String::from("加密分片长度不对"));
    }
    let c = aes::Aes128::new(GenericArray::from_slice(key));
    let mut prev = iv;
    for chunk in data.chunks_exact_mut(16) {
        let mut cur = [0u8; 16];
        cur.copy_from_slice(chunk);
        c.decrypt_block(GenericArray::from_mut_slice(chunk));
        for (b, p) in chunk.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        prev = cur;
    }
    let pad = *data.last().unwrap() as usize;
    if pad == 0 || pad > 16 || !data[data.len() - pad..].iter().all(|&b| b as usize == pad) {
        return Err(String::from("解密失败（密钥不对）"));
    }
    data.truncate(data.len() - pad);
    Ok(())
}

struct Seg {
    src: String, // URL, or a local path when converting an old download
    key: Option<([u8; 16], [u8; 16])>,
    key_uri: String,
    dur: f64,   // EXTINF
    disc: bool, // #EXT-X-DISCONTINUITY before it
}

struct Plan {
    segs: Vec<Seg>,
    init: Option<Vec<u8>>, // fMP4 init section
    init_uri: String,
    first_ext: String,
    vod: bool, // has #EXT-X-ENDLIST
}

/// Parses a media playlist. `resolve` turns a URI into a segment source, `load` fetches a
/// key or init section.
fn parse_plan(text: &str, resolve: &dyn Fn(&str) -> String, load: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Plan, String> {
    let mut segs = Vec::new();
    let mut init: Option<(String, Vec<u8>)> = None;
    let mut key: Option<([u8; 16], Option<[u8; 16]>)> = None;
    let mut keys: Vec<(String, [u8; 16])> = Vec::new();
    let mut key_uri = String::new();
    let mut seq: u128 = 0;
    let mut first_ext = String::new();
    let mut dur = 0.0;
    let mut disc = false;
    let mut vod = false;
    for line in split_lines(text) {
        if let Some(v) = line.strip_prefix("#EXTINF:") {
            dur = v.split(',').next().unwrap_or("").trim().parse().unwrap_or(0.0);
        } else if line.starts_with("#EXT-X-DISCONTINUITY") && !line.starts_with("#EXT-X-DISCONTINUITY-") {
            disc = true;
        } else if line.starts_with("#EXT-X-ENDLIST") {
            vod = true;
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = v.trim().parse().unwrap_or(0);
        } else if line.starts_with("#EXT-X-KEY") {
            match attr_value(line, "METHOD").as_str() {
                "NONE" => key = None,
                "AES-128" => {
                    let uri = resolve(&attr_value(line, "URI"));
                    let k = match keys.iter().find(|(u, _)| *u == uri) {
                        Some((_, k)) => *k,
                        None => {
                            let k: [u8; 16] = load(&uri)?.as_slice().try_into().map_err(|_| String::from("密钥长度不对"))?;
                            keys.push((uri.clone(), k));
                            k
                        }
                    };
                    let iv = attr_value(line, "IV");
                    let iv = if iv.is_empty() { None } else { Some(parse_hex16(&iv).ok_or_else(|| String::from("IV 无效"))?) };
                    key = Some((k, iv));
                    key_uri = uri;
                }
                m => return Err(format!("不支持的加密：{m}")),
            }
        } else if line.starts_with("#EXT-X-MAP") {
            if !attr_value(line, "BYTERANGE").is_empty() {
                return Err(String::from("不支持 BYTERANGE"));
            }
            let uri = resolve(&attr_value(line, "URI"));
            match &init {
                Some((u, _)) if *u != uri => return Err(String::from("有多个 init 分片")),
                Some(_) => {}
                None => init = Some((uri.clone(), load(&uri)?)),
            }
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            return Err(String::from("不支持 BYTERANGE"));
        } else if !line.is_empty() && !line.starts_with('#') {
            if first_ext.is_empty() {
                first_ext = ext_of(line, ".ts");
            }
            let k = key.map(|(k, iv)| (k, iv.unwrap_or_else(|| (seq + segs.len() as u128).to_be_bytes())));
            let ku = if k.is_some() { key_uri.clone() } else { String::new() };
            segs.push(Seg { src: resolve(line), key: k, key_uri: ku, dur, disc });
            dur = 0.0;
            disc = false;
        }
    }
    if segs.is_empty() {
        return Err(String::from("m3u8 没有分片"));
    }
    let init_uri = init.as_ref().map(|(u, _)| u.clone()).unwrap_or_default();
    Ok(Plan { segs, init: init.map(|(_, d)| d), init_uri, first_ext, vod })
}

/// Fetches segments in parallel into a small reorder window.
struct Fetcher {
    srcs: Vec<String>,
    local: bool,
    headers: http::Headers,
    task_id: String,
    window: usize,
    next: AtomicUsize,
    written: AtomicUsize, // segments already handed to the writer
    ready: Mutex<BTreeMap<usize, Vec<u8>>>,
    bytes: AtomicU64,
    failed: AtomicBool,
    first_err: Mutex<String>,
    // Connections in use. New connections refused at connect / TLS time (on the Switch: the
    // system SSL context is full) lower `limit` instead of failing the episode.
    limit: AtomicUsize,
    active: AtomicUsize,
}

/// Errors where the connection could not be set up, so fewer parallel connections may help.
fn connect_error(e: &str) -> bool {
    e.starts_with("SSL connect error") || e.starts_with("Couldn't connect")
}

impl Fetcher {
    fn fail(&self, e: String) {
        self.failed.store(true, SeqCst);
        let mut fe = self.first_err.lock();
        if fe.is_empty() {
            *fe = e;
        }
    }

    fn get(&self, i: usize) -> Result<Vec<u8>, String> {
        if self.local {
            return storage::read_file(&self.srcs[i]).ok_or_else(|| format!("缺少分片 {}", self.srcs[i]));
        }
        let mut last = String::new();
        let mut attempt = 0u32;
        let mut stepped_down = 0;
        while attempt < 5 {
            if self.failed.load(SeqCst) {
                break;
            }
            let limit = self.limit.load(SeqCst);
            if attempt > 0 {
                host::sleep_ms(attempt * 1000);
            }
            let mut req = http::Request::get(&self.srcs[i]);
            req.headers = self.headers.clone();
            req.timeout_sec = 120;
            // A retry gets its own new connection: the pooled one may be what broke.
            req.fresh = attempt > 0;
            let res = http::fetch(&req);
            if res.ok() {
                if attempt > 0 {
                    info!("download: segment {}/{} ok on attempt {}", i + 1, self.srcs.len(), attempt + 1);
                }
                return Ok(res.body);
            }
            host::warning!(
                "download: segment {}/{} attempt {} failed: {} ({})",
                i + 1,
                self.srcs.len(),
                attempt + 1,
                res.error,
                self.srcs[i]
            );
            // 4xx (other than timeout / rate limit) will not change on retry.
            let permanent = res.error.starts_with("HTTP 4") && res.error != "HTTP 408" && res.error != "HTTP 429";
            // Too many connections: one fewer for the rest of this download, and this try
            // does not count (only one of the workers failing together lowers it).
            if connect_error(&res.error)
                && limit > 1
                && stepped_down < 8
                && self.limit.compare_exchange(limit, limit - 1, SeqCst, SeqCst).is_ok()
            {
                host::warning!("download: connections refused, now {} segments at once", limit - 1);
                stepped_down += 1;
                last = res.error;
                attempt = attempt.max(1); // keep the pause and the fresh connection
                continue;
            }
            last = res.error;
            if permanent {
                break;
            }
            attempt += 1;
        }
        Err(last)
    }

    fn run(&self) {
        loop {
            let i = self.next.fetch_add(1, SeqCst);
            if i >= self.srcs.len() {
                return;
            }
            // Stay within the window so memory stays bounded.
            while i >= self.written.load(SeqCst) + self.window {
                if self.failed.load(SeqCst) {
                    return;
                }
                host::sleep_ms(20);
            }
            if self.failed.load(SeqCst) || cancelled(&self.task_id) {
                self.fail(String::from("已取消"));
                return;
            }
            // Wait for a connection slot (the limit can drop while downloading).
            loop {
                let a = self.active.load(SeqCst);
                let mut limit = self.limit.load(SeqCst);
                if playback() && !self.local {
                    limit = limit.min(PLAYBACK_CONNECTIONS);
                }
                if a < limit && self.active.compare_exchange(a, a + 1, SeqCst, SeqCst).is_ok() {
                    break;
                }
                if self.failed.load(SeqCst) {
                    return;
                }
                host::sleep_ms(20);
            }
            let got = self.get(i);
            self.active.fetch_sub(1, SeqCst);
            match got {
                Ok(d) => {
                    self.bytes.fetch_add(d.len() as u64, SeqCst);
                    self.ready.lock().insert(i, d);
                }
                Err(e) => {
                    self.fail(format!("分片 {}/{}：{e}", i + 1, self.srcs.len()));
                    return;
                }
            }
        }
    }
}

/// Appends the plan's segments to `{dir}/video{ext}.part` from `task.segments_done` on and
/// renames it when complete. `local`: segments are files (converting an old download).
fn write_plan(task: &mut Task, plan: Plan, dir: &str, headers: http::Headers, local: bool) -> Result<(), String> {
    let total = plan.segs.len();
    task.segments_total = total as i32;
    // Resume only a consistent partial file of the same kind.
    let resumable = task.segments_done > 0
        && (task.segments_done as usize) < total
        && !task.part_ext.is_empty()
        && storage::file_size(&format!("{dir}/video{}.part", task.part_ext)) >= task.written as i64
        && host::truncate(&format!("{dir}/video{}.part", task.part_ext), task.written);
    if !resumable {
        task.segments_done = 0;
        task.written = 0;
        task.clock = ts::Fixer::default();
        task.part_ext.clear();
    }
    let start = task.segments_done as usize;
    let mut file: Option<host::File> = None;
    if resumable {
        file = host::File::open(&format!("{dir}/video{}.part", task.part_ext), "ab");
        if file.is_none() {
            return Err(String::from("无法写入下载文件"));
        }
    }

    let workers = if local {
        1
    } else if crate::pool::low_resource() {
        2
    } else {
        crate::stores::download_workers() as usize
    };
    let fetcher = Arc::new(Fetcher {
        srcs: plan.segs.iter().map(|s| s.src.clone()).collect(),
        local,
        headers,
        task_id: task.id.clone(),
        window: workers + 4,
        limit: AtomicUsize::new(workers),
        active: AtomicUsize::new(0),
        next: AtomicUsize::new(start),
        written: AtomicUsize::new(start),
        ready: Mutex::new(BTreeMap::new()),
        bytes: AtomicU64::new(0),
        failed: AtomicBool::new(false),
        first_err: Mutex::new(String::new()),
    });
    let threads: Vec<JoinHandle> = (0..workers)
        .map(|_| {
            let f = fetcher.clone();
            host::spawn(256 * 1024, move || f.run())
        })
        .collect();

    let mut fixer = task.clock.clone();
    let mut last = host::now_ms();
    let mut last_bytes = 0u64;
    let mut speed = 0f64;
    let mut result: Result<(), String> = Ok(());
    let mut i = start;
    while i < total {
        let data = fetcher.ready.lock().remove(&i);
        let Some(mut data) = data else {
            if fetcher.failed.load(SeqCst) {
                result = Err(fetcher.first_err.lock().clone());
                break;
            }
            host::sleep_ms(10);
            continue;
        };
        let step = (|| -> Result<(), String> {
            if let Some((k, iv)) = &plan.segs[i].key {
                aes128_cbc_decrypt(k, *iv, &mut data).map_err(|e| format!("分片 {}：{e}", i + 1))?;
            }
            if task.part_ext.is_empty() {
                task.part_ext = if plan.init.is_some() {
                    String::from(".mp4")
                } else if ts::find_start(&data).is_some() {
                    String::from(".ts")
                } else {
                    plan.first_ext.clone()
                };
            }
            let mut body: &mut [u8] = &mut data;
            if task.part_ext == ".ts" {
                let s = ts::find_start(body).ok_or_else(|| format!("分片 {} 不是 TS", i + 1))?;
                let len = (body.len() - s) / ts::PACKET * ts::PACKET;
                body = &mut body[s..s + len];
                fixer.fix(body);
            }
            if file.is_none() {
                let mut f = host::File::open(&format!("{dir}/video{}.part", task.part_ext), "wb")
                    .ok_or_else(|| String::from("无法写入下载文件"))?;
                if let Some(init) = &plan.init {
                    if !f.write_all(init) {
                        return Err(String::from("写入失败（空间不足？）"));
                    }
                    task.written += init.len() as u64;
                }
                file = Some(f);
            }
            if !file.as_mut().unwrap().write_all(body) {
                return Err(String::from("写入失败（空间不足？）"));
            }
            task.written += body.len() as u64;
            Ok(())
        })();
        if let Err(e) = step {
            fetcher.fail(e.clone());
            result = Err(e);
            break;
        }
        i += 1;
        fetcher.written.store(i, SeqCst);

        let now = host::now_ms();
        if now - last >= 500 || i == total {
            let b = fetcher.bytes.load(SeqCst);
            let dt = (now - last) as f64 / 1000.0;
            if dt > 0.0 && !local {
                let inst = (b - last_bytes) as f64 / dt;
                speed = if speed == 0.0 { inst } else { speed * 0.8 + 0.2 * inst };
            }
            last = now;
            last_bytes = b;
            // Flush before recording progress: `written` must never exceed what is on disk.
            if !file.as_mut().unwrap().flush() {
                result = Err(String::from("写入失败（空间不足？）"));
                fetcher.fail(String::from("写入失败"));
                break;
            }
            task.segments_done = i as i32;
            task.clock = fixer.clone();
            task.bytes = task.written;
            task.speed = speed as u64;
            update(task);
        }
    }
    fetcher.failed.store(true, SeqCst); // stop workers waiting on the window
    for t in threads {
        t.join();
    }
    task.speed = 0;
    let Some(f) = file else { return result.and(Err(String::from("没有写入任何分片"))) };
    let closed = f.close();
    task.segments_done = i as i32;
    task.clock = fixer.clone();
    if result.is_ok() && !closed {
        result = Err(String::from("写入失败（空间不足？）"));
    }
    if result.is_err() {
        // Keep what was written; the next run truncates to `written` and continues.
        update(task);
        return result;
    }

    let part = format!("{dir}/video{}.part", task.part_ext);
    let fin = format!("{dir}/video{}", task.part_ext);
    host::unlink(&fin);
    if !host::rename(&part, &fin) {
        return Err(String::from("重命名下载文件失败"));
    }
    task.local_file = fin.clone();
    task.bytes = storage::file_size(&fin).max(0) as u64;
    task.ts_fixed = true;
    task.part_ext.clear();
    task.written = 0;
    task.clock = ts::Fixer::default();
    // Nothing else belongs in the folder (old segments, keys, playlists).
    if let Some(entries) = host::list_dir(dir) {
        for (name, is_dir) in entries {
            let p = format!("{dir}/{name}");
            if !is_dir && p != fin {
                host::unlink(&p);
            }
        }
    }
    if fixer.resets > 0 {
        info!("download: {} timestamp resets made continuous", fixer.resets);
    }
    Ok(())
}

fn download_hls(task: &mut Task, src: &VideoSource, dir: &str) -> Result<(), String> {
    let mut plan = fetch_plan(src)?;
    // A resumed download keeps the segment list it started with.
    if task.segments_done == 0 || !task.ads_checked {
        task.ads = if crate::stores::skip_ads() {
            let v = find_ads(&plan, &src.headers());
            (0..plan.segs.len()).filter(|&i| v.ad[i]).map(|i| i as u32).collect()
        } else {
            Vec::new()
        };
        task.ads_checked = true;
        update(task);
    }
    if !task.ads.is_empty() {
        let mut i = 0u32;
        plan.segs.retain(|_| {
            i += 1;
            !task.ads.contains(&(i - 1))
        });
        if plan.segs.is_empty() {
            return Err(String::from("m3u8 没有分片"));
        }
    }
    write_plan(task, plan, dir, src.headers(), false)
}

/// Fetches one segment to compare it with the rest (see `adskip`).
fn probe_segment(seg: &Seg, headers: &http::Headers) -> Option<adskip::Probe> {
    let mut req = http::Request::get(&seg.src);
    req.headers = headers.clone();
    req.timeout_sec = 20;
    // The start is enough (PAT/PMT, SPS, first audio frame, a few dozen frame times).
    req.max_bytes = 384 * 1024;
    let res = http::fetch(&req);
    if !res.ok() || res.body.is_empty() {
        host::warning!("adskip: probe {} failed: {}", seg.src, res.error);
        return None;
    }
    let mut data = res.body;
    let whole = data.len() < req.max_bytes;
    if let Some((k, iv)) = &seg.key {
        if whole {
            aes128_cbc_decrypt(k, *iv, &mut data).ok()?;
        } else {
            // A cut-off CBC stream decrypts fine up to the last whole block (no padding there).
            data.truncate(data.len() / 16 * 16);
            let last = data.len().checked_sub(16)?;
            let mut tail = [0u8; 16];
            tail.copy_from_slice(&data[last..]);
            data.extend_from_slice(&tail_pad(k, &tail));
            aes128_cbc_decrypt(k, *iv, &mut data).ok()?;
        }
    }
    let bitrate = if whole && seg.dur > 0.5 { data.len() as f64 * 8.0 / seg.dur } else { 0.0 };
    Some(adskip::Probe { ts: adskip::probe_ts(&data), bitrate })
}

/// A ciphertext block that decrypts (after the given previous block) to a full block of
/// PKCS#7 padding, so a truncated CBC stream passes the padding check unchanged.
fn tail_pad(key: &[u8; 16], prev: &[u8; 16]) -> [u8; 16] {
    use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
    let c = aes::Aes128::new(GenericArray::from_slice(key));
    let mut b = [16u8; 16];
    for (x, p) in b.iter_mut().zip(prev.iter()) {
        *x ^= p;
    }
    c.encrypt_block(GenericArray::from_mut_slice(&mut b));
    b
}

/// Marks the ad segments of a playlist; probes run in parallel.
fn find_ads(plan: &Plan, headers: &http::Headers) -> adskip::Verdict {
    let t0 = host::now_ms();
    if !plan.vod || plan.init.is_some() {
        return adskip::Verdict { ad: alloc::vec![false; plan.segs.len()], reasons: Vec::new(), removed_secs: 0.0, blocks: 0 };
    }
    let metas: Vec<adskip::Meta> = plan.segs.iter().map(|s| adskip::Meta { uri: &s.src, dur: s.dur, disc: s.disc }).collect();
    let probe = |idx: &[usize]| -> Vec<Option<adskip::Probe>> {
        let out: Arc<Mutex<Vec<Option<adskip::Probe>>>> = Arc::new(Mutex::new(alloc::vec![None; idx.len()]));
        let threads: Vec<JoinHandle> = idx
            .iter()
            .enumerate()
            .map(|(k, &i)| {
                let seg = Seg {
                    src: plan.segs[i].src.clone(),
                    key: plan.segs[i].key,
                    key_uri: String::new(),
                    dur: plan.segs[i].dur,
                    disc: false,
                };
                let (h, out) = (headers.clone(), out.clone());
                host::spawn(256 * 1024, move || {
                    let p = probe_segment(&seg, &h);
                    out.lock()[k] = p;
                })
            })
            .collect();
        for t in threads {
            t.join();
        }
        let v = out.lock().clone();
        v
    };
    let v = adskip::detect(&metas, &probe);
    for r in &v.reasons {
        info!("adskip: {r}");
    }
    if v.blocks > 0 || !v.reasons.is_empty() {
        info!("adskip: {} blocks, {:.1} s removed of {} segments ({} ms)", v.blocks, v.removed_secs, plan.segs.len(), host::now_ms() - t0);
    }
    v
}

/// A playlist of the kept segments with absolute URLs and explicit IVs (implicit ones follow
/// the segment number, which changes when segments are left out).
fn render_playlist(plan: &Plan, ad: &[bool]) -> String {
    let max = plan.segs.iter().map(|s| s.dur).fold(1.0f64, f64::max);
    let mut out = format!("#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n", (max as i64 + if max > (max as i64) as f64 { 1 } else { 0 }));
    if !plan.init_uri.is_empty() {
        out += &format!("#EXT-X-MAP:URI=\"{}\"\n", plan.init_uri);
    }
    let mut first = true;
    let mut disc = false;
    let mut last_key = String::from("NONE");
    for (i, s) in plan.segs.iter().enumerate() {
        disc |= s.disc;
        if ad[i] {
            disc = true;
            continue;
        }
        if disc && !first {
            out += "#EXT-X-DISCONTINUITY\n";
        }
        disc = false;
        first = false;
        let key = match &s.key {
            Some((_, iv)) => {
                let hex: String = iv.iter().map(|b| format!("{b:02x}")).collect();
                format!("METHOD=AES-128,URI=\"{}\",IV=0x{hex}", s.key_uri)
            }
            None => String::from("NONE"),
        };
        if key != last_key {
            out += &format!("#EXT-X-KEY:{}\n", if key == "NONE" { "METHOD=NONE" } else { &key });
            last_key = key;
        }
        out += &format!("#EXTINF:{:.3},\n{}\n", s.dur, s.src);
    }
    out + "#EXT-X-ENDLIST\n"
}

/// What the ad check finds in a playlist, as text (CLI / debugging).
pub fn ad_report(src: &VideoSource) -> String {
    let plan = match fetch_plan(src) {
        Ok(p) => p,
        Err(e) => return format!("playlist: {e}"),
    };
    let discs = plan.segs.iter().filter(|s| s.disc).count();
    let total: f64 = plan.segs.iter().map(|s| s.dur).sum();
    let v = find_ads(&plan, &src.headers());
    let mut out = format!("{} segments, {:.0} s, {} discontinuities, {} ad blocks ({:.1} s)\n", plan.segs.len(), total, discs, v.blocks, v.removed_secs);
    for r in &v.reasons {
        out += r;
        out.push('\n');
    }
    if v.blocks > 0 {
        let dir = storage::data_path("cache");
        let _ = storage::make_dirs(&dir);
        let path = format!("{dir}/play.m3u8");
        if storage::write_file(&path, render_playlist(&plan, &v.ad).as_bytes()) {
            out += &format!("playlist without ads: {path}\n");
        }
    }
    for (i, s) in plan.segs.iter().enumerate() {
        if s.disc || v.ad[i] || (i > 0 && v.ad[i - 1]) {
            out += &format!("  {:4} {}{:5.2}s {}\n", i + 1, if v.ad[i] { "AD " } else if s.disc { "|  " } else { "   " }, s.dur, s.src);
        }
    }
    out
}

/// For playback: when the episode has ads, writes a playlist without them and returns a source
/// that plays it, plus a note for the screen.
pub fn ad_free_source(src: &VideoSource) -> Option<(VideoSource, String)> {
    if !src.hls || !src.url.contains("://") || !crate::stores::skip_ads() {
        return None;
    }
    let plan = match fetch_plan(src) {
        Ok(p) => p,
        Err(e) => {
            host::warning!("adskip: playlist not checked: {e}");
            return None;
        }
    };
    let v = find_ads(&plan, &src.headers());
    if v.blocks == 0 {
        return None;
    }
    let dir = storage::data_path("cache");
    let _ = storage::make_dirs(&dir);
    let path = format!("{dir}/play.m3u8");
    if !storage::write_file(&path, render_playlist(&plan, &v.ad).as_bytes()) {
        return None;
    }
    let mut out = src.clone();
    out.url = path;
    Some((out, format!("已跳过 {} 段广告（{:.0} 秒）", v.blocks, v.removed_secs)))
}

/// Fetches the playlist (following a master playlist to its best variant), its keys and init
/// section.
fn fetch_plan(src: &VideoSource) -> Result<Plan, String> {
    let mut playlist_url = src.url.clone();
    let mut text = String::new();
    for _ in 0..3 {
        let mut req = http::Request::get(&playlist_url);
        req.headers = src.headers();
        let res = http::fetch(&req);
        if !res.ok() {
            return Err(format!("m3u8: {}", res.error));
        }
        playlist_url = res.effective_url.clone();
        text = res.text();
        if !text.contains("#EXT-X-STREAM-INF") {
            break;
        }
        // Master playlist: take the highest-bandwidth variant.
        let lines = split_lines(&text);
        let mut best: i64 = -1;
        let mut best_uri = String::new();
        for i in 0..lines.len().saturating_sub(1) {
            if !lines[i].starts_with("#EXT-X-STREAM-INF") {
                continue;
            }
            let bw = attr_value(lines[i], "BANDWIDTH").trim().parse::<i64>().unwrap_or(0);
            let mut j = i + 1;
            while j < lines.len() && (lines[j].is_empty() || lines[j].starts_with('#')) {
                j += 1;
            }
            if j < lines.len() && bw > best {
                best = bw;
                best_uri = String::from(lines[j]);
            }
        }
        if best_uri.is_empty() {
            break;
        }
        playlist_url = url_resolve(&playlist_url, &best_uri);
    }
    if !text.contains("#EXTM3U") {
        return Err(String::from("不是有效的 m3u8"));
    }
    let headers = src.headers();
    let base = playlist_url.clone();
    parse_plan(
        &text,
        &|u| url_resolve(&base, u),
        &|u| {
            let mut req = http::Request::get(u);
            req.headers = headers.clone();
            let res = http::fetch(&req);
            if res.ok() { Ok(res.body) } else { Err(format!("密钥/init：{}", res.error)) }
        },
    )
}

/// Checks that a video can actually be downloaded, and how fast: for HLS the playlist, keys
/// and the whole first segment (decrypted, must hold MPEG-TS or follow an fMP4 init);
/// otherwise the first 2 MB. Returns a short description and the speed in bytes/s.
pub fn probe_source(src: &VideoSource) -> Result<(String, u64), String> {
    probe_with(src, 2 * 1024 * 1024, 30)
}

/// `probe_source` with a small sample (512 KB) and a short timeout: the 番剧页 checks every
/// source that answers a search, so each check must be cheap.
pub fn probe_quick(src: &VideoSource) -> Result<(String, u64), String> {
    probe_with(src, 512 * 1024, 12)
}

fn probe_with(src: &VideoSource, sample: usize, timeout_sec: i64) -> Result<(String, u64), String> {
    let speed = |bytes: usize, t0: u64| bytes as u64 * 1000 / (host::now_ms() - t0).max(1);
    if src.hls {
        let plan = fetch_plan(src)?;
        let seg = &plan.segs[0];
        let mut req = http::Request::get(&seg.src);
        req.headers = src.headers();
        req.timeout_sec = timeout_sec;
        if seg.key.is_none() {
            req.max_bytes = 2 * sample; // enough to time; checks run many probes at once
        }
        let t0 = host::now_ms();
        let res = http::fetch(&req);
        let bps = speed(res.body.len(), t0);
        if !res.ok() {
            return Err(format!("分片：{}", res.error));
        }
        let mut data = res.body;
        if data.is_empty() {
            return Err(String::from("分片是空的"));
        }
        if let Some((k, iv)) = &seg.key {
            aes128_cbc_decrypt(k, *iv, &mut data)?;
        }
        if plan.init.is_none() && ts::find_start(&data).is_none() {
            return Err(String::from("分片不是视频数据"));
        }
        let kind = if plan.init.is_some() { "fMP4" } else { "TS" };
        let enc = if seg.key.is_some() { "，加密" } else { "" };
        return Ok((format!("HLS {kind}{enc}，{} 个分片", plan.segs.len()), bps));
    }
    let mut req = http::Request::get(&src.url);
    req.headers = src.headers();
    req.headers.insert(String::from("Range"), format!("bytes=0-{}", sample - 1));
    req.timeout_sec = timeout_sec;
    req.max_bytes = sample;
    let t0 = host::now_ms();
    let res = http::fetch(&req);
    let bps = speed(res.body.len(), t0);
    if !res.ok() {
        return Err(format!("视频：{}", res.error));
    }
    let head = &res.body[..res.body.len().min(64)];
    if res.body.is_empty() || head.iter().skip_while(|b| b.is_ascii_whitespace()).next() == Some(&b'<') {
        return Err(String::from("返回的不是视频（网页或空内容）"));
    }
    Ok((format!("直链 {}", ext_of(&src.url, ".mp4").trim_start_matches('.')), bps))
}

/// Converts a download left as index.m3u8 + segment files by older versions into one file.
pub fn convert_playlist(task: &mut Task) -> Result<(), String> {
    let playlist = task.local_file.clone();
    let Some(slash) = playlist.rfind('/') else { return Err(String::from("路径无效")) };
    let dir = String::from(&playlist[..slash]);
    let text = storage::read_string(&playlist).ok_or_else(|| String::from("读不到 index.m3u8"))?;
    let plan = parse_plan(
        &text,
        &|u| if u.contains("://") { String::from(u) } else { format!("{dir}/{u}") },
        &|p| storage::read_file(p).ok_or_else(|| format!("缺少 {p}")),
    )?;
    if plan.segs.iter().any(|s| s.src.contains("://")) {
        return Err(String::from("分片不在本地"));
    }
    let keep = task.clone();
    task.merging = true;
    task.segments_done = 0;
    task.written = 0;
    task.part_ext.clear();
    let r = write_plan(task, plan, &dir, http::Headers::new(), true);
    task.merging = false;
    task.segments_done = keep.segments_done;
    task.segments_total = keep.segments_total;
    if r.is_err() {
        task.local_file = keep.local_file;
        host::unlink(&format!("{dir}/video{}.part", task.part_ext));
        task.part_ext.clear();
        task.written = 0;
    }
    update(task);
    r
}

/// Makes the timestamps of a .ts joined by an earlier build continuous, in place: only
/// header bytes change, so the file is rewritten chunk by chunk without extra space.
pub fn fix_ts_file(task: &mut Task) -> Result<(), String> {
    let path = task.local_file.clone();
    let size = storage::file_size(&path);
    if size <= 0 {
        return Err(String::from("文件不存在"));
    }
    let mut f = host::File::open(&path, "r+b").ok_or_else(|| String::from("无法打开"))?;
    let mut fixer = ts::Fixer::default();
    let mut buf = alloc::vec![0u8; ts::PACKET * 4096];
    let mut pos: u64 = 0;
    // A file that does not start with a TS packet is left alone.
    let n = f.read(&mut buf[..ts::PACKET * 3]);
    if ts::find_start(&buf[..n]) != Some(0) {
        return Err(String::from("不是 TS"));
    }
    task.merging = true;
    task.segments_total = 100;
    task.segments_done = 0;
    update(task);
    let mut last = host::now_ms();
    loop {
        if !f.seek(pos) {
            return Err(String::from("读取失败"));
        }
        let n = f.read(&mut buf);
        let whole = n / ts::PACKET * ts::PACKET;
        if whole == 0 {
            break;
        }
        let before = buf[..whole].to_vec();
        fixer.fix(&mut buf[..whole]);
        if buf[..whole] != before[..] {
            if !f.seek(pos) || !f.write_all(&buf[..whole]) {
                return Err(String::from("写入失败"));
            }
        }
        pos += whole as u64;
        if n < buf.len() {
            break;
        }
        if host::now_ms() - last > 500 {
            last = host::now_ms();
            task.segments_done = (pos * 100 / size as u64) as i32;
            update(task);
        }
    }
    let ok = f.close();
    task.merging = false;
    task.ts_fixed = true;
    update(task);
    if !ok {
        return Err(String::from("写入失败"));
    }
    info!("download: fixed timestamps of {path} ({} resets)", fixer.resets);
    Ok(())
}

