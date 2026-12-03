//! 采集站 sources for the 电影 / 电视剧 modes: MacCMS JSON APIs (`…/api.php/provide/vod`),
//! the source type LibreTV, MoonTV / LunaTV and TVBox (type 1 sites) all use. A search is
//! `?ac=videolist&wd=`, a detail page `?ac=videolist&ids=`; `vod_play_from` names the lines
//! (`$$$`-separated) and `vod_play_url` holds them: `$$$` between lines, `#` between episodes,
//! `name$url` per episode. Only lines with direct m3u8 / mp4 URLs are kept (the others are web
//! players that need a browser), so no page has to be resolved: the episode URL is the video.
//!
//! No sites ship with the app. The site list is a subscription in the LibreTV / MoonTV `config.json` format
//! (`{"api_site": {key: {name, api}}}`); a TVBox config (`sites` with type 1), a plain array of
//! `{name, api}` and the Base58 / Base64 encoded configs MoonTV hands out are read too.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::engine::{Road, SearchItem, VideoSource};
use crate::http::{self, Request};
use crate::rule::Rule;
use crate::storage;
use crate::sync::{Lazy, Mutex};
use crate::util::*;

pub const ANIME: u8 = 0;
pub const MOVIE: u8 = 1;
pub const TV: u8 = 2;

pub const KIND: &str = "vod";

const SITES_FILE: &str = "vod_sites.json";
const DISABLED_FILE: &str = "disabled_vod.json";
const SUB_FILE: &str = "vod_subscription.txt";

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Site {
    pub key: String,
    pub name: String,
    pub api: String,
}

#[derive(Default)]
struct Store {
    sites: Vec<Site>,
    disabled: BTreeSet<String>,
    loaded: bool,
}

static STORE: Lazy<Mutex<Store>> = Lazy::new(|| Mutex::new(Store::default()));

fn s(j: &Value, k: &str) -> String {
    match j.get(k) {
        Some(Value::String(x)) => String::from(x.trim()),
        Some(Value::Number(n)) => format!("{n}"),
        _ => String::new(),
    }
}

// ---------- subscription formats ----------------------------------------------------------------

