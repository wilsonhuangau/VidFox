//! The C ABI used by the C++ app (`src/core/*.cpp` wrap it in the old kz:: classes).
//! Strings are UTF-8; every returned `char*` / byte buffer is malloc'd and released with
//! `kz_free`. Structured values cross as JSON.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use serde::Serialize;
use serde_json::{json, Value};

use crate::host::from_cstr;
use crate::{bangumi, check, douban, download, engine, http, rule, storage, stores, util, vod};

extern "C" {
    fn free(p: *mut c_void);
}

unsafe fn arg(p: *const c_char) -> String {
    from_cstr(p)
}

fn ret_bytes(mut v: Vec<u8>, len: *mut usize) -> *mut u8 {
    if !len.is_null() {
        unsafe { *len = v.len() };
    }
    v.push(0); // also usable as a C string
    let p = v.as_mut_ptr();
    core::mem::forget(v);
    p
}

fn ret(s: String) -> *mut c_char {
    ret_bytes(s.into_bytes(), core::ptr::null_mut()) as *mut c_char
}

fn ret_json<T: Serialize + ?Sized>(v: &T) -> *mut c_char {
    ret(serde_json::to_string(v).unwrap_or_else(|_| String::from("null")))
}

fn parse(p: *const c_char) -> Value {
    serde_json::from_str(&unsafe { arg(p) }).unwrap_or(Value::Null)
}

#[no_mangle]
pub extern "C" fn kz_free(p: *mut c_void) {
    unsafe { free(p) }
}

// ---------- storage ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kz_data_root() -> *mut c_char {
    ret(String::from(storage::data_root()))
}

