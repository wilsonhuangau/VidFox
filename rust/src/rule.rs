//! Kazumi-format rules. Only XPath mode runs natively; API-mode rules are loaded but reported
//! as unsupported. No rules ship with the app: they are downloaded from a rule repository (a
//! folder with `index.json` and one `<name>.json` per rule). Like Kazumi itself, the default is
//! Kazumi's official repository; the user can enter another one.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::http;
use crate::storage;
use crate::sync::{Lazy, Mutex};
use crate::util::url_encode_component;
use crate::vod;

const REPO_FILE: &str = "rules_repo.txt";
/// Kazumi's official rule repository, Kazumi's own default.
pub const DEFAULT_REPO: &str = "https://github.com/Predidit/KazumiRules";

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub name: String,
    pub version: String,
    pub base_url: String,
    pub search_url: String,
    pub search_list: String,
    pub search_name: String,
    pub search_result: String,
    pub chapter_roads: String,
    pub chapter_result: String,
    pub user_agent: String,
    pub referer: String,
    pub search_mode: String,
    pub chapter_mode: String,
    pub use_post: bool,
    /// "" for a Kazumi XPath rule, "vod" for a 采集站 (MacCMS JSON API, see `vod`).
    pub kind: String,
    /// Mode the rule was listed for: 0 动漫, 1 电影, 2 电视剧 (采集站 results are filtered by it).
    pub media: u8,
}

fn s(j: &Value, k: &str) -> String {
    j.get(k).and_then(Value::as_str).map(String::from).unwrap_or_default()
}

impl Rule {
    pub fn from_json(j: &Value) -> Option<Rule> {
        if !j.is_object() {
            return None;
        }
        let name = s(j, "name");
        if name.is_empty() {
            return None;
        }
        let mode = |k: &str| String::from(if s(j, k) == "api" { "api" } else { "xpath" });
        Some(Rule {
            name,
            version: s(j, "version"),
            base_url: s(j, "baseURL"),
            search_url: s(j, "searchURL"),
            search_list: s(j, "searchList"),
            search_name: s(j, "searchName"),
            search_result: s(j, "searchResult"),
            chapter_roads: s(j, "chapterRoads"),
            chapter_result: s(j, "chapterResult"),
            user_agent: s(j, "userAgent"),
            referer: s(j, "referer"),
            search_mode: mode("searchMode"),
            chapter_mode: mode("chapterMode"),
            use_post: j.get("usePost").and_then(Value::as_bool).unwrap_or(false),
            ..Default::default()
        })
    }

    pub fn is_vod(&self) -> bool {
        self.kind == vod::KIND
    }

    pub fn supported(&self) -> bool {
        if self.is_vod() {
            return !self.search_url.is_empty();
        }
        self.search_mode == "xpath"
            && self.chapter_mode == "xpath"
            && !self.search_url.is_empty()
            && !self.search_list.is_empty()
            && !self.chapter_roads.is_empty()
    }

    pub fn effective_referer(&self) -> &str {
        if self.referer.is_empty() { &self.base_url } else { &self.referer }
    }
}

