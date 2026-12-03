//! Bangumi (bgm.tv) data and cover images, cached in the data folder for offline use.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::Serialize;
use serde_json::Value;

use crate::http;
use crate::storage;
use crate::util::{fnv1a64, url_encode_component, APP_UA};

#[derive(Serialize, Default)]
pub struct Subject {
    pub id: i64,
    pub name: String,
    pub original: String,
    pub cover: String,
    pub summary: String,
    pub date: String,
    pub tags: String,
    pub score: f64,
    pub rank: i64,
    pub eps: i64,
}

fn get(url: &str) -> http::Response {
    http::get_text(url, &[("User-Agent", APP_UA)])
}

fn s(o: &Value, k: &str) -> String {
    o.get(k).and_then(Value::as_str).map(String::from).unwrap_or_default()
}

fn n(o: &Value, k: &str) -> f64 {
    o.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Subject by id, or the best search match for a name.
pub fn subject(mut id: i64, name: &str) -> Subject {
    let mut info = Subject::default();
    if id == 0 && !name.is_empty() {
        let res = get(&format!(
            "https://api.bgm.tv/search/subject/{}?type=2&responseGroup=small&max_results=5",
            url_encode_component(name)
        ));
        if let Ok(j) = serde_json::from_slice::<Value>(&res.body) {
            if let Some(first) = j.get("list").and_then(Value::as_array).and_then(|l| l.first()) {
                id = first.get("id").and_then(Value::as_i64).unwrap_or(0);
            }
        }
    }
    if id == 0 {
        return info;
    }
    let cache = storage::data_path(&format!("subjects/{id}.json"));
    let res = get(&format!("https://api.bgm.tv/v0/subjects/{id}"));
    let text = if res.ok() {
        let _ = storage::make_dirs(&storage::data_path("subjects"));
        storage::write_file(&cache, &res.body);
        res.text()
    } else {
        storage::read_string(&cache).unwrap_or_default()
    };
    let Ok(j) = serde_json::from_str::<Value>(&text) else { return info };
    if !j.is_object() {
        return info;
    }
    info.id = id;
    info.original = s(&j, "name");
    info.name = s(&j, "name_cn");
    if info.name.is_empty() {
        info.name = info.original.clone();
    }
    // Bangumi summaries use \r\n and blank lines; keep single line breaks only.
    let mut clean = String::new();
    for ch in s(&j, "summary").chars() {
        if ch == '\r' || (ch == '\n' && clean.ends_with('\n')) {
            continue;
        }
        clean.push(ch);
    }
    while clean.ends_with('\n') || clean.ends_with(' ') {
        clean.pop();
    }
    info.summary = clean;
    info.date = s(&j, "date");
    info.eps = n(&j, "total_episodes") as i64;
    if info.eps == 0 {
        info.eps = n(&j, "eps") as i64;
    }
    if let Some(r) = j.get("rating").filter(|r| r.is_object()) {
        info.score = n(r, "score");
        info.rank = n(r, "rank") as i64;
    }
    if let Some(im) = j.get("images").filter(|r| r.is_object()) {
        info.cover = s(im, "common");
        if info.cover.is_empty() {
            info.cover = s(im, "large");
        }
    }
    if let Some(tags) = j.get("tags").and_then(Value::as_array) {
        let names: Vec<String> = tags.iter().filter(|t| t.is_object()).map(|t| s(t, "name")).filter(|t| !t.is_empty()).take(6).collect();
        info.tags = names.join(" · ");
    }
    info
}

/// Fetches `url`, caching the body as `cache_file`; falls back to the cache when offline.
/// Returns (body, error).
pub fn cached_text(url: &str, cache_file: &str) -> (String, String) {
    let cache = storage::data_path(cache_file);
    let res = get(url);
    if res.ok() {
        storage::write_file(&cache, &res.body);
        (res.text(), String::new())
    } else {
        (storage::read_string(&cache).unwrap_or_default(), res.error)
    }
}

pub fn trending(offset: i64) -> (String, String) {
    cached_text(
        &format!("https://next.bgm.tv/p1/trending/subjects?type=2&limit=24&offset={offset}"),
        &format!("trending_{offset}.json"),
    )
}

pub fn calendar() -> (String, String) {
    cached_text("https://api.bgm.tv/calendar", "calendar.json")
}

/// Cover image bytes from the disk cache, else downloaded and cached. None on failure.
pub fn image(url: &str) -> Option<Vec<u8>> {
    let path = storage::data_path(&format!("covers/{:016x}.jpg", fnv1a64(url)));
    if let Some(b) = storage::read_file(&path) {
        if b.len() >= 64 {
            return Some(b);
        }
    }
    // Douban's image CDN answers 418 without a douban Referer.
    let res = if url.contains("doubanio.com") {
        http::get_text(url, &[("User-Agent", crate::util::DEFAULT_UA), ("Referer", crate::douban::REFERER)])
    } else {
        get(url)
    };
    if !res.ok() || res.body.len() < 64 {
        return None;
    }
    let _ = storage::make_dirs(&storage::data_path("covers"));
    storage::write_file(&path, &res.body);
    Some(res.body)
}
