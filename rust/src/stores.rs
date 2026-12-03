//! Watch history, favourites and per-anime records (same JSON files as the C++ version).

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::host;
use crate::storage;
use crate::sync::{Lazy, Mutex};

fn load_json<T: for<'de> Deserialize<'de> + Default>(file: &str) -> T {
    storage::read_string(&storage::data_path(file))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_json<T: Serialize>(file: &str, v: &T) {
    if let Ok(text) = serde_json::to_string(v) {
        storage::write_file(&storage::data_path(file), text.as_bytes());
    }
}

// ---------- history -------------------------------------------------------------------------

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    #[serde(rename = "rule")]
    pub rule_name: String,
    pub title: String,
    #[serde(rename = "detail")]
    pub detail_url: String,
    #[serde(rename = "episode")]
    pub episode_name: String,
    #[serde(rename = "url")]
    pub episode_url: String,
    #[serde(rename = "road")]
    pub road_index: i32,
    #[serde(rename = "index")]
    pub episode_index: i32,
    #[serde(rename = "pos")]
    pub position: f64, // seconds
    #[serde(rename = "dur")]
    pub duration: f64,
    #[serde(rename = "t")]
    pub updated_at: i64,
    /// 0 动漫, 1 电影, 2 电视剧
    pub media: u8,
}

static HISTORY: Lazy<Mutex<Vec<HistoryEntry>>> = Lazy::new(|| Mutex::new(Vec::new()));

pub fn history_load() {
    // Lock first, so a record() between reading and storing cannot be lost.
    let mut list = HISTORY.lock();
    *list = load_json("history.json");
}

/// Upserts by rule + detail URL; newest first, at most 200.
pub fn history_record(mut e: HistoryEntry) {
    if e.media == 0 {
        e.media = anime_get(&e.title).media;
    }
    let mut list = HISTORY.lock();
    e.updated_at = host::unix_secs();
    list.retain(|x| !(x.rule_name == e.rule_name && x.detail_url == e.detail_url));
    list.insert(0, e);
    list.truncate(200);
    save_json("history.json", &*list);
}

pub fn history_position_for(episode_url: &str) -> f64 {
    let list = HISTORY.lock();
    match list.iter().find(|e| e.episode_url == episode_url) {
        // Finished (or nearly): start over.
        Some(e) if e.duration > 0.0 && e.position > e.duration - 15.0 => 0.0,
        Some(e) => e.position,
        None => 0.0,
    }
}

/// Most recent entry for an anime title.
pub fn history_find_title(title: &str) -> Option<HistoryEntry> {
    HISTORY.lock().iter().find(|e| e.title == title).cloned()
}

pub fn history_entries() -> Vec<HistoryEntry> {
    HISTORY.lock().clone()
}

/// Removes one entry (same rule + detail URL key as `history_record`).
pub fn history_remove(rule_name: &str, detail_url: &str) {
    let mut list = HISTORY.lock();
    let before = list.len();
    list.retain(|x| !(x.rule_name == rule_name && x.detail_url == detail_url));
    if list.len() != before {
        save_json("history.json", &*list);
    }
}

pub fn history_clear() {
    let mut list = HISTORY.lock();
    list.clear();
    save_json("history.json", &*list);
}

// ---------- favourites ------------------------------------------------------------------------

/// A Bangumi subject (opened by searching its name) or a specific source page.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Favorite {
    #[serde(rename = "bgm")]
    pub bangumi_id: i64,
    pub name: String,
    pub cover: String,
    #[serde(rename = "rule")]
    pub rule_name: String,
    #[serde(rename = "detail")]
    pub detail_url: String,
    #[serde(rename = "t")]
    pub added_at: i64,
    /// 0 动漫 (`bgm` is a Bangumi id), 1 电影 / 2 电视剧 (`bgm` is a Douban id)
    pub media: u8,
}

pub fn favorite_key(media: u8, bangumi_id: i64, name: &str, rule_name: &str, detail_url: &str) -> String {
    let tag = if media == 0 { String::new() } else { format!("m{media}:") };
    if !rule_name.is_empty() && !detail_url.is_empty() {
        format!("src:{rule_name}|{detail_url}")
    } else if bangumi_id > 0 {
        format!("{tag}{}:{bangumi_id}", if media == 0 { "bgm" } else { "db" })
    } else {
        format!("{tag}name:{name}")
    }
}

impl Favorite {
    pub fn key(&self) -> String {
        favorite_key(self.media, self.bangumi_id, &self.name, &self.rule_name, &self.detail_url)
    }
}