/// Download speed per rule from the last rule check (bytes/s; 0 = could not download).
static SPEEDS: Lazy<Mutex<BTreeMap<String, u64>>> = Lazy::new(|| {
    let m = storage::read_string(&storage::data_path("rule_speed.json"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    Mutex::new(m)
});

pub fn speed(name: &str) -> Option<u64> {
    SPEEDS.lock().get(name).copied()
}

/// Replaces the speeds of the checked rules of one mode (`m` holds every rule checked), keeping
/// those of the other mode's sources.
pub fn set_speeds(m: BTreeMap<String, u64>) {
    let mut sp = SPEEDS.lock();
    let vod_check = m.keys().any(|k| vod::is_site(k));
    sp.retain(|k, _| vod::is_site(k) != vod_check);
    sp.extend(m);
    if let Ok(text) = serde_json::to_string(&*sp) {
        storage::write_file(&storage::data_path("rule_speed.json"), text.as_bytes());
    }
}

/// A source whose site is gone (domain does not resolve, parked / for-sale page, search page
/// 404): rule checks skip it until the entry is removed (设置 → 失效源黑名单) or the rule changes
/// (an update from GitHub may point it at a new domain). A domain can also be blocked in one
/// country only, which is why the user can clear the list.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Dead {
    pub reason: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub search_url: String,
}

static DEAD: Lazy<Mutex<BTreeMap<String, Dead>>> = Lazy::new(|| {
    let m = storage::read_string(&storage::data_path("rule_blacklist.json")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    Mutex::new(m)
});

fn save_dead(m: &BTreeMap<String, Dead>) {
    if let Ok(text) = serde_json::to_string(m) {
        storage::write_file(&storage::data_path("rule_blacklist.json"), text.as_bytes());
    }
}

/// Blacklisted, and the rule is still the one that failed.
pub fn is_blacklisted(rule: &Rule) -> bool {
    DEAD.lock().get(&rule.name).map_or(false, |d| d.version == rule.version && d.search_url == rule.search_url)
}

pub fn blacklist_add(rule: &Rule, reason: &str) {
    let mut m = DEAD.lock();
    m.insert(rule.name.clone(), Dead { reason: reason.into(), version: rule.version.clone(), search_url: rule.search_url.clone() });
    save_dead(&m);
}

/// (name, reason) of the entries that still apply to a rule of the current mode.
pub fn blacklist() -> Vec<(String, String)> {
    let rules = all();
    let m = DEAD.lock();
    rules
        .iter()
        .filter_map(|r| m.get(&r.name).filter(|d| d.version == r.version && d.search_url == r.search_url).map(|d| (r.name.clone(), d.reason.clone())))
        .collect()
}

/// Removes one entry, or every entry with `None`. Returns how many went.
pub fn blacklist_remove(name: Option<&str>) -> usize {
    let mut m = DEAD.lock();
    let n = match name {
        Some(name) => m.remove(name).is_some() as usize,
        None => {
            let n = m.len();
            m.clear();
            n
        }
    };
    save_dead(&m);
    n
}

/// One line (线路) of a source as the last check found it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LineCheck {
    pub name: String,
    pub ok: bool,
    #[serde(default)]
    pub detail: String,
}

/// Per source: the lines of the last check and the ones hidden from episode lists.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Lines {
    #[serde(default)]
    pub checked: Vec<LineCheck>,
    #[serde(default)]
    pub blocked: Vec<String>,
}

static LINES: Lazy<Mutex<BTreeMap<String, Lines>>> = Lazy::new(|| {
    let m = storage::read_string(&storage::data_path("rule_lines.json")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    Mutex::new(m)
});

fn save_lines(m: &BTreeMap<String, Lines>) {
    if let Ok(text) = serde_json::to_string(m) {
        storage::write_file(&storage::data_path("rule_lines.json"), text.as_bytes());
    }
}

pub fn lines(name: &str) -> Lines {
    LINES.lock().get(name).cloned().unwrap_or_default()
}

/// After a check: the lines found, with the failed ones blocked.
pub fn set_checked_lines(name: &str, checked: Vec<LineCheck>) {
    let mut m = LINES.lock();
    let blocked = checked.iter().filter(|l| !l.ok).map(|l| l.name.clone()).collect();
    m.insert(String::from(name), Lines { checked, blocked });
    save_lines(&m);
}

pub fn set_line_blocked(name: &str, line: &str, blocked: bool) {
    let mut m = LINES.lock();
    let e = m.entry(String::from(name)).or_default();
    e.blocked.retain(|l| l != line);
    if blocked {
        e.blocked.push(String::from(line));
    }
    save_lines(&m);
}

/// Keys of a source's lines, as stored in `Lines`: the name without the "线路N · " numbering
/// (采集站 number their m3u8 groups per title), "#2"… for repeats.
pub fn line_keys(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let base = match n.split_once(" · ") {
            Some((head, rest)) if head.starts_with("线路") => rest,
            _ => n.as_str(),
        };
        let base = String::from(base.trim());
        let dup = out.iter().filter(|k| k.split('#').next() == Some(base.as_str())).count();
        out.push(if dup == 0 { base } else { alloc::format!("{base}#{}", dup + 1) });
    }
    out
}

