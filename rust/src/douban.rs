//! Douban (豆瓣) data for the 电影 / 电视剧 modes, the way MoonTV / LunaTV use it: the
//! `m.douban.com/rexxar` JSON API (needs a movie.douban.com Referer) for the hot lists and the
//! detail of a title, `movie.douban.com/j/subject_suggest` to find a title by name. Cached in
//! the data folder for offline use, like the Bangumi data of the anime mode.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde_json::Value;

use crate::bangumi::Subject;
use crate::http;
use crate::storage;
use crate::util::{url_encode_component, DEFAULT_UA};
use crate::vod::TV;

pub const REFERER: &str = "https://movie.douban.com/";

/// (label, category, type) of the hot lists per mode.
const MOVIE_LISTS: &[(&str, &str, &str)] = &[
    ("热门", "热门", "全部"),
    ("最新", "最新", "全部"),
    ("高分", "豆瓣高分", "全部"),
    ("冷门佳片", "冷门佳片", "全部"),
    ("华语", "热门", "华语"),
    ("欧美", "热门", "欧美"),
    ("韩国", "热门", "韩国"),
    ("日本", "热门", "日本"),
];
const TV_LISTS: &[(&str, &str, &str)] = &[
    ("综合", "tv", "tv"),
    ("国产剧", "tv", "tv_domestic"),
    ("欧美剧", "tv", "tv_american"),
    ("日剧", "tv", "tv_japanese"),
    ("韩剧", "tv", "tv_korean"),
    ("动画", "tv", "tv_animation"),
    ("纪录片", "tv", "tv_documentary"),
    ("综艺", "show", "show"),
];

fn lists(media: u8) -> &'static [(&'static str, &'static str, &'static str)] {
    if media == TV { TV_LISTS } else { MOVIE_LISTS }
}

pub fn list_names(media: u8) -> Vec<&'static str> {
    lists(media).iter().map(|x| x.0).collect()
}

fn get(url: &str) -> http::Response {
    http::get_text(url, &[("User-Agent", DEFAULT_UA), ("Referer", REFERER), ("Accept", "application/json, text/plain, */*")])
}

/// Hot list `list` (index into `list_names`) from `offset`, 24 at a time: the rexxar JSON
/// ({items: [{id, title, pic: {normal}, rating: {value}, card_subtitle, episodes_info}]}).
/// Returns (body, error); the body is the cached copy when offline.
pub fn hot(media: u8, list: usize, offset: i64) -> (String, String) {
    let all = lists(media);
    let (_, cat, ty) = all[list.min(all.len() - 1)];
    let kind = if media == TV { "tv" } else { "movie" };
    let url = format!(
        "https://m.douban.com/rexxar/api/v2/subject/recent_hot/{kind}?start={offset}&limit=24&category={}&type={}",
        url_encode_component(cat),
        url_encode_component(ty)
    );
    let cache = storage::data_path(&format!("douban/hot_{kind}_{list}_{offset}.json"));
    let res = get(&url);
    if res.ok() && res.body.first() == Some(&b'{') {
        let _ = storage::make_dirs(&storage::data_path("douban"));
        storage::write_file(&cache, &res.body);
        return (res.text(), String::new());
    }
    let err = if res.error.is_empty() { format!("HTTP {}", res.status) } else { res.error };
    (storage::read_string(&cache).unwrap_or_default(), err)
}

fn s(o: &Value, k: &str) -> String {
    match o.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => format!("{n}"),
        _ => String::new(),
    }
}

/// Douban id of the best match for a title name (0 if none).
pub fn find_id(name: &str) -> i64 {
    let res = get(&format!("https://movie.douban.com/j/subject_suggest?q={}", url_encode_component(name)));
    let Ok(Value::Array(a)) = serde_json::from_slice::<Value>(&res.body) else { return 0 };
    let pick = a.iter().find(|x| s(x, "title") == name).or_else(|| a.first());
    pick.map(|x| s(x, "id").parse::<i64>().unwrap_or(0)).unwrap_or(0)
}

/// A movie or series by Douban id, or the best match for a name, in the anime page's shape.
pub fn subject(mut id: i64, name: &str) -> Subject {
    let mut info = Subject::default();
    if id == 0 && !name.is_empty() {
        id = find_id(name);
    }
    if id == 0 {
        return info;
    }
    let cache = storage::data_path(&format!("douban/{id}.json"));
    // /movie/{id} answers for series too.
    let res = get(&format!("https://m.douban.com/rexxar/api/v2/movie/{id}"));
    let text = if res.ok() && res.body.first() == Some(&b'{') {
        let _ = storage::make_dirs(&storage::data_path("douban"));
        storage::write_file(&cache, &res.body);
        res.text()
    } else {
        storage::read_string(&cache).unwrap_or_default()
    };
    let Ok(j) = serde_json::from_str::<Value>(&text) else { return info };
    if !j.is_object() || s(&j, "title").is_empty() {
        return info;
    }
    info.id = id;
    info.name = s(&j, "title");
    info.original = s(&j, "original_title");
    if let Some(p) = j.get("pic").filter(|p| p.is_object()) {
        info.cover = s(p, "normal");
        if info.cover.is_empty() {
            info.cover = s(p, "large");
        }
    }
    info.summary = s(&j, "intro").replace("\r", "");
    while info.summary.contains("\n\n") {
        info.summary = info.summary.replace("\n\n", "\n");
    }
    info.date = j
        .get("pubdate")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| s(&j, "year"));
    let mut tags: Vec<String> = Vec::new();
    if let Some(Value::Array(c)) = j.get("countries") {
        tags.extend(c.iter().filter_map(Value::as_str).take(2).map(String::from));
    }
    if let Some(Value::Array(g)) = j.get("genres") {
        tags.extend(g.iter().filter_map(Value::as_str).take(4).map(String::from));
    }
    if let Some(Value::Array(d)) = j.get("directors") {
        if let Some(n) = d.iter().filter_map(|x| x.get("name").and_then(Value::as_str)).next() {
            tags.push(format!("导演 {n}"));
        }
    }
    if let Some(Value::Array(a)) = j.get("actors") {
        let names: Vec<&str> = a.iter().filter_map(|x| x.get("name").and_then(Value::as_str)).take(3).collect();
        if !names.is_empty() {
            tags.push(names.join(" "));
        }
    }
    info.tags = tags.join(" · ");
    if let Some(r) = j.get("rating").filter(|r| r.is_object()) {
        info.score = r.get("value").and_then(Value::as_f64).unwrap_or(0.0);
    }
    info.eps = j.get("episodes_count").and_then(Value::as_i64).unwrap_or(0);
    info
}