static FAVORITES: Lazy<Mutex<Vec<Favorite>>> = Lazy::new(|| Mutex::new(Vec::new()));

pub fn favorites_load() {
    let mut items = FAVORITES.lock();
    let list: Vec<Favorite> = load_json("favorites.json");
    *items = list.into_iter().filter(|f| !f.name.is_empty()).collect();
}

pub fn favorites_contains(key: &str) -> bool {
    FAVORITES.lock().iter().any(|f| f.key() == key)
}

/// Adds when missing, removes when present. True if it is now a favourite.
pub fn favorites_toggle(mut f: Favorite) -> bool {
    let mut list = FAVORITES.lock();
    let key = f.key();
    if let Some(i) = list.iter().position(|x| x.key() == key) {
        list.remove(i);
        save_json("favorites.json", &*list);
        return false;
    }
    f.added_at = host::unix_secs();
    // Keep its page, cover and episode list for offline use.
    crate::offline::keep(&f);
    list.insert(0, f);
    save_json("favorites.json", &*list);
    true
}

pub fn favorites_remove(key: &str) {
    let mut list = FAVORITES.lock();
    list.retain(|f| f.key() != key);
    save_json("favorites.json", &*list);
}

pub fn favorites_list() -> Vec<Favorite> {
    FAVORITES.lock().clone()
}

// ---------- new-episode marks -----------------------------------------------------------------

/// The last episode count of a favourite's source (`episodes.json`, keyed `media:name`), for the
/// "N 集未看" mark: the episodes after the one last watched. Old files may carry other fields.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EpisodeCount {
    pub rule: String,
    pub detail: String,
    pub latest: u32,
}

static EPISODES: Lazy<Mutex<BTreeMap<String, EpisodeCount>>> = Lazy::new(|| Mutex::new(load_json("episodes.json")));

fn episode_key(media: u8, name: &str) -> String {
    format!("{media}:{name}")
}

/// A fresh episode list of a favourite had `n` episodes (the start-up check, or the anime page).
pub fn episodes_observed(media: u8, name: &str, rule: &str, detail: &str, n: u32) {
    if n == 0 || !FAVORITES.lock().iter().any(|f| f.media == media && f.name == name) {
        return;
    }
    let e = EpisodeCount { rule: rule.into(), detail: detail.into(), latest: n };
    let mut map = EPISODES.lock();
    let key = episode_key(media, name);
    if map.get(&key) != Some(&e) {
        map.insert(key, e);
        save_json("episodes.json", &*map);
    }
}

/// Favourites of `media` that have watch history and an episode count: (name, count, the
/// latest history entry). `offline::unwatched` turns them into the "N 集未看" marks.
pub fn episode_candidates(media: u8) -> Vec<(String, EpisodeCount, HistoryEntry)> {
    let favs: Vec<String> = FAVORITES.lock().iter().filter(|f| f.media == media).map(|f| f.name.clone()).collect();
    let history = HISTORY.lock().clone();
    let map = EPISODES.lock();
    let mut out: Vec<(String, EpisodeCount, HistoryEntry)> = Vec::new();
    for name in favs {
        if out.iter().any(|(n, _, _)| *n == name) {
            continue;
        }
        let Some(h) = history.iter().find(|h| h.media == media && h.title == name) else { continue };
        let Some(e) = map.get(&episode_key(media, &name)) else { continue };
        out.push((name, e.clone(), h.clone()));
    }
    out
}

// ---------- per-anime records -------------------------------------------------------------------

/// What the app remembers about one anime, keyed by display name.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimeRecord {
    #[serde(rename = "bgm")]
    pub bangumi_id: i64,
    pub cover: String,
    #[serde(rename = "rule")]
    pub rule_name: String,
    #[serde(rename = "detail")]
    pub detail_url: String,
    #[serde(rename = "result")]
    pub result_title: String,
    pub road: i32,
    /// 0 动漫, 1 电影, 2 电视剧 (the mode the page was last opened in)
    pub media: u8,
}

static ANIME: Lazy<Mutex<BTreeMap<String, AnimeRecord>>> = Lazy::new(|| Mutex::new(BTreeMap::new()));

pub fn anime_load() {
    // Records are read one by one so a malformed entry does not drop the rest.
    let mut items = ANIME.lock();
    let map: BTreeMap<String, serde_json::Value> = load_json("anime.json");
    for (name, v) in map {
        if let Ok(r) = serde_json::from_value::<AnimeRecord>(v) {
            items.insert(name, r);
        }
    }
}

pub fn anime_get(name: &str) -> AnimeRecord {
    ANIME.lock().get(name).cloned().unwrap_or_default()
}