/// The lines of `roads` that are not blocked for `rule_name`; all of them when every one is.
pub fn filter_roads(rule_name: &str, roads: Vec<crate::engine::Road>) -> Vec<crate::engine::Road> {
    let blocked = lines(rule_name).blocked;
    if blocked.is_empty() {
        return roads;
    }
    let keys = line_keys(&roads.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
    let kept: Vec<crate::engine::Road> = roads.iter().zip(&keys).filter(|(_, k)| !blocked.contains(k)).map(|(r, _)| r.clone()).collect();
    if kept.is_empty() { roads } else { kept }
}

/// Rank of a source by measured speed (best first) once a rule check has run, or -1.
pub fn playable_rank(name: &str) -> i32 {
    let sp = SPEEDS.lock();
    let is_vod = vod::is_site(name);
    if sp.iter().any(|(k, &v)| v > 0 && vod::is_site(k) == is_vod) {
        let mut ok: Vec<(&String, &u64)> = sp.iter().filter(|(k, v)| **v > 0 && vod::is_site(k) == is_vod).collect();
        ok.sort_by(|a, b| b.1.cmp(a.1));
        return ok.iter().position(|(n, _)| n.as_str() == name).map(|i| i as i32).unwrap_or(-1);
    }
    -1
}

#[derive(Default)]
struct State {
    rules: Vec<Rule>,
    disabled: BTreeSet<String>,
    bundled: String,
    user: String,
}

static STORE: Lazy<Mutex<State>> = Lazy::new(|| Mutex::new(State::default()));

fn load_dir(dir: &str, out: &mut BTreeMap<String, Rule>) {
    let Some(entries) = crate::host::list_dir(dir) else { return };
    for (n, _) in entries {
        if n.len() < 6 || !n.ends_with(".json") || n == "index.json" {
            continue;
        }
        let Some(text) = storage::read_string(&format!("{dir}/{n}")) else { continue };
        if let Ok(j) = serde_json::from_str::<Value>(&text) {
            if let Some(r) = Rule::from_json(&j) {
                out.insert(r.name.clone(), r);
            }
        }
    }
}

fn save_disabled(st: &State) {
    let list: Vec<&String> = st.disabled.iter().collect();
    let text = serde_json::to_string(&list).unwrap_or_default();
    storage::write_file(&storage::data_path("disabled_rules.json"), text.as_bytes());
}

/// Loads the rules in `bundled` (empty in release builds; tests and the CLI pass a folder),
/// then the user's downloaded copies (same name wins).
pub fn load(bundled: &str, user: &str) {
    let mut m = BTreeMap::new();
    load_dir(bundled, &mut m);
    load_dir(user, &mut m);
    let mut rules: Vec<Rule> = m.into_values().collect();
    rules.sort_by(|a, b| b.supported().cmp(&a.supported()).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));

    let mut st = STORE.lock();
    st.bundled = String::from(bundled);
    st.user = String::from(user);
    st.disabled.clear();
    let path = storage::data_path("disabled_rules.json");
    if let Some(text) = storage::read_string(&path) {
        if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&text) {
            st.disabled.extend(a.iter().filter_map(|v| v.as_str().map(String::from)));
        }
    }
    st.rules = rules;
}

/// The rules of the current mode: Kazumi rules for 动漫, 采集站 for 电影 / 电视剧.
pub fn all() -> Vec<Rule> {
    all_for(crate::stores::media())
}

pub fn all_for(media: u8) -> Vec<Rule> {
    if media == vod::ANIME { STORE.lock().rules.clone() } else { vod::rules(media) }
}

/// A rule of either kind by name.
pub fn find(name: &str) -> Option<Rule> {
    let r = STORE.lock().rules.iter().find(|r| r.name == name).cloned();
    r.or_else(|| vod::find(name))
}

/// Supported and enabled rules of the current mode, known-playable sources first.
pub fn enabled() -> Vec<Rule> {
    enabled_for(crate::stores::media())
}