#[no_mangle]
pub unsafe extern "C" fn kz_read_file(path: *const c_char, len: *mut usize) -> *mut u8 {
    match storage::read_file(&arg(path)) {
        Some(b) => ret_bytes(b, len),
        None => core::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_write_file(path: *const c_char, data: *const u8, len: usize) -> bool {
    let d = if len == 0 { &[][..] } else { core::slice::from_raw_parts(data, len) };
    storage::write_file(&arg(path), d)
}

/// 0, or the errno of the failure.
#[no_mangle]
pub unsafe extern "C" fn kz_make_dirs(path: *const c_char) -> c_int {
    match storage::make_dirs(&arg(path)) {
        Ok(()) => 0,
        Err(e) => if e == 0 { -1 } else { e },
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_file_exists(path: *const c_char) -> bool {
    storage::file_exists(&arg(path))
}

#[no_mangle]
pub unsafe extern "C" fn kz_file_size(path: *const c_char) -> i64 {
    storage::file_size(&arg(path))
}

#[no_mangle]
pub unsafe extern "C" fn kz_remove_tree(path: *const c_char) -> bool {
    storage::remove_tree(&arg(path))
}

#[no_mangle]
pub unsafe extern "C" fn kz_sanitize_file_name(s: *const c_char) -> *mut c_char {
    ret(storage::sanitize_file_name(&arg(s)))
}

// ---------- http / url ------------------------------------------------------------------------

#[repr(C)]
pub struct KzHttpResponse {
    pub status: i64,
    pub body: *mut u8,
    pub body_len: usize,
    pub effective_url: *mut c_char,
    pub error: *mut c_char,
}

#[no_mangle]
pub extern "C" fn kz_http_global_init() {
    http::global_init();
}

/// `req`: {"method","url","headers":{...},"timeout"}; the body is passed separately.
#[no_mangle]
pub unsafe extern "C" fn kz_http_fetch(req: *const c_char, body: *const u8, body_len: usize, out: *mut KzHttpResponse) {
    let j = parse(req);
    let mut r = http::Request::get(j.get("url").and_then(Value::as_str).unwrap_or(""));
    if let Some(m) = j.get("method").and_then(Value::as_str) {
        r.method = String::from(m);
    }
    r.headers = http::headers_from_json(j.get("headers").unwrap_or(&Value::Null));
    if let Some(t) = j.get("timeout").and_then(Value::as_i64) {
        r.timeout_sec = t;
    }
    if body_len > 0 {
        r.body = Vec::from(core::slice::from_raw_parts(body, body_len));
    }
    let res = http::fetch(&r);
    let mut len = 0usize;
    let o = &mut *out;
    o.status = res.status;
    o.body = ret_bytes(res.body, &mut len);
    o.body_len = len;
    o.effective_url = ret(res.effective_url);
    o.error = ret(res.error);
}

#[no_mangle]
pub unsafe extern "C" fn kz_url_encode_component(s: *const c_char) -> *mut c_char {
    ret(util::url_encode_component(&arg(s)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_url_decode(s: *const c_char) -> *mut c_char {
    ret(util::url_decode(&arg(s)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_url_resolve(base: *const c_char, rel: *const c_char) -> *mut c_char {
    ret(http::url_resolve(&arg(base), &arg(rel)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_url_origin(s: *const c_char) -> *mut c_char {
    ret(util::url_origin(&arg(s)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_url_query_param(url: *const c_char, key: *const c_char) -> *mut c_char {
    ret(util::url_query_param(&arg(url), &arg(key)))
}

// ---------- rules -----------------------------------------------------------------------------

fn rules_json(rules: &[rule::Rule]) -> *mut c_char {
    let arr: Vec<Value> = rules
        .iter()
        .map(|r| {
            let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
            v["supported"] = Value::Bool(r.supported());
            v
        })
        .collect();
    ret_json(&arr)
}

#[no_mangle]
pub unsafe extern "C" fn kz_rules_load(bundled: *const c_char, user: *const c_char) {
    rule::load(&arg(bundled), &arg(user));
}

#[no_mangle]
pub extern "C" fn kz_rules_all() -> *mut c_char {
    rules_json(&rule::all())
}

#[no_mangle]
pub extern "C" fn kz_rules_enabled() -> *mut c_char {
    rules_json(&rule::enabled())
}

#[no_mangle]
pub unsafe extern "C" fn kz_rules_playable_rank(name: *const c_char) -> c_int {
    rule::playable_rank(&arg(name))
}

#[no_mangle]
pub unsafe extern "C" fn kz_rules_is_enabled(name: *const c_char) -> bool {
    rule::is_enabled(&arg(name))
}

#[no_mangle]
pub unsafe extern "C" fn kz_rules_set_enabled(name: *const c_char, on: bool) {
    rule::set_enabled(&arg(name), on)
}

#[no_mangle]
pub extern "C" fn kz_rules_repo() -> *mut c_char {
    ret(rule::repo())
}

/// Downloads the rules from `url` (empty = the saved repository). Number of rules updated, or
/// -1 with `*err` set.
#[no_mangle]
pub unsafe extern "C" fn kz_rules_update(url: *const c_char, err: *mut *mut c_char) -> c_int {
    match rule::update_from_repo(&arg(url)) {
        Ok(n) => n,
        Err(e) => {
            if !err.is_null() {
                *err = ret(e);
            }
            -1
        }
    }
}

/// Downloads every rule file in a GitHub repository (including deprecated ones). Number of
/// rules updated, or -1 with `*err` set.
#[no_mangle]
pub unsafe extern "C" fn kz_rules_update_all(url: *const c_char, err: *mut *mut c_char) -> c_int {
    match rule::update_from_repo_all(&arg(url)) {
        Ok(n) => n,
        Err(e) => {
            if !err.is_null() {
                *err = ret(e);
            }
            -1
        }
    }
}

// ---------- engine ----------------------------------------------------------------------------

fn with_rule<T>(name: &str, f: impl FnOnce(&rule::Rule) -> Result<T, String>) -> Result<T, String> {
    match rule::find(name) {
        Some(r) => f(&r),
        None => Err(alloc::format!("规则不存在：{name}")),
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_engine_search(rule: *const c_char, keyword: *const c_char) -> *mut c_char {
    let kw = arg(keyword);
    match with_rule(&arg(rule), |r| engine::search(r, &kw)) {
        Ok(items) => ret_json(&json!({ "items": items, "error": "" })),
        Err(e) => ret_json(&json!({ "items": [], "error": e })),
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_engine_chapters(rule: *const c_char, detail_url: *const c_char) -> *mut c_char {
    let url = arg(detail_url);
    match with_rule(&arg(rule), |r| engine::chapters(r, &url)) {
        Ok(roads) => ret_json(&json!({ "roads": roads, "error": "" })),
        Err(e) => ret_json(&json!({ "roads": [], "error": e })),
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_engine_resolve(rule: *const c_char, episode_url: *const c_char) -> *mut c_char {
    let url = arg(episode_url);
    match with_rule(&arg(rule), |r| engine::resolve(r, &url)) {
        Ok(src) => ret_json(&json!({ "ok": true, "source": src, "error": "" })),
        Err(e) => ret_json(&json!({ "ok": false, "error": e })),
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_engine_extract_player_url(html: *const c_char) -> *mut c_char {
    ret(engine::extract_player_url(&arg(html)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_engine_find_media_url(text: *const c_char) -> *mut c_char {
    ret(engine::find_media_url(&arg(text)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_engine_looks_like_media(url: *const c_char) -> bool {
    engine::looks_like_media(&arg(url))
}

// ---------- downloads -------------------------------------------------------------------------

fn task_value(t: &download::Task) -> Value {
    let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
    v["speed"] = json!(t.speed);
    v["stateText"] = json!(t.state_text());
    v["progress"] = json!(t.progress());
    v
}

#[no_mangle]
pub extern "C" fn kz_dl_start() {
    download::start();
    // Called once at start: refresh the offline copies of the favourites.
    crate::offline::keep_favorites();
}

#[no_mangle]
pub extern "C" fn kz_dl_stop() {
    download::stop();
}

/// A video started (true) or stopped (false) playing: downloads use fewer connections meanwhile.
#[no_mangle]
pub extern "C" fn kz_dl_set_playback(on: bool) {
    download::set_playback(on);
}

/// Quitting: aborts all HTTP transfers and waits (up to `timeout_ms`) until none is running.
/// False if some were still running at the timeout.
#[no_mangle]
pub extern "C" fn kz_http_shutdown(timeout_ms: u32) -> bool {
    crate::http::shutdown(timeout_ms)
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_enqueue(rule: *const c_char, title: *const c_char, episode: *const c_char, url: *const c_char) -> bool {
    download::enqueue(&arg(rule), &arg(title), &arg(episode), &arg(url))
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_batch(title: *const c_char, op: *const c_char) -> c_int {
    download::batch(&arg(title), &arg(op)) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_pause(id: *const c_char) {
    download::pause(&arg(id))
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_resume(id: *const c_char) {
    download::resume(&arg(id))
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_remove(id: *const c_char) {
    download::remove(&arg(id))
}

#[no_mangle]
pub extern "C" fn kz_dl_tasks() -> *mut c_char {
    let arr: Vec<Value> = download::tasks().iter().map(task_value).collect();
    ret_json(&arr)
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_local_file_for(rule: *const c_char, url: *const c_char) -> *mut c_char {
    ret(download::local_file_for(&arg(rule), &arg(url)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_make_id(rule: *const c_char, url: *const c_char) -> *mut c_char {
    ret(download::make_id(&arg(rule), &arg(url)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_dl_task_dir(task: *const c_char) -> *mut c_char {
    let t: download::Task = serde_json::from_value(parse(task)).unwrap_or_default();
    ret(download::task_dir(&t))
}

/// Synchronous download (CLI/tests): {"ok","error","task"}.
#[no_mangle]
pub unsafe extern "C" fn kz_dl_download_source(task: *const c_char, source: *const c_char) -> *mut c_char {
    let mut t: download::Task = serde_json::from_value(parse(task)).unwrap_or_default();
    let src: engine::VideoSource = serde_json::from_value(parse(source)).unwrap_or_default();
    let r = download::download_source(&mut t, &src);
    let err = r.as_ref().err().cloned().unwrap_or_default();
    ret_json(&json!({ "ok": r.is_ok(), "error": err, "task": task_value(&t) }))
}

// ---------- history / favourites / anime ------------------------------------------------------------

/// Starts checking every supported rule in the background; false if one is running.
#[no_mangle]
pub extern "C" fn kz_check_start() -> bool {
    check::start(check::source_threads())
}

#[no_mangle]
pub extern "C" fn kz_check_status() -> *mut c_char {
    ret_json(&check::status())
}

#[no_mangle]
pub extern "C" fn kz_check_cancel() {
    check::cancel()
}

/// Speed measured by the last rule check in bytes/s: 0 = could not download, -1 = not checked.
#[no_mangle]
pub unsafe extern "C" fn kz_rules_speed(name: *const c_char) -> i64 {
    rule::speed(&arg(name)).map(|v| v as i64).unwrap_or(-1)
}

/// {checked:[{name, ok, detail}], blocked:[name]} of a source.
#[no_mangle]
pub unsafe extern "C" fn kz_rules_lines(name: *const c_char) -> *mut c_char {
    ret_json(&rule::lines(&arg(name)))
}

/// [{name, reason}]: blacklisted sources of the current mode (skipped by rule checks).
#[no_mangle]
pub extern "C" fn kz_rules_blacklist() -> *mut c_char {
    let list: Vec<Value> = rule::blacklist().into_iter().map(|(n, r)| serde_json::json!({ "name": n, "reason": r })).collect();
    ret_json(&Value::Array(list))
}

/// Removes one blacklist entry, or all of them when `name` is empty. Returns how many went.
#[no_mangle]
pub unsafe extern "C" fn kz_rules_blacklist_remove(name: *const c_char) -> i32 {
    let n = arg(name);
    rule::blacklist_remove(if n.is_empty() { None } else { Some(&n) }) as i32
}

#[no_mangle]
pub unsafe extern "C" fn kz_rules_set_line_blocked(name: *const c_char, line: *const c_char, blocked: bool) {
    rule::set_line_blocked(&arg(name), &arg(line), blocked);
}

#[no_mangle]
pub extern "C" fn kz_settings_download_workers() -> c_int {
    stores::download_workers() as c_int
}

/// Ad check report for an m3u8 URL (CLI).
#[no_mangle]
pub unsafe extern "C" fn kz_debug_ads(url: *const c_char, referer: *const c_char) -> *mut c_char {
    let src = crate::engine::VideoSource { url: arg(url), referer: arg(referer), hls: true, ..Default::default() };
    ret(crate::download::ad_report(&src))
}

#[no_mangle]
pub extern "C" fn kz_settings_skip_ads() -> bool {
    stores::skip_ads()
}

#[no_mangle]
pub extern "C" fn kz_settings_fast_scale() -> bool {
    stores::fast_scale()
}

#[no_mangle]
pub extern "C" fn kz_settings_set_fast_scale(on: bool) {
    stores::set_fast_scale(on);
}

#[no_mangle]
pub extern "C" fn kz_settings_set_skip_ads(on: bool) {
    stores::set_skip_ads(on);
}

#[no_mangle]
pub extern "C" fn kz_settings_rule_all() -> bool {
    stores::rule_all()
}

#[no_mangle]
pub extern "C" fn kz_settings_set_rule_all(on: bool) {
    stores::set_rule_all(on);
}

#[no_mangle]
pub extern "C" fn kz_settings_set_download_workers(n: c_int) {
    stores::set_download_workers(n.max(1) as u32);
}

#[no_mangle]
pub extern "C" fn kz_history_load() {
    stores::history_load();
}

#[no_mangle]
pub unsafe extern "C" fn kz_history_record(entry: *const c_char) {
    if let Ok(e) = serde_json::from_value(parse(entry)) {
        stores::history_record(e);
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_history_position_for(url: *const c_char) -> f64 {
    stores::history_position_for(&arg(url))
}

#[no_mangle]
pub extern "C" fn kz_history_entries() -> *mut c_char {
    ret_json(&stores::history_entries())
}

#[no_mangle]
pub unsafe extern "C" fn kz_history_remove(rule: *const c_char, detail: *const c_char) {
    stores::history_remove(&arg(rule), &arg(detail));
}

#[no_mangle]
pub extern "C" fn kz_history_clear() {
    stores::history_clear();
}

#[no_mangle]
pub extern "C" fn kz_fav_load() {
    stores::favorites_load();
}

#[no_mangle]
pub unsafe extern "C" fn kz_fav_key(bgm: i64, name: *const c_char, rule: *const c_char, detail: *const c_char) -> *mut c_char {
    ret(stores::favorite_key(stores::media(), bgm, &arg(name), &arg(rule), &arg(detail)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_fav_contains(key: *const c_char) -> bool {
    stores::favorites_contains(&arg(key))
}

#[no_mangle]
pub unsafe extern "C" fn kz_fav_toggle(fav: *const c_char) -> bool {
    let mut v = parse(fav);
    if v.is_object() && v.get("media").map_or(true, |m| m.as_i64().unwrap_or(-1) < 0) {
        v["media"] = json!(stores::media()); // favourited in the current mode
    }
    match serde_json::from_value(v) {
        Ok(f) => stores::favorites_toggle(f),
        Err(_) => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn kz_fav_remove(key: *const c_char) {
    stores::favorites_remove(&arg(key))
}

#[no_mangle]
pub extern "C" fn kz_fav_list() -> *mut c_char {
    ret_json(&stores::favorites_list())
}

/// Favourites of the current mode with new episodes not yet watched: `[{name, unwatched}]`.
#[no_mangle]
pub extern "C" fn kz_fav_updates() -> *mut c_char {
    let list: Vec<Value> = crate::offline::unwatched(stores::media()).into_iter().map(|(name, n)| json!({ "name": name, "unwatched": n })).collect();
    ret_json(&list)
}

#[no_mangle]
pub extern "C" fn kz_anime_load() {
    stores::anime_load();
}

#[no_mangle]
pub unsafe extern "C" fn kz_anime_get(name: *const c_char) -> *mut c_char {
    ret_json(&stores::anime_get(&arg(name)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_anime_remember_info(name: *const c_char, bgm: i64, cover: *const c_char) {
    stores::anime_remember_info(&arg(name), bgm, &arg(cover), stores::media())
}

#[no_mangle]
pub unsafe extern "C" fn kz_anime_remember_source(name: *const c_char, rule: *const c_char, detail: *const c_char, title: *const c_char) {
    stores::anime_remember_source(&arg(name), &arg(rule), &arg(detail), &arg(title))
}

#[no_mangle]
pub unsafe extern "C" fn kz_anime_remember_road(name: *const c_char, road: c_int) {
    stores::anime_remember_road(&arg(name), road)
}

// ---------- modes: 动漫 / 电影 / 电视剧 ------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kz_media_get() -> c_int {
    stores::media() as c_int
}

#[no_mangle]
pub extern "C" fn kz_media_set(m: c_int) {
    stores::set_media(m.clamp(0, 2) as u8)
}

/// Names of the Douban hot lists of the current mode (JSON array).
#[no_mangle]
pub extern "C" fn kz_douban_lists() -> *mut c_char {
    ret_json(&douban::list_names(stores::media()))
}

#[no_mangle]
pub extern "C" fn kz_douban_hot(list: c_int, offset: i64, err: *mut *mut c_char) -> *mut c_char {
    text_with_err(douban::hot(stores::media(), list.max(0) as usize, offset), err)
}

/// [{key, name, api, enabled, speed}] (speed: bytes/s from the last check, -1 unknown).
#[no_mangle]
pub extern "C" fn kz_vod_sites() -> *mut c_char {
    let list: Vec<Value> = vod::sites()
        .iter()
        .map(|x| {
            json!({ "key": x.key, "name": x.name, "api": x.api, "enabled": vod::is_enabled(&x.name),
                    "speed": rule::speed(&x.name).map(|v| v as i64).unwrap_or(-1) })
        })
        .collect();
    ret_json(&list)
}

#[no_mangle]
pub extern "C" fn kz_vod_subscription() -> *mut c_char {
    ret(vod::subscription())
}

/// Loads a subscription (empty `url` = the saved one). Returns the number of sites, or -1
/// with `err` set.
#[no_mangle]
pub unsafe extern "C" fn kz_vod_subscribe(url: *const c_char, err: *mut *mut c_char) -> c_int {
    match vod::subscribe(&arg(url)) {
        Ok(n) => n as c_int,
        Err(e) => {
            if !err.is_null() {
                *err = ret(e);
            }
            -1
        }
    }
}

#[no_mangle]
pub extern "C" fn kz_vod_reset() -> c_int {
    vod::clear() as c_int
}

/// Re-reads every .txt source file in the app's `rules` folder and merges them with the cached
/// subscription. Returns the site count.
#[no_mangle]
pub extern "C" fn kz_vod_reload_sources() -> c_int {
    vod::reload_file_sites() as c_int
}

// ---------- Bangumi -----------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn kz_bgm_subject(id: i64, name: *const c_char) -> *mut c_char {
    ret_json(&bangumi::subject(id, &arg(name)))
}

fn text_with_err((text, e): (String, String), err: *mut *mut c_char) -> *mut c_char {
    if !err.is_null() {
        unsafe { *err = ret(e) };
    }
    ret(text)
}

#[no_mangle]
pub extern "C" fn kz_bgm_trending(offset: i64, err: *mut *mut c_char) -> *mut c_char {
    text_with_err(bangumi::trending(offset), err)
}

#[no_mangle]
pub extern "C" fn kz_bgm_calendar(err: *mut *mut c_char) -> *mut c_char {
    text_with_err(bangumi::calendar(), err)
}

/// Cover image bytes (cached on disk), or NULL.
#[no_mangle]
pub unsafe extern "C" fn kz_bgm_image(url: *const c_char, len: *mut usize) -> *mut u8 {
    match bangumi::image(&arg(url)) {
        Some(b) => ret_bytes(b, len),
        None => core::ptr::null_mut(),
    }
}

// ---------- UI state: search sessions ------------------------------------------------------------

use crate::{page, player, pool, search};

fn ret_opt(v: Option<Value>) -> *mut c_char {
    match v {
        Some(v) => ret_json(&v),
        None => core::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn kz_set_low_resource(on: bool) {
    pool::set_low_resource(on);
}

/// Session handle; 1 is the Search tab's shared session.
#[no_mangle]
pub extern "C" fn kz_search_create() -> u64 {
    search::create()
}

#[no_mangle]
pub extern "C" fn kz_search_free(id: u64) {
    search::free(id)
}

#[no_mangle]
pub unsafe extern "C" fn kz_search_start(id: u64, keyword: *const c_char) {
    if let Some(s) = search::get(id) {
        s.start(&arg(keyword));
    }
}

#[no_mangle]
pub extern "C" fn kz_search_cancel(id: u64) {
    if let Some(s) = search::get(id) {
        s.cancel();
    }
}

#[no_mangle]
pub extern "C" fn kz_search_version(id: u64) -> u64 {
    search::get(id).map(|s| s.version()).unwrap_or(0)
}

/// {"keyword","finished","total","results":[results from index `from` on]}
#[no_mangle]
pub extern "C" fn kz_search_state(id: u64, from: usize) -> *mut c_char {
    let Some(s) = search::get(id) else { return ret_json(&json!({})) };
    let (finished, total) = s.progress();
    ret_json(&json!({ "keyword": s.keyword(), "finished": finished, "total": total, "results": s.results_since(from) }))
}

// ---------- UI state: anime page -----------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn kz_page_open(name: *const c_char, bgm: i64, cover: *const c_char, rule: *const c_char, url: *const c_char, title: *const c_char) -> u64 {
    let p = page::Page::open_in(stores::media(), &arg(name), bgm, &arg(cover), &arg(rule), &arg(url), &arg(title), page::Backend::real());
    page::register(p)
}

#[no_mangle]
pub extern "C" fn kz_page_free(id: u64) {
    page::free(id)
}

/// Snapshot of the page, or NULL when nothing changed.
#[no_mangle]
pub extern "C" fn kz_page_poll(id: u64, version: u64, roads_version: u64) -> *mut c_char {
    ret_opt(page::get(id).and_then(|p| p.poll(version, roads_version)))
}

#[no_mangle]
pub unsafe extern "C" fn kz_page_search(id: u64, keyword: *const c_char) {
    if let Some(p) = page::get(id) {
        p.search_keyword(&arg(keyword));
    }
}

#[no_mangle]
pub extern "C" fn kz_page_pick(id: u64, source: usize, item: i32) {
    if let Some(p) = page::get(id) {
        p.pick(source, item);
    }
}

#[no_mangle]
pub extern "C" fn kz_page_set_road(id: u64, road: usize) {
    if let Some(p) = page::get(id) {
        p.set_road(road);
    }
}

/// {"action":"play","request":{...}} | {"action":"notify","text"} | {"action":"wait"}
#[no_mangle]
pub extern "C" fn kz_page_play_continue(id: u64) -> *mut c_char {
    let a = page::get(id).map(|p| p.play_continue().to_json()).unwrap_or_else(|| json!({ "action": "wait" }));
    ret_json(&a)
}

/// Play request for an episode of a line, or NULL.
#[no_mangle]
pub extern "C" fn kz_page_playlist(id: u64, road: usize, index: usize) -> *mut c_char {
    ret_opt(page::get(id).and_then(|p| p.playlist(road, index)).and_then(|r| serde_json::to_value(r).ok()))
}

/// {"ok","added","name"}
#[no_mangle]
pub extern "C" fn kz_page_download(id: u64, index: usize) -> *mut c_char {
    let r = page::get(id).and_then(|p| p.download(index));
    ret_json(&match r {
        Some((added, name)) => json!({ "ok": true, "added": added, "name": name }),
        None => json!({ "ok": false }),
    })
}

#[no_mangle]
pub extern "C" fn kz_page_download_all(id: u64) -> c_int {
    page::get(id).map(|p| p.download_all() as c_int).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kz_page_download_from(id: u64, index: usize) -> c_int {
    page::get(id).map(|p| p.download_from(index) as c_int).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kz_page_toggle_favorite(id: u64) -> bool {
    page::get(id).map(|p| p.toggle_favorite()).unwrap_or(false)
}

#[no_mangle]
pub extern "C" fn kz_page_episode_status(id: u64) -> *mut c_char {
    ret_json(&page::get(id).map(|p| p.episode_status()).unwrap_or_default())
}

#[no_mangle]
pub extern "C" fn kz_page_downloads(id: u64) -> *mut c_char {
    ret_json(&page::get(id).map(|p| p.downloads()).unwrap_or(Value::Array(Vec::new())))
}

#[no_mangle]
pub unsafe extern "C" fn kz_page_downloads_batch(id: u64, op: *const c_char) -> c_int {
    page::get(id).map(|p| p.downloads_batch(&arg(op)) as c_int).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn kz_page_alt_sources(id: u64, task: *const c_char) -> *mut c_char {
    ret_json(&page::get(id).map(|p| p.alt_sources(&arg(task))).unwrap_or(Value::Array(Vec::new())))
}

#[no_mangle]
pub unsafe extern "C" fn kz_page_redownload(id: u64, task: *const c_char, source: usize) {
    if let Some(p) = page::get(id) {
        p.redownload(&arg(task), source);
    }
}

// ---------- UI state: player ---------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn kz_player_create(request: *const c_char) -> u64 {
    let req: player::PlayRequest = serde_json::from_value(parse(request)).unwrap_or_default();
    player::create(req)
}

#[no_mangle]
pub extern "C" fn kz_player_free(id: u64) {
    player::free(id)
}

#[no_mangle]
pub extern "C" fn kz_player_index(id: u64) -> c_int {
    player::get(id).map(|p| p.index() as c_int).unwrap_or(0)
}

/// {"title","status","load"?:{url,hls,referer,userAgent,start},"stop"?,"osd"?}
#[no_mangle]
pub extern "C" fn kz_player_play(id: u64, index: usize, pos: f64, dur: f64) -> *mut c_char {
    ret_opt(player::get(id).map(|p| p.play(index, pos, dur)))
}

#[no_mangle]
pub extern "C" fn kz_player_poll(id: u64) -> *mut c_char {
    ret_opt(player::get(id).and_then(|p| p.poll()))
}

#[no_mangle]
pub extern "C" fn kz_player_step(id: u64, dir: c_int, pos: f64, dur: f64) -> *mut c_char {
    ret_opt(player::get(id).map(|p| p.step(dir, pos, dur)))
}

#[no_mangle]
pub extern "C" fn kz_player_ended(id: u64, pos: f64, dur: f64) -> *mut c_char {
    ret_opt(player::get(id).map(|p| p.ended(pos, dur)))
}

#[no_mangle]
pub extern "C" fn kz_player_save(id: u64, pos: f64, dur: f64) {
    if let Some(p) = player::get(id) {
        p.save(pos, dur);
    }
}

/// {"ok":true,"request":{...}} or {"ok":false,"message"}
#[no_mangle]
pub unsafe extern "C" fn kz_offline_playlist(task_id: *const c_char, same_rule: bool) -> *mut c_char {
    ret_json(&match player::offline_playlist(&arg(task_id), same_rule) {
        Ok(r) => json!({ "ok": true, "request": r }),
        Err(m) => json!({ "ok": false, "message": m }),
    })
}

/// Pause a running/queued task, or resume a paused/failed one.
#[no_mangle]
pub unsafe extern "C" fn kz_dl_toggle(id: *const c_char) {
    download::toggle(&arg(id))
}