pub fn anime_remember_info(name: &str, bangumi_id: i64, cover: &str, media: u8) {
    let mut items = ANIME.lock();
    let r = items.entry(String::from(name)).or_default();
    if r.media != media {
        // Same name in another mode (a film and an anime): its id / source do not apply.
        *r = AnimeRecord { media, ..Default::default() };
    }
    if bangumi_id != 0 {
        r.bangumi_id = bangumi_id;
    }
    if !cover.is_empty() {
        r.cover = String::from(cover);
    }
    save_json("anime.json", &*items);
}

pub fn anime_remember_source(name: &str, rule_name: &str, detail_url: &str, result_title: &str) {
    let mut items = ANIME.lock();
    let r = items.entry(String::from(name)).or_default();
    if r.rule_name != rule_name || r.detail_url != detail_url {
        r.road = 0;
    }
    r.rule_name = String::from(rule_name);
    r.detail_url = String::from(detail_url);
    r.result_title = String::from(result_title);
    save_json("anime.json", &*items);
}

pub fn anime_remember_road(name: &str, road: i32) {
    let mut items = ANIME.lock();
    items.entry(String::from(name)).or_default().road = road;
    save_json("anime.json", &*items);
}

// ---------- settings ------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// HLS segments downloaded at once (1–16, default 10). TLS is mbedTLS in the app, so the
    /// system ssl service's ~8 connection limit no longer applies.
    pub download_workers: u32,
    /// Which default `download_workers` was set under: 0 = the old 6 (moved to 10 at load).
    pub workers_default: u32,
    /// Leave out ads spliced into HLS episodes (playback and downloads), see `adskip`.
    pub skip_ads: bool,
    /// Scale video with mpv's cheap filters (bilinear, no dithering, like `profile=fast`)
    /// instead of its default high-quality ones: less GPU work, less power.
    pub fast_scale: bool,
    /// Update rules by listing every rule file in the GitHub repository, including rules the
    /// upstream marked deprecated (many of them no longer work). Off: use index.json only.
    pub rule_all: bool,
    /// Current mode: 0 动漫, 1 电影, 2 电视剧 (ZL / ZR on the home screen).
    pub media: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { download_workers: DEFAULT_DOWNLOAD_WORKERS, workers_default: DEFAULT_DOWNLOAD_WORKERS, skip_ads: true, fast_scale: true, rule_all: false, media: 0 }
    }
}

pub fn media() -> u8 {
    SETTINGS.lock().media.min(2)
}

pub fn set_media(m: u8) {
    let mut s = SETTINGS.lock();
    s.media = m.min(2);
    save_json("settings.json", &*s);
}

pub const MAX_DOWNLOAD_WORKERS: u32 = 16;

pub const DEFAULT_DOWNLOAD_WORKERS: u32 = 10;

static SETTINGS: Lazy<Mutex<Settings>> = Lazy::new(|| {
    let mut s: Settings = load_json("settings.json");
    // Settings saved under the old default keep the user's choice, except the old default itself.
    if s.workers_default != DEFAULT_DOWNLOAD_WORKERS {
        if s.workers_default == 0 && s.download_workers == 6 {
            s.download_workers = DEFAULT_DOWNLOAD_WORKERS;
        }
        s.workers_default = DEFAULT_DOWNLOAD_WORKERS;
        save_json("settings.json", &s);
    }
    Mutex::new(s)
});

pub fn download_workers() -> u32 {
    SETTINGS.lock().download_workers.clamp(1, MAX_DOWNLOAD_WORKERS)
}

pub fn set_download_workers(n: u32) {
    let mut s = SETTINGS.lock();
    s.download_workers = n.clamp(1, MAX_DOWNLOAD_WORKERS);
    save_json("settings.json", &*s);
}

pub fn skip_ads() -> bool {
    SETTINGS.lock().skip_ads
}

pub fn fast_scale() -> bool {
    SETTINGS.lock().fast_scale
}

pub fn set_fast_scale(on: bool) {
    let mut s = SETTINGS.lock();
    s.fast_scale = on;
    save_json("settings.json", &*s);
}

pub fn set_skip_ads(on: bool) {
    let mut s = SETTINGS.lock();
    s.skip_ads = on;
    save_json("settings.json", &*s);
}

pub fn rule_all() -> bool {
    SETTINGS.lock().rule_all
}

pub fn set_rule_all(on: bool) {
    let mut s = SETTINGS.lock();
    s.rule_all = on;
    save_json("settings.json", &*s);
}