fn base58_decode(input: &str) -> Option<Vec<u8>> {
    const ALPHA: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut out: Vec<u8> = Vec::new(); // little endian
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    for c in text.bytes() {
        let mut carry = ALPHA.iter().position(|&a| a == c)? as u32;
        for b in out.iter_mut() {
            carry += (*b as u32) * 58;
            *b = (carry & 0xff) as u8;
            carry >>= 8;
        }
        while carry > 0 {
            out.push((carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    let zeros = text.bytes().take_while(|&c| c == b'1').count();
    out.extend(core::iter::repeat(0).take(zeros));
    out.reverse();
    Some(out)
}

fn is_vod_api(api: &str) -> bool {
    api.starts_with("http") && !api.ends_with(".js") && !api.contains(".jar") && !api.contains(".py")
}

fn sites_from_value(j: &Value) -> Vec<Site> {
    let mut out = Vec::new();
    let mut add = |key: String, name: String, api: String| {
        if is_vod_api(&api) && !out.iter().any(|x: &Site| x.api == api) {
            let name = if name.is_empty() { key.clone() } else { name };
            let key = if key.is_empty() { format!("{:08x}", fnv1a64(&api) as u32) } else { key };
            out.push(Site { key, name, api });
        }
    };
    // LibreTV / MoonTV / LunaTV: {"api_site": {key: {name, api}}}
    if let Some(Value::Object(m)) = j.get("api_site") {
        for (k, v) in m {
            add(k.clone(), s(v, "name"), s(v, "api"));
        }
    }
    // TVBox: {"sites": [{key, name, type, api}]}; type 1 = MacCMS JSON, 0 = XML (not read).
    if let Some(Value::Array(a)) = j.get("sites") {
        for v in a {
            let ty = v.get("type").and_then(Value::as_i64).unwrap_or(-1);
            if ty == 1 {
                add(s(v, "key"), s(v, "name"), s(v, "api"));
            }
        }
    }
    // A plain list: [{name, api}] or {"list": [...]}
    let list = j.as_array().or_else(|| j.get("list").and_then(Value::as_array));
    if let Some(a) = list {
        for v in a {
            add(s(v, "key"), s(v, "name"), s(v, "api"));
        }
    }
    out
}

/// Sites in a subscription body (JSON, or Base58 / Base64 of JSON).
pub fn parse_config(body: &[u8]) -> Result<Vec<Site>, String> {
    let text = String::from_utf8_lossy(body);
    let text = text.trim().trim_start_matches('\u{feff}');
    let mut candidates: Vec<Vec<u8>> = Vec::from([Vec::from(text.as_bytes())]);
    if !text.starts_with('{') && !text.starts_with('[') {
        if let Some(b) = base58_decode(text) {
            candidates.push(b);
        }
        candidates.push(base64_decode(text));
    }
    for c in candidates {
        if let Ok(j) = serde_json::from_slice::<Value>(&c) {
            let sites = sites_from_value(&j);
            if !sites.is_empty() {
                return Ok(sites);
            }
            if j.is_object() || j.is_array() {
                return Err(String::from("订阅里没有可用的采集站（需要 api_site 或 type 1 的 sites）"));
            }
        }
    }
    Err(String::from("订阅格式无法识别（支持 LibreTV / MoonTV 的 config.json、TVBox 配置、Base58/Base64 编码）"))
}

/// Adds sites from a text file in the data folder to the sites already loaded. Duplicates by
/// API (and colliding keys) are dropped; the subscription stays authoritative for shared sites.
fn merge_sites(base: Vec<Site>, extra: Vec<Site>) -> Vec<Site> {
    let mut out = base;
    for mut site in extra {
        if out.iter().any(|x| x.api == site.api) {
            continue;
        }
        if out.iter().any(|x| x.key == site.key) {
            site.key = format!("{:08x}", fnv1a64(&site.api) as u32);
        }
        out.push(site);
    }
    out
}

/// Sites from every `.txt` file in the app's `rules` folder (any name). This is the same folder
/// the downloaded Kazumi rules live in, so subscriptions and rules can be kept together. A
/// whole-file config is tried first (this also handles pretty-printed JSON); otherwise each
/// non-empty line is read as its own config, so several Base58 / Base64 sources can live in one
/// file. The app's own text files (logs, saved URLs) are skipped.
fn file_sites() -> Vec<Site> {
    const SKIP: &[&str] = &[
        "vod_subscription.txt", "rules_repo.txt", "log.txt", "log_prev.txt", "crash_last.txt", "exit_hang.txt",
    ];
    let root = storage::data_path("rules");
    let Some(entries) = crate::host::list_dir(&root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .into_iter()
        .filter(|(name, is_dir)| !is_dir && name.to_ascii_lowercase().ends_with(".txt") && !SKIP.contains(&name.as_str()))
        .map(|(name, _)| name)
        .collect();
    names.sort();  // a stable order makes the merged list predictable

    let mut out = Vec::new();
    for name in names {
        let Some(bytes) = storage::read_file(&format!("{root}/{name}")) else {
            continue;
        };
        if bytes.len() > 256 * 1024 {
            continue;  // not a pasted config
        }
        if let Ok(sites) = parse_config(&bytes) {
            out = merge_sites(out, sites);
            continue;
        }
        for line in String::from_utf8_lossy(&bytes).lines() {
            if let Ok(sites) = parse_config(line.as_bytes()) {
                out = merge_sites(out, sites);
            }
        }
    }
    out
}

fn config_json(sites: &[Site]) -> String {
    let mut m = Map::new();
    for x in sites {
        m.insert(x.key.clone(), json!({ "name": x.name, "api": x.api }));
    }
    serde_json::to_string_pretty(&json!({ "api_site": Value::Object(m) })).unwrap_or_default()
}

// ---------- store ------------------------------------------------------------------------------

fn ensure_loaded(st: &mut Store) {
    if st.loaded {
        return;
    }
    st.loaded = true;
    let saved = storage::read_file(&storage::data_path(SITES_FILE)).and_then(|b| parse_config(&b).ok()).unwrap_or_default();
    st.sites = merge_sites(saved, file_sites());
    st.disabled = storage::read_string(&storage::data_path(DISABLED_FILE))
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .collect();
}

fn save_disabled(st: &Store) {
    let list: Vec<&String> = st.disabled.iter().collect();
    storage::write_file(&storage::data_path(DISABLED_FILE), serde_json::to_string(&list).unwrap_or_default().as_bytes());
}

pub fn sites() -> Vec<Site> {
    let mut st = STORE.lock();
    ensure_loaded(&mut st);
    st.sites.clone()
}

pub fn is_site(name: &str) -> bool {
    let mut st = STORE.lock();
    ensure_loaded(&mut st);
    st.sites.iter().any(|x| x.name == name)
}

pub fn is_enabled(name: &str) -> bool {
    let mut st = STORE.lock();
    ensure_loaded(&mut st);
    !st.disabled.contains(name)
}

pub fn set_enabled(name: &str, on: bool) {
    let mut st = STORE.lock();
    ensure_loaded(&mut st);
    if on {
        st.disabled.remove(name);
    } else {
        st.disabled.insert(String::from(name));
    }
    save_disabled(&st);
}

pub fn to_rule(site: &Site, media: u8) -> Rule {
    Rule {
        name: site.name.clone(),
        version: String::from("api"),
        base_url: site.api.clone(),
        search_url: site.api.clone(),
        search_mode: String::from("api"),
        chapter_mode: String::from("api"),
        kind: String::from(KIND),
        media,
        ..Default::default()
    }
}

/// Every site as a rule for `media` (MOVIE or TV).
pub fn rules(media: u8) -> Vec<Rule> {
    sites().iter().map(|x| to_rule(x, media)).collect()
}

pub fn find(name: &str) -> Option<Rule> {
    sites().iter().find(|x| x.name == name).map(|x| to_rule(x, MOVIE))
}

pub fn subscription() -> String {
    storage::read_string(&storage::data_path(SUB_FILE)).map(|s| trim(&s)).unwrap_or_default()
}

/// Replaces the site list with the one at `url` (empty = the last subscription). Returns the
/// number of sites.
pub fn subscribe(url: &str) -> Result<usize, String> {
    let url = if url.is_empty() { subscription() } else { String::from(url.trim()) };
    if url.is_empty() {
        return Err(String::from("还没有订阅地址"));
    }
    let mut req = Request::get(&url);
    req.headers.insert(String::from("User-Agent"), String::from(DEFAULT_UA));
    req.timeout_sec = 20;
    let res = http::fetch(&req);
    if !res.ok() {
        return Err(format!("下载订阅失败：{}", if res.error.is_empty() { format!("HTTP {}", res.status) } else { res.error }));
    }
    let sites = parse_config(&res.body)?;
    // Only the URL's sites are cached; the text file is re-read on every load so editing it
    // takes effect without touching the subscription.
    storage::write_file(&storage::data_path(SITES_FILE), config_json(&sites).as_bytes());
    storage::write_file(&storage::data_path(SUB_FILE), url.as_bytes());
    let merged = merge_sites(sites, file_sites());
    let n = merged.len();
    let mut st = STORE.lock();
    st.sites = merged;
    st.loaded = true;
    Ok(n)
}

/// Re-reads the text files and merges them with the cached subscription, without a network fetch.
/// Returns the total number of sites now in use.
pub fn reload_file_sites() -> usize {
    let mut st = STORE.lock();
    st.loaded = false;
    ensure_loaded(&mut st);
    st.sites.len()
}

/// Forgets the subscription and its sites. Returns how many sites are left (0).
pub fn clear() -> usize {
    let _ = storage::remove_tree(&storage::data_path(SITES_FILE));
    let _ = storage::remove_tree(&storage::data_path(SUB_FILE));
    let mut st = STORE.lock();
    st.loaded = false;
    ensure_loaded(&mut st);
    st.sites.len()
}

// ---------- categories ----------------------------------------------------------------------------

const SKIP: &[&str] = &[
    "解说", "短剧", "漫剧", "爽文", "爽剧", "擦边", "伦理", "倫理", "理论", "福利", "写真", "热舞", "两性", "里番", "情色", "三级", "成人", "激情",
    "预告", "体育", "赛事", "足球", "篮球", "网球", "台球", "斯诺克", "直播", "演唱会", "音乐", "MV", "科普",
];

/// Mode of a category name alone: MOVIE, TV, or ANIME for "neither" (anime, short dramas,
/// commentary clips, sports, adult categories are left out of both).
fn classify_name(t: &str) -> Option<u8> {
    let t = t.trim();
    if t.is_empty() {
        return None;
    }
    if SKIP.iter().any(|w| t.contains(w)) || t.contains("动漫") || t.contains("动画") || t.contains("番") {
        return Some(ANIME);
    }
    if t.contains("综艺") || (t.contains("剧") && !t.ends_with('片')) || (t.contains("纪录") && !t.contains("电影")) {
        return Some(TV);
    }
    if t.ends_with('片') || t.contains("电影") || t.contains("影片") {
        return Some(MOVIE);
    }
    None
}

/// Which mode an entry belongs to, from its category and that category's top-level parent
/// (`top`, may be empty): short-drama subcategories such as 现代都市 under 短剧大全 only make
/// sense with the parent. Returns ANIME for "neither".
pub fn classify_with(type_name: &str, top: &str, name: &str) -> u8 {
    if ["短剧", "漫剧", "解说", "预告"].iter().any(|w| name.contains(w)) {
        return ANIME;
    }
    let sub = classify_name(type_name);
    if sub == Some(ANIME) {
        return ANIME;
    }
    match classify_name(top) {
        Some(m) if top.trim() != type_name.trim() => m,
        _ => sub.unwrap_or(ANIME),
    }
}

#[allow(dead_code)]
pub fn classify(type_name: &str, name: &str) -> u8 {
    classify_with(type_name, "", name)
}

/// type_id -> top-level category name, per API (`?ac=list`), cached in memory and on disk.
static CLASSES: Lazy<Mutex<BTreeMap<String, BTreeMap<String, String>>>> = Lazy::new(|| Mutex::new(BTreeMap::new()));

fn tops_from_classes(j: &Value) -> BTreeMap<String, String> {
    let mut parent: BTreeMap<String, (String, String)> = BTreeMap::new(); // id -> (pid, name)
    for c in j.get("class").and_then(Value::as_array).into_iter().flatten() {
        parent.insert(s(c, "type_id"), (s(c, "type_pid"), s(c, "type_name")));
    }
    let mut out = BTreeMap::new();
    for id in parent.keys() {
        let mut cur = id.clone();
        for _ in 0..4 {
            match parent.get(&cur) {
                Some((pid, _)) if !pid.is_empty() && pid != "0" && parent.contains_key(pid) => cur = pid.clone(),
                _ => break,
            }
        }
        out.insert(id.clone(), parent.get(&cur).map(|x| x.1.clone()).unwrap_or_default());
    }
    out
}

fn class_tops(api: &str) -> BTreeMap<String, String> {
    if let Some(m) = CLASSES.lock().get(api) {
        return m.clone();
    }
    let file = storage::data_path(&format!("vodclass/{:016x}.json", fnv1a64(api)));
    let tops = match get_json(&api_url(api, "ac=list")) {
        Ok(j) if j.get("class").is_some() => {
            let _ = storage::make_dirs(&storage::data_path("vodclass"));
            storage::write_file(&file, serde_json::to_string(&j.get("class")).unwrap_or_default().as_bytes());
            tops_from_classes(&j)
        }
        _ => storage::read_string(&file)
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|c| tops_from_classes(&json!({ "class": c })))
            .unwrap_or_default(),
    };
    CLASSES.lock().insert(String::from(api), tops.clone());
    tops
}

/// Title match ignoring spaces and punctuation: one contains the other. Some sites ignore the
/// keyword and return their newest entries.
fn relevant(name: &str, keyword: &str) -> bool {
    let norm = |x: &str| -> String { x.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect() };
    let (n, k) = (norm(name), norm(keyword));
    !k.is_empty() && (n.contains(&k) || (!n.is_empty() && k.contains(&n)))
}

// ---------- requests ------------------------------------------------------------------------------

pub fn api_url(api: &str, query: &str) -> String {
    let sep = if api.contains('?') { '&' } else { '?' };
    format!("{api}{sep}{query}")
}

fn get_json(url: &str) -> Result<Value, String> {
    let mut req = Request::get(url);
    req.headers.insert(String::from("User-Agent"), String::from(DEFAULT_UA));
    req.headers.insert(String::from("Accept"), String::from("application/json"));
    req.timeout_sec = 12;
    let res = http::fetch(&req);
    if !res.ok() {
        return Err(if res.error.is_empty() { format!("HTTP {}", res.status) } else { res.error });
    }
    let body = &res.body[res.body.iter().position(|&c| c == b'{').unwrap_or(0)..];
    serde_json::from_slice::<Value>(body).map_err(|_| String::from("不是 JSON 接口"))
}

fn list(j: &Value) -> Vec<Value> {
    j.get("list").and_then(Value::as_array).cloned().unwrap_or_default()
}

pub fn search(rule: &Rule, keyword: &str) -> Result<Vec<SearchItem>, String> {
    let mut items: Vec<SearchItem> = Vec::new();
    let mut other = 0;
    // Short dramas with the keyword in their names often fill the first page; read up to 3
    // pages until the title itself turns up.
    for pg in 1..=3 {
        let q = format!("ac=videolist&wd={}{}", url_encode_component(keyword), if pg > 1 { format!("&pg={pg}") } else { String::new() });
        let j = match get_json(&api_url(&rule.search_url, &q)) {
            Ok(j) => j,
            Err(e) if pg == 1 => return Err(e),
            Err(_) => break,
        };
        let page = list(&j);
        let tops = if rule.media != ANIME && !page.is_empty() { class_tops(&rule.search_url) } else { BTreeMap::new() };
        for v in &page {
            let name = s(v, "vod_name");
            let id = s(v, "vod_id");
            if name.is_empty() || id.is_empty() {
                continue;
            }
            if !relevant(&name, keyword) {
                continue;
            }
            let top = tops.get(&s(v, "type_id")).map(String::as_str).unwrap_or("");
            let m = classify_with(&s(v, "type_name"), top, &name);
            if rule.media != ANIME && m != rule.media {
                other += 1;
                continue;
            }
            let src = api_url(&rule.search_url, &format!("ac=videolist&ids={id}"));
            if !items.iter().any(|x| x.src == src) {
                items.push(SearchItem { name, src });
            }
        }
        let pages = j.get("pagecount").and_then(|p| p.as_i64().or_else(|| p.as_str().and_then(|x| x.parse().ok()))).unwrap_or(1);
        if page.is_empty() || pg >= pages || items.iter().any(|x| x.name.trim() == keyword.trim()) {
            break;
        }
    }
    if items.is_empty() {
        return Err(String::from(if other > 0 { "只有其他分类的结果" } else { "没有结果" }));
    }
    Ok(items)
}

/// The site's latest updates of this mode's type, no keyword (the rule check's last resort:
/// it proves the interface works without depending on what the site carries).
pub fn latest(rule: &Rule) -> Result<Vec<SearchItem>, String> {
    let j = get_json(&api_url(&rule.search_url, "ac=videolist&pg=1"))?;
    let page = list(&j);
    let tops = if rule.media != ANIME && !page.is_empty() { class_tops(&rule.search_url) } else { BTreeMap::new() };
    let mut items: Vec<SearchItem> = Vec::new();
    for v in &page {
        let (name, id) = (s(v, "vod_name"), s(v, "vod_id"));
        if name.is_empty() || id.is_empty() {
            continue;
        }
        let top = tops.get(&s(v, "type_id")).map(String::as_str).unwrap_or("");
        if rule.media != ANIME && classify_with(&s(v, "type_name"), top, &name) != rule.media {
            continue;
        }
        items.push(SearchItem { name, src: api_url(&rule.search_url, &format!("ac=videolist&ids={id}")) });
    }
    if items.is_empty() {
        return Err(String::from("没有结果"));
    }
    Ok(items)
}

fn is_media(u: &str) -> bool {
    let l = lower(u);
    let path = &l[..l.find('?').unwrap_or(l.len())];
    l.starts_with("http") && (path.ends_with(".m3u8") || path.ends_with(".mp4") || l.contains(".m3u8"))
}

/// Lines of one `vod_play_from` / `vod_play_url` pair that hold direct video URLs.
pub fn roads_of(froms: &str, urls: &str) -> Vec<Road> {
    let from_list: Vec<&str> = froms.split("$$$").collect();
    let mut roads = Vec::new();
    for (gi, group) in urls.split("$$$").enumerate() {
        let mut road = Road::default();
        for (ei, ep) in group.split('#').enumerate() {
            let ep = ep.trim();
            if ep.is_empty() {
                continue;
            }
            let (name, url) = match ep.rfind('$') {
                Some(p) => (trim(&ep[..p]), trim(&ep[p + 1..])),
                None => (String::new(), String::from(ep)),
            };
            if !is_media(&url) {
                continue;
            }
            road.names.push(if name.is_empty() { format!("第{}集", ei + 1) } else { name });
            road.urls.push(url);
        }
        if road.urls.is_empty() {
            continue;
        }
        let from = from_list.get(gi).map(|x| x.trim()).unwrap_or("");
        road.name = if from.is_empty() { format!("线路{}", roads.len() + 1) } else { format!("线路{} · {from}", roads.len() + 1) };
        roads.push(road);
    }
    roads
}

pub fn chapters(rule: &Rule, detail_url: &str) -> Result<Vec<Road>, String> {
    let j = get_json(detail_url)?;
    let Some(v) = list(&j).into_iter().next() else { return Err(String::from("条目已下架")) };
    let roads = roads_of(&s(&v, "vod_play_from"), &s(&v, "vod_play_url"));
    if roads.is_empty() {
        let _ = rule;
        return Err(String::from("只有网页播放地址（需要浏览器），没有 m3u8"));
    }
    Ok(roads)
}

pub fn resolve(_rule: &Rule, episode_url: &str) -> Result<VideoSource, String> {
    if !is_media(episode_url) {
        return Err(String::from("不是视频地址"));
    }
    Ok(VideoSource { url: url_escape_unsafe(episode_url), referer: String::new(), user_agent: String::new(), hls: lower(episode_url).contains(".m3u8") })
}

#[cfg(test)]
pub(crate) fn reset_for_tests(sites: Vec<Site>) {
    let mut st = STORE.lock();
    st.sites = sites;
    st.disabled.clear();
    st.loaded = true;
}