pub fn enabled_for(media: u8) -> Vec<Rule> {
    if media != vod::ANIME {
        let mut out: Vec<Rule> = vod::rules(media).into_iter().filter(|r| vod::is_enabled(&r.name)).collect();
        out.sort_by_key(|r| {
            let x = playable_rank(&r.name);
            if x < 0 { 1000 } else { x }
        });
        return out;
    }
    let st = STORE.lock();
    let mut out: Vec<Rule> = st.rules.iter().filter(|r| r.supported() && !st.disabled.contains(&r.name)).cloned().collect();
    let key = |r: &Rule| {
        let x = playable_rank(&r.name);
        if x < 0 { 1000 } else { x }
    };
    out.sort_by_key(key); // stable
    out
}

pub fn is_enabled(name: &str) -> bool {
    if vod::is_site(name) {
        return vod::is_enabled(name);
    }
    !STORE.lock().disabled.contains(name)
}

pub fn set_enabled(name: &str, on: bool) {
    if vod::is_site(name) {
        return vod::set_enabled(name, on);
    }
    let mut st = STORE.lock();
    if on {
        st.disabled.remove(name);
    } else {
        st.disabled.insert(String::from(name));
    }
    save_disabled(&st);
}

/// The rule repository the user entered, or the default.
pub fn repo() -> String {
    let r = storage::read_string(&storage::data_path(REPO_FILE)).map(|t| String::from(t.trim())).unwrap_or_default();
    if r.is_empty() { String::from(DEFAULT_REPO) } else { r }
}

/// Base URL that `index.json` and the rule files sit under. A GitHub repository page
/// (`https://github.com/owner/repo`, optionally `/tree/<branch>`) is turned into its raw
/// address; anything else is used as given.
pub fn repo_base(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix("/index.json").unwrap_or(url);
    if let Some(rest) = url.strip_prefix("https://github.com/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 2 {
            let (owner, name) = (parts[0], parts[1].trim_end_matches(".git"));
            let (branch, sub) = if parts.len() >= 4 && parts[2] == "tree" { (parts[3], parts[4..].join("/")) } else { ("main", String::new()) };
            let sub = if sub.is_empty() { sub } else { format!("{sub}/") };
            return format!("https://raw.githubusercontent.com/{owner}/{name}/{branch}/{sub}");
        }
    }
    format!("{url}/")
}

/// A repository address is accepted with or without a scheme: `github.com/o/r` is shorthand
/// for `https://github.com/o/r`. Strays around the address are dropped.
pub fn normalize_repo_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    if url.starts_with("http://") || url.starts_with("https://") {
        String::from(url)
    } else {
        format!("https://{url}")
    }
}

struct RepoCtx {
    url: String,
    base: String,
    bundled: String,
    user: String,
}

fn repo_ctx(url: &str) -> Result<RepoCtx, String> {
    let url = if url.trim().is_empty() { repo() } else { normalize_repo_url(url) };
    if url.is_empty() {
        return Err(String::from("还没有设置规则仓库地址"));
    }
    let base = repo_base(&url);
    let (bundled, user) = {
        let st = STORE.lock();
        (st.bundled.clone(), st.user.clone())
    };
    Ok(RepoCtx { url, base, bundled, user })
}

fn remember_repo(ctx: &RepoCtx) {
    storage::write_file(&storage::data_path(REPO_FILE), ctx.url.as_bytes());
    let _ = storage::make_dirs(&ctx.user);
}

fn save_downloaded_rule(user: &str, name: &str, body: &[u8]) -> bool {
    let valid = serde_json::from_slice::<Value>(body).ok().and_then(|j| Rule::from_json(&j)).is_some();
    valid && storage::write_file(&format!("{user}/{name}.json"), body)
}

