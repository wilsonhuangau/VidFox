//! Player state: the playlist, which episode is on, where to start (resume position), local
//! file vs. online URL (resolved on the general pool), progress saving and next/previous.
//! The C++ player owns only mpv; it applies the commands returned here.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::*};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::download;
use crate::engine::{self, VideoSource};
use crate::host::{self, info};
use crate::pool;
use crate::rule::{self, Rule};
use crate::storage;
use crate::stores;
use crate::sync::{Lazy, Mutex};

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct PlayItem {
    pub name: String,
    pub url: String,   // online episode page (also the history / download key)
    pub local: String, // finished download, if any
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayRequest {
    pub rule: String,
    pub title: String,
    pub detail_url: String, // empty: no history entry (offline playlist whose source is unknown)
    pub road: i32,
    pub items: Vec<PlayItem>,
    pub index: i32,
    /// Offline playlist: never fall back to an online resolve when a local file is missing.
    pub offline: bool,
}

pub type ResolveFn = fn(&Rule, &str) -> Result<VideoSource, String>;

struct State {
    req: PlayRequest,
    index: usize,
    token: u64,
    pending: Option<Value>,
    closed: bool,
    playing: String, // local file open in the player (see download::set_playing)
}

pub struct Player {
    st: Mutex<State>,
    resolve: ResolveFn,
}

fn load_cmd(src: &VideoSource, start: f64) -> Value {
    json!({ "url": src.url, "hls": src.hls, "referer": src.referer, "userAgent": src.user_agent, "start": start })
}

impl Player {
    pub fn new(req: PlayRequest, resolve: ResolveFn) -> Arc<Player> {
        let index = (req.index.max(0) as usize).min(req.items.len().saturating_sub(1));
        Arc::new(Player { st: Mutex::new(State { req, index, token: 0, pending: None, closed: false, playing: String::new() }), resolve })
    }

    pub fn index(&self) -> usize {
        self.st.lock().index
    }

    /// Starts episode `i`. `pos` / `dur`: where the current episode is, to save it first.
    /// Returns {title, status, load?{url,hls,referer,userAgent,start}, stop?}.
    pub fn play(self: &Arc<Self>, i: usize, pos: f64, dur: f64) -> Value {
        let mut st = self.st.lock();
        if i >= st.req.items.len() {
            return json!({ "osd": "没有这一集" });
        }
        if pos > 1.0 {
            save_locked(&st, pos, dur);
        }
        st.index = i;
        st.token += 1;
        st.pending = None;
        let item = st.req.items[i].clone();
        let title = format!("{}  {}{}", st.req.title, item.name, if item.local.is_empty() { "" } else { "（本地）" });
        // Prefer a finished download even when browsing online. A stale saved path must not
        // silently turn an offline playlist into an online resolve (the source may be gone).
        let mut local = if item.local.is_empty() { download::local_file_for_episode(&st.req.rule, &item.url, &st.req.title, &item.name) } else { item.local.clone() };
        if st.req.offline && !local.is_empty() && !storage::file_exists(&local) {
            local = download::local_file_for_episode(&st.req.rule, &item.url, &st.req.title, &item.name);
        }
        if st.req.offline && local.is_empty() {
            return json!({ "title": title, "status": "下载文件不存在，请重新下载这一集", "stop": true });
        }
        let start = stores::history_position_for(&item.url);
        if !local.is_empty() {
            download::stop_playing(&st.playing);
            download::set_playing(&local);
            st.playing = local.clone();
            let src = VideoSource { hls: local.ends_with(".m3u8"), url: local, ..Default::default() };
            let load = load_cmd(&src, start);
            return json!({ "title": title, "status": "", "load": load });
        }
        download::stop_playing(&st.playing);
        st.playing.clear();
        let token = st.token;
        let rule_name = st.req.rule.clone();
        drop(st);
        let me = self.clone();
        pool::general(move || {
            let t0 = host::now_ms();
            let res = match rule::find(&rule_name) {
                Some(r) => (me.resolve)(&r, &item.url),
                None => Err(format!("规则不存在：{rule_name}")),
            };
            info!("resolve: {} {} -> {} ms {:?}", rule_name, item.url, host::now_ms() - t0, res.as_ref().map(|s| &s.url));
            {
                let st = me.st.lock();
                if st.closed || st.token != token {
                    return; // the user already switched episode
                }
            }
            // Ads are checked outside the lock (may probe a few segments).
            // The original URL goes along as a fallback in case the player cannot open it.
            let res = res.map(|src| match download::ad_free_source(&src) {
                Some((clean, note)) => (clean, note, src.url),
                None => (src, String::new(), String::new()),
            });
            let mut st = me.st.lock();
            if st.closed || st.token != token {
                return;
            }
            st.pending = Some(match res {
                Ok((src, note, orig)) if !note.is_empty() => {
                    let mut load = load_cmd(&src, start);
                    load["fallback"] = json!(orig);
                    json!({ "status": "", "load": load, "osd": note })
                }
                Ok((src, _, _)) => json!({ "status": "", "load": load_cmd(&src, start) }),
                Err(e) => json!({ "status": format!("解析失败：{e}") }),
            });
        });
        json!({ "title": title, "status": "正在解析播放地址…", "stop": true })
    }

    /// The result of a background resolve, once.
    pub fn poll(&self) -> Option<Value> {
        self.st.lock().pending.take()
    }

    /// Next (+1) or previous (-1) episode.
    pub fn step(self: &Arc<Self>, dir: i32, pos: f64, dur: f64) -> Value {
        let (i, n) = {
            let st = self.st.lock();
            (st.index as i64 + dir as i64, st.req.items.len() as i64)
        };
        if i < 0 {
            return json!({ "osd": "已经是第一集" });
        }
        if i >= n {
            return json!({ "osd": "已经是最后一集" });
        }
        self.play(i as usize, pos, dur)
    }

    /// The episode finished: save it and go on to the next one.
    pub fn ended(self: &Arc<Self>, pos: f64, dur: f64) -> Value {
        let has_next = {
            let st = self.st.lock();
            save_locked(&st, pos, dur);
            st.index + 1 < st.req.items.len()
        };
        if !has_next {
            return json!({ "status": "全部播放完毕，按 B 返回" });
        }
        let i = self.index() + 1;
        let mut v = self.play(i, 0.0, 0.0);
        v["osd"] = json!("自动播放下一集");
        v
    }

    pub fn save(&self, pos: f64, dur: f64) {
        save_locked(&self.st.lock(), pos, dur);
    }

    pub fn close(&self) {
        let mut st = self.st.lock();
        st.closed = true;
        download::stop_playing(&st.playing);
    }
}

fn save_locked(st: &State, pos: f64, dur: f64) {
    if st.req.items.is_empty() || st.req.detail_url.is_empty() || pos < 1.0 {
        return;
    }
    let item = &st.req.items[st.index];
    stores::history_record(stores::HistoryEntry {
        rule_name: st.req.rule.clone(),
        title: st.req.title.clone(),
        detail_url: st.req.detail_url.clone(),
        episode_name: item.name.clone(),
        episode_url: item.url.clone(),
        road_index: st.req.road,
        episode_index: st.index as i32,
        position: pos,
        duration: dur,
        updated_at: 0,
        media: 0,
    });
}

/// Playlist of finished downloads around `task_id`: the same title (and the same source when
/// `same_rule`). Err carries the message to show.
pub fn offline_playlist(task_id: &str, same_rule: bool) -> Result<PlayRequest, String> {
    let tasks = download::tasks();
    let Some(sel) = tasks.iter().find(|t| t.id == task_id) else { return Err(String::from("已删除")) };
    if sel.state != download::DONE {
        return Err(format!("还没下载完：{}", sel.state_text()));
    }
    let mut items = Vec::new();
    let mut index = 0;
    let mut selected = false;
    for t in tasks.iter().filter(|t| t.title == sel.title && t.state == download::DONE && (!same_rule || t.rule_name == sel.rule_name)) {
        // The saved path can be stale after a data-folder rename or an older build: find the
        // actual video in the task folder instead of handing an empty local path to the player.
        let local = download::repair_local_file(&t.id);
        if local.is_empty() {
            continue;
        }
        if t.id == task_id {
            index = items.len();
            selected = true;
        }
        items.push(PlayItem { name: t.episode_name.clone(), url: t.episode_url.clone(), local });
    }
    if !selected || items.is_empty() {
        return Err(String::from("下载文件不存在，可能已被移走，请重新下载这一集"));
    }
    // History needs the source's detail page: the task's own, else the source this anime was
    // last opened with or watched on (downloads made before tasks recorded it).
    let mut detail_url = sel.detail.clone();
    let mut road = 0;
    let rec = stores::anime_get(&sel.title);
    if rec.rule_name == sel.rule_name && !rec.detail_url.is_empty() && (detail_url.is_empty() || detail_url == rec.detail_url) {
        detail_url = rec.detail_url.clone();
        road = rec.road;
    }
    if let Some(h) = stores::history_find_title(&sel.title).filter(|h| h.rule_name == sel.rule_name && !h.detail_url.is_empty()) {
        if detail_url.is_empty() || detail_url == h.detail_url {
            detail_url = h.detail_url;
            road = h.road_index;
        }
    }
    Ok(PlayRequest { rule: sel.rule_name.clone(), title: sel.title.clone(), detail_url, road, items, index: index as i32, offline: true })
}

// ---------- handles -----------------------------------------------------------------------------

static PLAYERS: Lazy<Mutex<BTreeMap<u64, Arc<Player>>>> = Lazy::new(|| Mutex::new(BTreeMap::new()));
static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn create(req: PlayRequest) -> u64 {
    let id = NEXT.fetch_add(1, SeqCst);
    PLAYERS.lock().insert(id, Player::new(req, engine::resolve));
    id
}

/// True while a player is open (background checks wait so they do not take its bandwidth).
pub fn any_open() -> bool {
    !PLAYERS.lock().is_empty()
}

pub fn get(id: u64) -> Option<Arc<Player>> {
    PLAYERS.lock().get(&id).cloned()
}

pub fn free(id: u64) {
    let p = PLAYERS.lock().remove(&id);
    if let Some(p) = p {
        p.close();
    }
}