/// Downloads index.json and every rule from `url` (empty = the saved repository) into the user
/// folder and remembers the repository. Returns the number updated.
pub fn update_from_repo(url: &str) -> Result<i32, String> {
    let ctx = repo_ctx(url)?;
    let res = http::fetch(&http::Request::get(&format!("{}index.json", ctx.base)));
    if !res.ok() {
        return Err(format!("index.json: {}", res.error));
    }
    let Ok(Value::Array(idx)) = serde_json::from_slice::<Value>(&res.body) else {
        return Err(String::from("index.json 格式错误"));
    };
    remember_repo(&ctx);
    let mut count = 0;
    for e in &idx {
        let name = s(e, "name");
        if name.is_empty() {
            continue;
        }
        let rr = http::fetch(&http::Request::get(&format!("{}{}.json", ctx.base, url_encode_component(&name))));
        if !rr.ok() {
            continue;
        }
        if save_downloaded_rule(&ctx.user, &name, &rr.body) {
            count += 1;
        }
    }
    load(&ctx.bundled, &ctx.user);
    Ok(count)
}

const GITHUB_API: &str = "https://api.github.com";

/// GitHub contents API endpoint for a repository URL, including `tree/<branch>/<subfolder>`.
/// `api` is the API host; tests point it at the local HTTP server.
pub(crate) fn contents_url(url: &str, api: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return Err(String::from("列出全部规则只支持 GitHub 仓库地址；其他仓库请按 index.json 更新"));
    };
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(String::from("规则仓库地址不是有效的 GitHub 仓库"));
    }
    let owner = parts[0];
    let repo = parts[1].trim_end_matches(".git");
    let (branch, sub) = if parts.len() >= 4 && parts[2] == "tree" {
        (parts[3], parts[4..].join("/"))
    } else {
        ("main", String::new())
    };
    let path = if sub.is_empty() {
        String::new()
    } else {
        format!("/{}", sub.split('/').map(url_encode_component).collect::<Vec<_>>().join("/"))
    };
    let mut out = format!("{api}/repos/{owner}/{repo}/contents{path}");
    if branch != "main" {
        out.push_str(&format!("?ref={}", url_encode_component(branch)));
    }
    Ok(out)
}

/// Downloads every `.json` file listed by a GitHub contents API response into `user`. Kept
/// separate from the repo/repository bookkeeping so it can be tested without global state.
pub(crate) fn fetch_all_rules(endpoint: &str, user: &str) -> Result<i32, String> {
    let res = http::fetch(&http::Request::get(endpoint));
    if !res.ok() {
        let detail = if res.status == 403 {
            String::from("GitHub API 次数用完（未登录每小时 60 次），请稍后再试")
        } else {
            res.error.clone()
        };
        return Err(format!("列出规则: {detail}"));
    }
    let listing = serde_json::from_slice::<Value>(&res.body).ok();
    let Some(Value::Array(entries)) = listing.as_ref() else {
        return Err(String::from("GitHub 规则列表格式错误"));
    };
    let _ = storage::make_dirs(user);
    let mut count = 0;
    for e in entries {
        if e.get("type").and_then(Value::as_str) != Some("file") {
            continue;
        }
        let name = s(e, "name");
        if name.len() < 6 || !name.ends_with(".json") || name == "index.json" {
            continue;
        }
        let download = s(e, "download_url");
        if download.is_empty() {
            continue;
        }
        let rr = http::fetch(&http::Request::get(&download));
        if !rr.ok() {
            continue;
        }
        // The contents API names include the extension; save_downloaded_rule adds ".json".
        let stem = name.trim_end_matches(".json");
        if save_downloaded_rule(user, stem, &rr.body) {
            count += 1;
        }
    }
    Ok(count)
}

/// Lists every `.json` in a GitHub rule repository through its contents API and downloads them,
/// including rules the upstream marked `deprecated` (and therefore left out of index.json).
/// `api` is the API host; the public entry point uses GitHub's.
pub(crate) fn update_all_with_api(url: &str, api: &str) -> Result<i32, String> {
    let ctx = repo_ctx(url)?;
    let endpoint = contents_url(&ctx.url, api)?;
    let count = fetch_all_rules(&endpoint, &ctx.user)?;
    storage::write_file(&storage::data_path(REPO_FILE), ctx.url.as_bytes());
    load(&ctx.bundled, &ctx.user);
    Ok(count)
}

/// Downloads all rules of `url` (empty = the saved repository), not just those in index.json.
pub fn update_from_repo_all(url: &str) -> Result<i32, String> {
    update_all_with_api(url, GITHUB_API)
}
