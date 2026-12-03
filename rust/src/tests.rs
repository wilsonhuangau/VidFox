//! Unit and integration tests. Network tests talk to a tiny HTTP server on 127.0.0.1, so
//! everything runs offline. Run with `cargo test` in rust/.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::string::{String, ToString};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};
use std::vec::Vec;
use std::{format, vec};

use crate::engine::{self, Road, SearchItem, VideoSource};
use crate::rule::Rule;
use crate::*;

// ---------- fixtures ------------------------------------------------------------------------

extern "C" {
    fn xmlInitParser();
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("kazumi-core-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("VIDFOX_HOME", &dir);
        unsafe { xmlInitParser() };
        http::global_init();
    });
}

type Routes = Mutex<HashMap<String, (u16, Vec<u8>)>>;

struct Server {
    base: String,
    routes: &'static Routes,
    hits: &'static Mutex<Vec<String>>,
}

/// One HTTP/1.1 server for all tests; routes are added per test under unique paths.
fn server() -> &'static Server {
    static S: OnceLock<Server> = OnceLock::new();
    S.get_or_init(|| {
        let routes: &'static Routes = Box::leak(Box::new(Mutex::new(HashMap::new())));
        let hits: &'static Mutex<Vec<String>> = Box::leak(Box::new(Mutex::new(Vec::new())));
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = stream;
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut tmp) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).to_string();
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    hits.lock().unwrap().push(path.clone());
                    let key = path.split('?').next().unwrap().to_string();
                    let (code, body) = routes.lock().unwrap().get(&key).cloned().unwrap_or((404, b"not found".to_vec()));
                    let head = format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(&body);
                });
            }
        });
        Server { base, routes, hits }
    })
}

fn route(path: &str, body: impl Into<Vec<u8>>) -> String {
    let s = server();
    s.routes.lock().unwrap().insert(path.to_string(), (200, body.into()));
    format!("{}{}", s.base, path)
}

fn hits_for(prefix: &str) -> usize {
    server().hits.lock().unwrap().iter().filter(|p| p.starts_with(prefix)).count()
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// vod::STORE is process-global: the tests that change it must not run at the same time.
static VOD_TEST_LOCK: Mutex<()> = Mutex::new(());

fn base58_encode(bytes: &[u8]) -> String {
    const A: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut digits: Vec<u8> = vec![];
    for &byte in bytes {
        let mut carry = byte as u32;
        for d in digits.iter_mut() {
            carry += (*d as u32) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    digits.iter().rev().map(|&d| A[d as usize] as char).collect()
}

fn site_rule(name: &str, base: &str) -> Rule {
    Rule {
        name: name.into(),
        base_url: base.into(),
        search_url: format!("{base}/search?wd=@keyword"),
        search_list: "//ul[@class='list']/li".into(),
        search_name: "//h3".into(),
        search_result: "//a".into(),
        chapter_roads: "//div[@class='playlist']".into(),
        chapter_result: "//a".into(),
        search_mode: "xpath".into(),
        chapter_mode: "xpath".into(),
        ..Default::default()
    }
}

// ---------- util ------------------------------------------------------------------------------

#[test]
fn url_helpers() {
    init();
    assert_eq!(util::url_decode("a%20b%E4%BD%A0"), "a b你");
    assert_eq!(util::url_decode("%u4F60%u597D!"), "你好!");
    assert_eq!(util::url_decode("100%"), "100%");
    assert_eq!(util::url_encode_component("芙莉莲 a+b"), "%E8%8A%99%E8%8E%89%E8%8E%B2%20a%2Bb");
    assert_eq!(util::url_origin("https://a.com:8080/x/y?z"), "https://a.com:8080");
    assert_eq!(util::url_origin("nohost"), "");
    assert_eq!(util::url_query_param("http://x/p?a=1&url=http%3A%2F%2Fv&b=2#f", "url"), "http%3A%2F%2Fv");
    assert_eq!(util::url_query_param("http://x/p", "a"), "");
    assert_eq!(util::url_escape_unsafe("http://x/a b/视"), "http://x/a%20b/%E8%A7%86");
    init();
    assert_eq!(http::url_resolve("https://a.com/x/y.html", "../z.m3u8"), "https://a.com/z.m3u8");
    assert_eq!(http::url_resolve("https://a.com/x/", "//cdn.b.com/v"), "https://cdn.b.com/v");
    assert_eq!(http::url_resolve("https://a.com/x/", ""), "https://a.com/x/");
}

#[test]
fn string_helpers() {
    init();
    assert_eq!(util::ext_of("http://x/seg1.ts?t=1", ".ts"), ".ts");
    assert_eq!(util::ext_of("http://x/a.b/seg", ".ts"), ".ts");
    assert_eq!(util::ext_of("http://x/seg.视频", ".ts"), ".ts");
    assert_eq!(util::ext_of("http://x/seg.jpeg2000", ".ts"), ".ts");
    assert_eq!(util::split_lines("a\r\nb\n\nc\n"), vec!["a", "b", "", "c"]);
    assert!(util::split_lines("").is_empty());
    assert_eq!(util::trim(" \u{3000}\u{a0}名字 \n"), "名字");
    assert_eq!(util::strip_whitespace(" 第 1 集\n"), "第1集");
    assert_eq!(util::clip("一二三四", 7), "一二…");
    assert_eq!(util::clip("abc", 7), "abc");
    assert_eq!(util::base64_decode("aGVsbG8="), b"hello");
    // Same values as the C++ version (ids and download folders on existing SD cards).
    assert_eq!(util::fnv1a(""), "14650fb0739d0383");
    assert_eq!(download::make_id("Birch", "https://a/play/1"), util::fnv1a("Birch|https://a/play/1"));
    assert_eq!(storage::sanitize_file_name("a/b:c. "), "a_b_c");
    assert_eq!(storage::sanitize_file_name(""), "untitled");
}

// ---------- engine ------------------------------------------------------------------------------

#[test]
fn player_config_extraction() {
    init();
    let plain = r#"<script>var player_aaaa={"flag":"play","url":"https:\/\/v.com\/a.m3u8","encrypt":0}</script>"#;
    assert_eq!(engine::extract_player_url(plain), "https://v.com/a.m3u8");
    let esc = r#"var player_data = {"url":"https%3A%2F%2Fv.com%2Fb.mp4","encrypt":"1"};"#;
    assert_eq!(engine::extract_player_url(esc), "https://v.com/b.mp4");
    // encrypt 2: base64 of the escape()d URL
    let b64 = r#"var player_x={"url":"aHR0cHMlM0ElMkYlMkZ2LmNvbSUyRmMubTN1OA==","encrypt":2}"#;
    assert_eq!(engine::extract_player_url(b64), "https://v.com/c.m3u8");
    assert_eq!(engine::extract_player_url("player_ but no object"), "");
    assert_eq!(engine::balanced_object(r#"{"a":"}{","b":{"c":1}} tail"#, 0), Some(r#"{"a":"}{","b":{"c":1}}"#));
}

#[test]
fn media_url_search() {
    init();
    let page = r#"<a href="http://ads.x/ad/pre.mp4">x</a> src:"https:\/\/cdn.v\/ep1\/index.m3u8?sign=1" "#;
    assert_eq!(engine::find_media_url(page), "https://cdn.v/ep1/index.m3u8?sign=1");
    assert_eq!(engine::find_media_url("http://x/poster.mp4 only"), "");
    assert!(engine::looks_like_media("https://a/b/index.m3u8?x"));
    assert!(engine::looks_like_media("https://a/b/v.MP4"));
    assert!(!engine::looks_like_media("https://a/b/v.html"));
    assert!(!engine::looks_like_media("/rel.m3u8"));
    assert!(engine::is_ad_url("https://a/ads/x.m3u8"));
    assert!(!engine::is_ad_url("https://a/video/x.m3u8"));
    assert_eq!(engine::js_redirect_target("<script>window.location.replace('/real?x=1')</script>").as_deref(), Some("/real?x=1"));
    assert_eq!(engine::js_redirect_target("no redirect"), None);
}

#[test]
fn search_chapters_resolve_over_http() {
    init();
    let s = server();
    let rule = site_rule("SiteA", &format!("{}/a", s.base));
    route("/a/search", r#"<html><body><ul class="list">
        <li><h3> 葬送的芙莉莲 </h3><a href="/a/detail/1.html">go</a></li>
        <li><h3>葬送的芙莉莲 第二季</h3><a href="/a/detail/2.html">go</a></li>
        <li><h3></h3><a href="/a/detail/3.html">empty name skipped</a></li></ul></body></html>"#);
    route("/a/detail/1.html", r#"<html><body>
        <div class="playlist"><a href="/a/play/1-1.html">第01集</a><a href="/a/play/1-2.html"> 第 02 集 </a></div>
        <div class="playlist"><a href="/a/play/2-1.html"></a></div>
        <div class="playlist"></div></body></html>"#);
    route("/a/play/1-1.html", r#"<script>var player_aaaa={"url":"https://cdn.example/ep1/index.m3u8","encrypt":0}</script>"#);
    // An anti-bot stub that redirects with JavaScript, then an iframe player with ?url=.
    route("/a/play/1-2.html", "<script>window.location.href='/a/real/1-2.html'</script>");
    route("/a/real/1-2.html", r#"<iframe src="/a/jx/?url=https%3A%2F%2Fcdn.example%2Fep2.mp4"></iframe>"#);

    let items = engine::search(&rule, "葬送的芙莉莲").unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0], SearchItem { name: "葬送的芙莉莲".into(), src: format!("{}/a/detail/1.html", s.base) });

    let roads = engine::chapters(&rule, &items[0].src).unwrap();
    assert_eq!(roads.len(), 2, "empty playlists are skipped");
    assert_eq!(roads[0].names, vec!["第01集", "第02集"]);
    assert_eq!(roads[1].names, vec!["第1集"], "nameless episodes get a number");
    assert_eq!(roads[1].name, "播放列表2");

    let v = engine::resolve(&rule, &roads[0].urls[0]).unwrap();
    assert_eq!(v.url, "https://cdn.example/ep1/index.m3u8");
    assert!(v.hls);
    assert_eq!(v.referer, roads[0].urls[0]);
    let v2 = engine::resolve(&rule, &roads[0].urls[1]).unwrap();
    assert_eq!(v2.url, "https://cdn.example/ep2.mp4");
    assert!(!v2.hls);

    route("/a/play/js.html", r#"<script>var player_aaaa={"url":"abc123","encrypt":0}</script>"#);
    let err = engine::resolve(&rule, &format!("{}/a/play/js.html", s.base)).unwrap_err();
    assert!(err.contains("JS"), "{err}");
    route("/a/empty", r#"<html><head><title>搜索结果</title></head><body><nav>首页 番剧 排行</nav><ul class="list"></ul><p>没有找到相关内容</p></body></html>"#);
    let mut none = rule.clone();
    none.search_url = format!("{}/a/empty?q=@keyword", s.base);
    assert_eq!(engine::search(&none, "没有").unwrap_err(), "没有结果");
    route("/a/captcha", "<title>Just a moment...</title>");
    let mut cap = rule.clone();
    cap.search_url = format!("{}/a/captcha?q=@keyword", s.base);
    assert!(engine::search(&cap, "x").unwrap_err().contains("验证码"));
}

#[test]
fn http_errors_and_post() {
    init();
    let s = server();
    assert_eq!(engine::find_media_url("/jx/?url=https%3A%2F%2Fcdn.x%2Fa.mp4"), "", "encoded URLs are not media URLs");
    let res = http::fetch(&http::Request::get(&format!("{}/missing", s.base)));
    assert_eq!(res.status, 404);
    assert_eq!(res.error, "HTTP 404");
    assert!(!res.ok());
    let res = http::fetch(&http::Request::get("http://127.0.0.1:1/nothing"));
    assert!(!res.error.is_empty());
}

// ---------- rules -------------------------------------------------------------------------------

#[test]
fn rule_parsing_and_store() {
    init();
    let j: serde_json::Value = serde_json::from_str(r#"{"name":"X","baseURL":"https://x","searchURL":"https://x/s?k=@keyword","searchList":"//li","chapterRoads":"//div","usePost":true}"#).unwrap();
    let r = Rule::from_json(&j).unwrap();
    assert!(r.supported() && r.use_post);
    assert_eq!(r.effective_referer(), "https://x");
    let api: serde_json::Value = serde_json::from_str(r#"{"name":"Y","searchMode":"api","searchURL":"a","searchList":"b","chapterRoads":"c"}"#).unwrap();
    assert!(!Rule::from_json(&api).unwrap().supported());
    assert!(Rule::from_json(&serde_json::json!({"version": "1"})).is_none());
    assert_eq!(rule::playable_rank("Aster"), -1, "no rank before a rule check");

    // First run: every supported rule is enabled.
    let dir = storage::data_path("rules-fixture");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["Aster", "Cedar", "Birch", "zz"] {
        let body = format!(r#"{{"name":"{name}","version":"1","searchURL":"u","searchList":"l","chapterRoads":"r"}}"#);
        std::fs::write(format!("{dir}/{name}.json"), body).unwrap();
    }
    std::fs::write(format!("{dir}/index.json"), "[]").unwrap();
    std::fs::write(format!("{dir}/broken.json"), "{not json").unwrap();
    let _ = std::fs::remove_file(storage::data_path("disabled_rules.json"));
    rule::load(&dir, &storage::data_path("no-user-rules"));
    let names: Vec<String> = rule::all().iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, vec!["Aster", "Birch", "Cedar", "zz"]);
    let enabled: Vec<String> = rule::enabled().iter().map(|r| r.name.clone()).collect();
    assert_eq!(enabled, vec!["Aster", "Birch", "Cedar", "zz"]);
    rule::set_enabled("zz", false);
    rule::set_enabled("zz", true);
    assert_eq!(rule::enabled().last().unwrap().name, "zz");
    rule::load(&dir, &storage::data_path("no-user-rules"));
    assert!(rule::is_enabled("zz"), "the choice is saved");
    rule::set_enabled("Aster", false);
    rule::load(&dir, &storage::data_path("no-user-rules"));
    assert!(!rule::is_enabled("Aster"), "switching off is saved too");
}

// ---------- stores --------------------------------------------------------------------------------

#[test]
fn history_favorites_anime() {
    init();
    let e = |title: &str, ep: &str, pos: f64, dur: f64| stores::HistoryEntry {
        rule_name: "R".into(),
        title: title.into(),
        detail_url: format!("d-{title}"),
        episode_url: ep.into(),
        position: pos,
        duration: dur,
        ..Default::default()
    };
    stores::history_record(e("hist-A", "hist-A-1", 100.0, 1400.0));
    stores::history_record(e("hist-B", "hist-B-1", 50.0, 1400.0));
    stores::history_record(e("hist-A", "hist-A-2", 1395.0, 1400.0)); // same anime: replaces
    let all = stores::history_entries();
    assert_eq!(all.iter().filter(|x| x.title == "hist-A").count(), 1);
    assert_eq!(all[0].title, "hist-A", "newest first");
    assert_eq!(stores::history_position_for("hist-B-1"), 50.0);
    assert_eq!(stores::history_position_for("hist-A-2"), 0.0, "near the end starts over");
    assert_eq!(stores::history_find_title("hist-B").unwrap().episode_url, "hist-B-1");
    stores::history_load();
    assert_eq!(stores::history_position_for("hist-B-1"), 50.0, "survives a reload");
    stores::history_remove("R", "d-hist-B");
    assert!(stores::history_find_title("hist-B").is_none(), "single entry removed");
    assert!(stores::history_find_title("hist-A").is_some(), "others kept");
    stores::history_load();
    assert!(stores::history_find_title("hist-B").is_none(), "removal is saved");

    let f = stores::Favorite { bangumi_id: 7, name: "fav-A".into(), ..Default::default() };
    assert!(stores::favorites_toggle(f.clone()));
    assert!(stores::favorites_contains("bgm:7"));
    assert!(!stores::favorites_toggle(f));
    assert!(!stores::favorites_contains("bgm:7"));
    assert_eq!(stores::favorite_key(0, 0, "n", "R", "u"), "src:R|u");
    assert_eq!(stores::favorite_key(0, 0, "n", "", ""), "name:n");

    stores::anime_remember_source("anime-A", "R1", "u1", "t1");
    stores::anime_remember_road("anime-A", 2);
    assert_eq!(stores::anime_get("anime-A").road, 2);
    stores::anime_remember_source("anime-A", "R1", "u1", "t1");
    assert_eq!(stores::anime_get("anime-A").road, 2, "same source keeps the line");
    stores::anime_remember_source("anime-A", "R2", "u2", "t2");
    assert_eq!(stores::anime_get("anime-A").road, 0, "another source resets it");
    stores::anime_remember_info("anime-A", 0, "", 0);
    assert_eq!(stores::anime_get("anime-A").rule_name, "R2", "empty info keeps the record");
}

#[test]
fn new_episode_marks() {
    init();
    let name = "upd-A";
    let fav = stores::Favorite { name: name.into(), ..Default::default() };
    assert!(stores::favorites_toggle(fav));
    let marked = || offline::unwatched(0).into_iter().find(|(n, _)| n == name).map(|(_, c)| c);
    stores::episodes_observed(0, name, "R", "d-upd", 12);
    assert_eq!(marked(), None, "no history: no mark");
    let watch = |i: i32| stores::history_record(stores::HistoryEntry {
        rule_name: "R".into(), title: name.into(), detail_url: "d-upd".into(),
        episode_url: format!("ep{i}"), episode_index: i, position: 30.0, duration: 1400.0, ..Default::default()
    });
    watch(8); // watched ep 9 of 12
    assert_eq!(marked(), Some(3), "episodes after the watched one");
    stores::episodes_observed(0, name, "R", "d-upd", 12); // opening the page again
    assert_eq!(marked(), Some(3), "opening does not clear it");
    watch(11);
    assert_eq!(marked(), None, "newest watched: cleared");
    stores::episodes_observed(0, name, "R", "d-upd", 13);
    assert_eq!(marked(), Some(1), "a new episode brings it back");
    stores::episodes_observed(0, "not-fav", "R", "x", 9);
    assert!(offline::unwatched(0).iter().all(|(n, _)| n != "not-fav"));

    // Played from downloads: the history holds the playlist position (0), not the episode's.
    let name = "upd-B";
    assert!(stores::favorites_toggle(stores::Favorite { name: name.into(), ..Default::default() }));
    stores::episodes_observed(0, name, "R", "d-updB", 8);
    stores::history_record(stores::HistoryEntry {
        rule_name: "R".into(), title: name.into(), detail_url: "d-updB".into(), episode_name: "第08集".into(),
        episode_url: "u8".into(), episode_index: 0, position: 30.0, duration: 1400.0, ..Default::default()
    });
    let left = |n: &str| offline::unwatched(0).into_iter().find(|(x, _)| x == n).map(|(_, c)| c);
    assert_eq!(left(name), None, "episode number from the name: 8 of 8");
    // With a saved episode list the URL decides, whatever the name says.
    let road = Road { name: "L1".into(), urls: (1..=8).map(|i| format!("u{i}")).collect(), names: (1..=8).map(|i| format!("SP{i}")).collect() };
    let dir = storage::data_path("chapters");
    let _ = storage::make_dirs(&dir);
    storage::write_file(&format!("{dir}/{}.json", download::make_id("R", "d-updB")), serde_json::to_string(&vec![road]).unwrap().as_bytes());
    stores::history_record(stores::HistoryEntry {
        rule_name: "R".into(), title: name.into(), detail_url: "d-updB".into(), episode_name: "番外".into(),
        episode_url: "u5".into(), episode_index: 0, position: 30.0, duration: 1400.0, ..Default::default()
    });
    assert_eq!(left(name), Some(3), "u5 of 8 by URL");
}

// ---------- downloads -------------------------------------------------------------------------------

fn aes_cbc_encrypt(key: &[u8; 16], iv: [u8; 16], plain: &[u8]) -> Vec<u8> {
    use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
    let c = aes::Aes128::new(GenericArray::from_slice(key));
    let pad = 16 - plain.len() % 16;
    let mut data = plain.to_vec();
    data.extend(std::iter::repeat(pad as u8).take(pad));
    let mut prev = iv;
    for chunk in data.chunks_exact_mut(16) {
        for (b, p) in chunk.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        c.encrypt_block(GenericArray::from_mut_slice(chunk));
        prev.copy_from_slice(chunk);
    }
    data
}

fn put_ts(b: &mut [u8], prefix: u8, v: i64) {
    let v = v.rem_euclid(1 << 33);
    b[0] = (prefix << 4) | (((v >> 30) as u8 & 7) << 1) | 1;
    b[1] = (v >> 22) as u8;
    b[2] = ((((v >> 15) & 0x7F) as u8) << 1) | 1;
    b[3] = (v >> 7) as u8;
    b[4] = (((v & 0x7F) as u8) << 1) | 1;
}

/// One video PES packet (PID 0x100) carrying PTS and DTS = PTS - 3000.
fn pes_packet(pts: i64) -> Vec<u8> {
    let mut p = vec![0xFFu8; 188];
    p[..4].copy_from_slice(&[0x47, 0x41, 0x00, 0x10]);
    p[4..13].copy_from_slice(&[0, 0, 1, 0xE0, 0, 0, 0x80, 0xC0, 10]);
    put_ts(&mut p[13..18], 3, pts);
    put_ts(&mut p[18..23], 1, pts - 3000);
    p
}

/// A TS "segment": `n` packets 40 ms apart from `start` (90 kHz).
fn ts_segment(start: i64, n: usize) -> Vec<u8> {
    (0..n).flat_map(|i| pes_packet(start + i as i64 * 3600)).collect()
}

fn read_pts(b: &[u8]) -> i64 {
    (((b[0] as i64 >> 1) & 7) << 30) | ((b[1] as i64) << 22) | ((b[2] as i64 >> 1) << 15) | ((b[3] as i64) << 7) | (b[4] as i64 >> 1)
}

/// (PTS, DTS) of every PES packet in a file of `pes_packet`s.
fn timestamps(data: &[u8]) -> Vec<(i64, i64)> {
    data.chunks_exact(188).map(|p| (read_pts(&p[13..18]), read_pts(&p[18..23]))).collect()
}

fn assert_continuous(data: &[u8]) {
    let ts = timestamps(data);
    assert!(!ts.is_empty());
    for w in ts.windows(2) {
        assert!(w[1].0 > w[0].0 && w[1].0 - w[0].0 <= 3600, "PTS jumps: {:?} -> {:?}", w[0], w[1]);
        assert_eq!(w[1].0 - w[1].1, 3000, "DTS moves with PTS");
    }
}

fn files_in(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn ts_fixer_makes_resets_and_wraps_continuous() {
    init();
    // A reset (clock restarts at 0) and a 33-bit wrap: both come out counting forward.
    let mut data = ts_segment(900_000, 10);
    data.extend(ts_segment(0, 10));
    data.extend(ts_segment((1 << 33) - 3 * 3600, 6)); // jumps far ahead: a reset too
    let mut f = crate::ts::Fixer::default();
    f.fix(&mut data);
    assert_continuous(&data);
    assert_eq!(f.resets, 2);
    // Values crossing 2^33 inside one run are a wrap, not a reset.
    let mut wrap = ts_segment((1 << 33) - 5 * 3600, 10);
    let mut f = crate::ts::Fixer::default();
    f.fix(&mut wrap);
    assert_eq!(f.resets, 0);
    let ts = timestamps(&wrap);
    assert!(ts[9].0 < ts[0].0, "written values wrap like the input");
    assert_eq!(crate::ts::find_start(&[b"\x89PNG....".as_slice(), &pes_packet(0), &pes_packet(1), &pes_packet(2)].concat()), Some(8));
}

#[test]
fn hls_download_writes_one_file_decrypted_and_continuous() {
    init();
    let s = server();
    route("/hls1/master.m3u8", "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\nlow/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900\nhigh/index.m3u8\n");
    let key = [3u8; 16];
    let mut pl = String::from("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:5\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.key\"\n");
    for i in 0..30usize {
        // An ad break at 15: the clock restarts.
        let start = if i < 15 { 1_000_000 + i as i64 * 36_000 } else { (i as i64 - 15) * 36_000 };
        let mut disguised = b"\x89PNG\r\n\x1a\n".to_vec(); // fake image header some sites add
        disguised.extend(std::iter::repeat(0u8).take(100));
        disguised.extend(ts_segment(start, 10));
        route(&format!("/hls1/high/s{i}.png"), aes_cbc_encrypt(&key, (5 + i as u128).to_be_bytes(), &disguised));
        if i == 15 {
            pl += "#EXT-X-DISCONTINUITY\n";
        }
        pl += &format!("#EXTINF:4,\ns{i}.png\n");
    }
    route("/hls1/high/index.m3u8", pl + "#EXT-X-ENDLIST\n");
    route("/hls1/high/k.key", key.to_vec());

    let src = VideoSource { url: format!("{}/hls1/master.m3u8", s.base), hls: true, ..Default::default() };
    let mut t = download::Task { id: "hls1".into(), title: "一个文件".into(), ..Default::default() };
    download::download_source(&mut t, &src).unwrap();
    let dir = download::task_dir(&t);
    assert!(dir.is_ascii(), "folders stay ASCII: {dir}");
    assert_eq!(t.local_file, format!("{dir}/video.ts"));
    assert_eq!(files_in(&dir), vec!["video.ts"], "nothing else is left");
    let out = std::fs::read(&t.local_file).unwrap();
    assert_eq!(out.len(), 30 * 10 * 188, "decrypted, headers stripped");
    assert_continuous(&out);
    assert!(t.ts_fixed && t.written == 0 && t.part_ext.is_empty());
    assert_eq!(hits_for("/hls1/low/"), 0, "the higher-bandwidth variant was used");
}

#[test]
fn hls_download_resumes_after_a_failed_segment() {
    init();
    let s = server();
    let mut pl = String::from("#EXTM3U\n");
    for i in 0..20usize {
        if i != 12 {
            route(&format!("/hls2/s{i}.ts"), ts_segment(i as i64 * 36_000, 10));
        }
        pl += &format!("#EXTINF:4,\ns{i}.ts\n");
    }
    route("/hls2/index.m3u8", pl + "#EXT-X-ENDLIST\n");
    let src = VideoSource { url: format!("{}/hls2/index.m3u8", s.base), hls: true, ..Default::default() };
    let mut t = download::Task { id: "hls2".into(), title: "续传".into(), ..Default::default() };
    let err = download::download_source(&mut t, &src).unwrap_err();
    assert!(err.starts_with("分片 13/20"), "{err}");
    // Segments after the failed one are never written; ones before it still in flight when it
    // failed may not be either (depends on the worker count), so resume picks up from there.
    let done = t.segments_done;
    assert!(done >= 1 && done <= 12, "{done}");
    assert_eq!(t.written, done as u64 * 10 * 188);
    let dir = download::task_dir(&t);
    assert!(std::fs::metadata(format!("{dir}/video.ts.part")).unwrap().len() >= t.written);

    // Garbage after `written` (e.g. a write cut off by a crash) is dropped on resume.
    std::fs::OpenOptions::new().append(true).open(format!("{dir}/video.ts.part")).unwrap().write_all(&[1, 2, 3]).unwrap();
    route("/hls2/s12.ts", ts_segment(12 * 36_000, 10));
    let before = hits_for("/hls2/s");
    download::download_source(&mut t, &src).unwrap();
    assert_eq!(hits_for("/hls2/s") - before, 20 - done as usize, "only the missing segments are fetched");
    let out = std::fs::read(&t.local_file).unwrap();
    assert_eq!(out.len(), 20 * 10 * 188);
    assert_continuous(&out);

    // Errors: a playlist without segments.
    route("/hls2/empty.m3u8", "#EXTM3U\n#EXT-X-ENDLIST\n");
    let empty = VideoSource { url: format!("{}/hls2/empty.m3u8", s.base), hls: true, ..Default::default() };
    let mut t3 = download::Task { id: "hls2e".into(), title: "x".into(), ..Default::default() };
    assert_eq!(download::download_source(&mut t3, &empty).unwrap_err(), "m3u8 没有分片");
}

#[test]
fn hls_fmp4_and_tidying_old_downloads() {
    init();
    let s = server();
    let mut pl = String::from("#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n");
    let mut expect = vec![1u8; 300];
    for i in 0..5u8 {
        route(&format!("/hls3/m{i}.m4s"), vec![0x20 + i; 700]);
        expect.extend(std::iter::repeat(0x20 + i).take(700));
        pl += &format!("#EXTINF:4,\nm{i}.m4s\n");
    }
    route("/hls3/init.mp4", vec![1u8; 300]);
    route("/hls3/index.m3u8", pl + "#EXT-X-ENDLIST\n");
    let src = VideoSource { url: format!("{}/hls3/index.m3u8", s.base), hls: true, ..Default::default() };
    let mut t = download::Task { id: "hls3".into(), title: "fmp4".into(), ..Default::default() };
    download::download_source(&mut t, &src).unwrap();
    assert!(t.local_file.ends_with("/video.mp4"), "{}", t.local_file);
    assert_eq!(std::fs::read(&t.local_file).unwrap(), expect);

    // A playlist of segment files left by an older version becomes one file.
    let old = download::Task { id: "hls3old".into(), title: "旧".into(), state: download::DONE, ..Default::default() };
    let dir = download::task_dir(&old);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(format!("{dir}/seg_00000.ts"), ts_segment(500_000, 10)).unwrap();
    std::fs::write(format!("{dir}/seg_00001.ts"), ts_segment(0, 10)).unwrap();
    std::fs::write(format!("{dir}/index.m3u8"), "#EXTM3U\n#EXTINF:4,\nseg_00000.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4,\nseg_00001.ts\n#EXT-X-ENDLIST\n").unwrap();
    let mut old = download::Task { local_file: format!("{dir}/index.m3u8"), ..old };
    download::convert_playlist(&mut old).unwrap();
    assert_eq!(old.local_file, format!("{dir}/video.ts"));
    assert!(!old.merging && old.state == download::DONE);
    assert_eq!(files_in(&dir), vec!["video.ts"]);
    assert_continuous(&std::fs::read(&old.local_file).unwrap());

    // Non-TS segments without an init map: kept as they are, joined raw.
    std::fs::write(format!("{dir}/a.aac"), b"aac-data").unwrap();
    std::fs::write(format!("{dir}/index.m3u8"), "#EXTM3U\n#EXTINF:4,\na.aac\n").unwrap();
    let mut raw = download::Task { local_file: format!("{dir}/index.m3u8"), ..old.clone() };
    download::convert_playlist(&mut raw).unwrap();
    assert!(raw.local_file.ends_with("/video.aac"));

    // A missing segment: the playlist stays and nothing is deleted.
    std::fs::write(format!("{dir}/index.m3u8"), "#EXTM3U\n#EXTINF:4,\nnope.ts\n").unwrap();
    let mut bad = download::Task { local_file: format!("{dir}/index.m3u8"), ..old.clone() };
    assert!(download::convert_playlist(&mut bad).is_err());
    assert!(bad.local_file.ends_with("index.m3u8") && !bad.merging);
    assert!(std::path::Path::new(&format!("{dir}/video.aac")).exists());

    // A .ts joined by the previous build gets its timestamps fixed in place.
    let joined = format!("{dir}/video.ts");
    let mut data = ts_segment(2_000_000, 3000);
    data.extend(ts_segment(0, 3000));
    std::fs::write(&joined, &data).unwrap();
    let mut j = download::Task { local_file: joined.clone(), ..old.clone() };
    j.ts_fixed = false;
    download::fix_ts_file(&mut j).unwrap();
    assert!(j.ts_fixed);
    let fixed = std::fs::read(&joined).unwrap();
    assert_eq!(fixed.len(), data.len());
    assert_continuous(&fixed);
}

#[test]
fn episode_matching_and_batch_ops() {
    init();
    let names: Vec<String> = ["第01集", "第02集", "第03集 END"].iter().map(|s| s.to_string()).collect();
    assert_eq!(page::match_episode(&names, "第02集"), Some(1), "same name");
    assert_eq!(page::match_episode(&names, "EP3"), Some(2), "same number");
    assert_eq!(page::match_episode(&names, "第9集"), None);
    let dup: Vec<String> = ["1", "01v2"].iter().map(|s| s.to_string()).collect();
    assert_eq!(page::match_episode(&dup, "第1集"), None, "ambiguous number");

    // No worker runs in tests, so queued tasks stay queued.
    init();
    for (i, url) in ["https://b/1", "https://b/2", "https://b/3"].iter().enumerate() {
        download::enqueue("NoSuchRule", "批量番", &format!("第{i}集"), url);
    }
    download::enqueue("NoSuchRule", "别的番", "第1集", "https://b/x");
    assert_eq!(download::batch("批量番", "pause"), 3);
    assert_eq!(download::batch("批量番", "delete_done"), 0);
    assert_eq!(download::batch("批量番", "resume"), 3);
    assert!(download::tasks().iter().filter(|t| t.title == "批量番").all(|t| t.state == download::QUEUED));
    assert_eq!(download::batch("批量番", "delete_all"), 3);
    let left: Vec<_> = download::tasks().into_iter().filter(|t| t.rule_name == "NoSuchRule").map(|t| t.title).collect();
    assert_eq!(left, vec!["别的番".to_string()], "other anime untouched");
    assert_eq!(download::batch("别的番", "delete_all"), 1);
}

#[test]
fn mp4_download_and_task_text() {
    init();
    let s = server();
    let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    route("/mp4/v.mp4", body.clone());
    let src = VideoSource { url: format!("{}/mp4/v.mp4?sig=1", s.base), ..Default::default() };
    let mut t = download::Task { id: "mp4test".into(), title: "mp4".into(), ..Default::default() };
    download::download_source(&mut t, &src).unwrap();
    assert!(t.local_file.ends_with("/video.mp4"));
    assert_eq!(std::fs::read(&t.local_file).unwrap(), body);
    assert!(!std::path::Path::new(&format!("{}.part", t.local_file)).exists());

    let mut t = download::Task { state: download::RUNNING, segments_done: 5, segments_total: 10, bytes: 3 * 1048576, speed: 2048, ..Default::default() };
    assert_eq!(t.state_text(), "下载中 50% · 3.0 MB · 2 KB/s");
    t.state = download::FAILED;
    t.error = "HTTP 403".into();
    assert_eq!(t.state_text(), "失败：HTTP 403");
    t.state = download::DONE;
    assert_eq!(t.progress(), 1.0);
    assert_eq!(download::attr_value(r#"#EXT-X-KEY:METHOD=AES-128,URI="k.bin",IV=0x1"#, "URI"), "k.bin");
    assert_eq!(download::attr_value("#EXT-X-STREAM-INF:BANDWIDTH=900,RES=1", "BANDWIDTH"), "900");
}

// ---------- worker pools and search sessions ------------------------------------------------------

#[test]
fn pool_runs_every_job() {
    init();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for _ in 0..200 {
        let d = done.clone();
        pool::general(move || {
            std::thread::sleep(Duration::from_millis(1));
            d.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    }
    wait_until("200 jobs", || done.load(std::sync::atomic::Ordering::SeqCst) == 200);
}

fn fake_rules(names: &[&str]) -> Vec<Rule> {
    names.iter().map(|n| Rule { name: n.to_string(), ..Default::default() }).collect()
}

fn fake_search(r: &Rule, kw: &str) -> Result<Vec<SearchItem>, String> {
    // Birch answers first, so the page picks it before any other source exists.
    let delay = if matches!(r.name.as_str(), "Cedar" | "Aster") { 80 } else { 5 };
    std::thread::sleep(Duration::from_millis(delay));
    match r.name.as_str() {
        "Empty" => Err("没有结果".into()),
        "Slow" => {
            std::thread::sleep(Duration::from_millis(300));
            Ok(vec![SearchItem { name: kw.into(), src: "slow".into() }])
        }
        n => Ok(vec![
            SearchItem { name: format!("{kw} 剧场版"), src: format!("{n}/movie") },
            SearchItem { name: kw.into(), src: format!("{n}/tv") },
        ]),
    }
}

#[test]
fn search_session_collects_results_and_cancels() {
    init();
    let s = search::Session::new();
    s.start_with("kw", fake_rules(&["A", "Empty", "B"]), fake_search);
    wait_until("search", || s.finished());
    let all = s.results_since(0);
    assert_eq!(all.len(), 3);
    assert_eq!(all.iter().filter(|r| r.items.is_empty()).count(), 1);
    assert_eq!(s.results_since(2).len(), 1);
    assert!(s.results_since(9).is_empty());

    // A new search drops the old one's late results.
    s.start_with("old", fake_rules(&["Slow"]), fake_search);
    s.start_with("new", fake_rules(&["A"]), fake_search);
    wait_until("second search", || s.finished());
    std::thread::sleep(Duration::from_millis(400));
    let r = s.results_since(0);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].rule, "A");
    assert_eq!(s.keyword(), "new");
}

// ---------- anime page state ------------------------------------------------------------------------

fn fake_find(name: &str) -> Option<Rule> {
    (name != "Missing").then(|| Rule { name: name.into(), ..Default::default() })
}
fn fake_enabled() -> Vec<Rule> {
    fake_rules(&["Aster", "Cedar", "Birch", "Empty"])
}
fn fake_chapters(r: &Rule, url: &str) -> Result<Vec<Road>, String> {
    if r.name == "Aster" && url.ends_with("/tv") {
        return Err("超时".into());
    }
    let road = |n: &str| Road {
        name: n.into(),
        names: vec!["第1集".into(), "第2集".into(), "第3集".into()],
        urls: (1..=3).map(|i| format!("{url}/{n}/{i}")).collect(),
    };
    Ok(vec![road("线路1"), road("线路2")])
}
fn fake_resolve(r: &Rule, url: &str) -> Result<VideoSource, String> {
    if r.name == "Birch" {
        Err("需要 JS".into())
    } else {
        Ok(VideoSource { url: format!("{url}.m3u8"), hls: true, ..Default::default() })
    }
}
fn fake_subject(id: i64, name: &str) -> bangumi::Subject {
    bangumi::Subject { id: if id != 0 { id } else { 42 }, name: name.into(), cover: "http://c/1.jpg".into(), ..Default::default() }
}

/// Videos whose URL contains "dead" resolve but do not download.
fn fake_probe(src: &VideoSource) -> Result<(String, u64), String> {
    if src.url.contains("dead") { Err("分片：HTTP 404".into()) } else { Ok(("HLS TS".into(), 2 * 1024 * 1024)) }
}

fn backend() -> page::Backend {
    page::Backend { search: fake_search, chapters: fake_chapters, resolve: fake_resolve, probe: fake_probe, busy: || false, find_rule: fake_find, enabled: fake_enabled, subject: fake_subject, douban: fake_subject }
}

/// Polls like the UI timer until `f` holds; returns every event seen.
fn drive(p: &std::sync::Arc<page::Page>, what: &str, mut f: impl FnMut(&std::sync::Arc<page::Page>) -> bool) -> Vec<serde_json::Value> {
    let mut events = Vec::new();
    let t0 = Instant::now();
    loop {
        let snap = p.poll(0, 0);
        if let Some(v) = &snap {
            events.extend(v["events"].as_array().cloned().unwrap_or_default());
        }
        if f(p) {
            return events;
        }
        if t0.elapsed() > Duration::from_secs(10) {
            let (rule, roads, road, auto, bad) = p.debug();
            panic!("timed out waiting for {what}: sel={rule} roads={roads:?} road={road} auto={auto} bad={bad:?} events={events:?} snap={}", snap.map(|v| v.to_string()).unwrap_or_default());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn check_enabled() -> Vec<Rule> {
    fake_rules(&["Broken", "TwoLines"])
}
/// Broken: every line's video is gone. TwoLines: line 1 is gone, line 2 plays.
fn check_chapters(r: &Rule, url: &str) -> Result<Vec<Road>, String> {
    let road = |n: &str, dead: bool| Road {
        name: n.into(),
        names: vec!["第1集".into(), "第2集".into()],
        urls: (1..=2).map(|i| format!("{url}/{}{n}/{i}", if dead { "dead-" } else { "" })).collect(),
    };
    Ok(if r.name == "Broken" { vec![road("a", true), road("b", true)] } else { vec![road("a", true), road("b", false)] })
}
fn check_search(r: &Rule, kw: &str) -> Result<Vec<SearchItem>, String> {
    // Broken answers first and gets picked before anything is known about it.
    std::thread::sleep(Duration::from_millis(if r.name == "Broken" { 5 } else { 60 }));
    Ok(vec![SearchItem { name: kw.into(), src: format!("{}/tv", r.name) }])
}

#[test]
fn page_checks_every_source_and_skips_the_unplayable() {
    init();
    let b = page::Backend { search: check_search, chapters: check_chapters, enabled: check_enabled, ..backend() };
    let p = page::Page::open("page-check", 0, "", "", "", "", b);
    let events = drive(&p, "the playable source", |p| {
        let (rule, roads, road, _, bad) = p.debug();
        rule == "TwoLines" && roads == page::Roads::Ready && road == 1 && bad.contains(&"Broken".to_string())
    });
    // Broken answered first but was never chosen: nothing is picked before it is known to play.
    assert!(!events.iter().any(|e| e["text"].as_str().unwrap_or("").contains("Broken")), "{events:?}");
    let snap = p.poll(0, 0).unwrap();
    let rows = snap["sources"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "only the source that plays is listed: {rows:?}");
    let status = rows[0]["status"].as_str().unwrap();
    assert!(status.starts_with("✓ 正在使用 · 可播放 2.0 MB/s"), "{status}");
    assert!(snap["failNote"].as_str().unwrap().contains("Broken（分片：HTTP 404）"), "{}", snap["failNote"]);
    assert!(snap["sourcesSubtitle"].as_str().unwrap().contains("1 个确认可播放"), "{}", snap["sourcesSubtitle"]);
    // Row 0 is TwoLines (the listed rows map to the sources that passed).
    p.pick(0, -1);
    assert_eq!(p.debug().0, "TwoLines");
    p.close();
}

#[test]
fn page_choice_order() {
    init();
    let src = |rule: &str, name: &str| page::Source { rule: rule.into(), items: vec![SearchItem { name: name.into(), src: String::new() }], pick: 0 };
    let sources = vec![src("zz", "芙莉莲"), src("Cedar", "葬送的芙莉莲 第二季"), src("Birch", "别的番")];
    let mut bad = BTreeMap::new();
    // No rule check yet: the best title match wins; only matching results unless any_match.
    assert_eq!(page::choose(&sources, &bad, "", "葬送的芙莉莲", false), Some(1));
    assert_eq!(page::choose(&sources, &bad, "", "葬送的芙莉莲", true), Some(1));
    assert_eq!(page::choose(&sources[2..], &bad, "", "葬送的芙莉莲", false), None);
    assert_eq!(page::choose(&sources[2..], &bad, "", "葬送的芙莉莲", true), Some(0));
    bad.insert("Cedar".to_string(), String::new());
    assert_eq!(page::choose(&sources, &bad, "", "葬送的芙莉莲", false), Some(0));
    assert_eq!(page::choose(&sources, &bad, "zz", "葬送的芙莉莲", false), None);
    assert_eq!(page::match_score("葬送的芙莉莲", "葬送的芙莉莲"), 3);
    assert_eq!(page::match_score("葬送的芙莉莲 第二季", "葬送的芙莉莲"), 2);
    assert_eq!(page::match_score("芙莉莲", "葬送的芙莉莲"), 1);
}

#[test]
fn page_auto_picks_and_falls_back() {
    init();
    // Birch answers first but cannot play (resolve fails): it is never chosen or listed.
    // Aster's best result has no episode list, its other result plays, so Aster is listed with that one.
    let p = page::Page::open("page-auto", 0, "", "", "", "", backend());
    let events = drive(&p, "a verified source", |p| {
        let (rule, roads, _, _, bad) = p.debug();
        let snap = p.poll(0, 0);
        let rows = snap.as_ref().map_or(0, |v| v["sources"].as_array().map_or(0, |a| a.len()));
        (rule == "Cedar" || rule == "Aster") && roads == page::Roads::Ready && bad.contains(&"Birch".to_string()) && rows == 2
    });
    assert!(!events.iter().any(|e| e["text"].as_str().unwrap_or("").contains("Birch")), "{events:?}");
    let snap = p.poll(0, 0).unwrap();
    assert_eq!(snap["roads"].as_array().unwrap().len(), 2);
    let statuses: Vec<String> = snap["sources"].as_array().unwrap().iter().map(|s| s["status"].as_str().unwrap().to_string()).collect();
    assert!(statuses.iter().any(|s| s.starts_with("✓ 正在使用")), "{statuses:?}");
    assert!(statuses.iter().all(|s| s.starts_with("✓")), "every listed source plays: {statuses:?}");
    let age = snap["sources"].as_array().unwrap().iter().find(|s| s["rule"] == "Aster").unwrap();
    assert_eq!(age["pick"], 0, "Aster lists the result that played (the 剧场版)");
    let note = snap["failNote"].as_str().unwrap();
    assert!(note.contains("Empty（无结果）") && note.contains("Birch（需要 JS）"), "{note}");
    let sel_rule = p.debug().0;
    let v = snap["version"].as_u64().unwrap();
    let rv = snap["roadsVersion"].as_u64().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(p.poll(v, rv).is_none(), "no change, no snapshot");
    wait_until("verification saved", || stores::anime_get("page-auto").rule_name == sel_rule);
    assert_eq!(stores::anime_get("page-auto").bangumi_id, 42, "Bangumi id remembered");
    p.close();
}

#[test]
fn page_user_pick_and_lines() {
    init();
    let p = page::Page::open("page-user", 0, "", "", "", "", backend());
    let has_age = |p: &std::sync::Arc<page::Page>| p.poll(0, 0).map_or(false, |v| v["sources"].as_array().map_or(false, |a| a.iter().any(|s| s["rule"] == "Aster")));
    drive(&p, "sources", |p| p.debug().1 == page::Roads::Ready && has_age(p));
    let snap = p.poll(0, 0).unwrap();
    let first = snap["sources"].as_array().unwrap().iter().position(|s| s["rule"] == "Aster").unwrap();
    // Aster's "/tv" result fails to list episodes; its other result works.
    p.pick(first, 0);
    drive(&p, "Aster movie", |p| {
        let (rule, roads, _, auto, _) = p.debug();
        rule == "Aster" && roads == page::Roads::Ready && !auto
    });
    p.set_road(1);
    p.set_road(9);
    assert_eq!(p.debug().2, 1, "out-of-range lines are ignored");
    assert_eq!(stores::anime_get("page-user").road, 1);
    let req = p.playlist(1, 2).unwrap();
    assert_eq!((req.rule.as_str(), req.road, req.index, req.items.len()), ("Aster", 1, 2, 3));
    assert!(p.playlist(1, 3).is_none());
    p.close();
}

#[test]
fn page_continue_switches_source_and_keeps_line() {
    init();
    // Watched before on Cedar, line 2, episode 3.
    stores::history_record(stores::HistoryEntry {
        rule_name: "Cedar".into(),
        title: "page-cont".into(),
        detail_url: "Cedar/tv".into(),
        episode_name: "第3集".into(),
        episode_url: "Cedar/tv/线路2/3".into(),
        road_index: 1,
        episode_index: 2,
        position: 125.0,
        ..Default::default()
    });
    // The page opens on another source the user chose from search results.
    let p = page::Page::open("page-cont", 0, "", "Birch", "Birch/tv", "x", backend());
    let snap = p.poll(0, 0).unwrap();
    assert_eq!(snap["continueLabel"], "▶ 继续 第3集 02:05");
    match p.play_continue() {
        page::Action::Notify(t) => assert!(t.contains("Cedar"), "{t}"),
        _ => panic!("expected a source switch"),
    }
    let events = drive(&p, "play after the switch", |p| p.debug().1 == page::Roads::Ready);
    let play = events.iter().find(|e| e["type"] == "play").or_else(|| None);
    let play = match play {
        Some(e) => e.clone(),
        None => drive(&p, "play event", |_| true).into_iter().find(|e| e["type"] == "play").expect("play event"),
    };
    let req = &play["request"];
    assert_eq!(req["rule"], "Cedar");
    assert_eq!(req["road"], 1, "the line from history is kept");
    assert_eq!(req["index"], 2);
    p.close();
}

#[test]
fn page_unknown_rule_and_no_sources() {
    init();
    let p = page::Page::open("page-missing", 0, "", "Missing", "u", "t", backend());
    let snap = p.poll(0, 0).unwrap();
    assert!(snap["note"].as_str().unwrap().contains("规则不存在"));
    p.close();
}

// ---------- player state ---------------------------------------------------------------------------

fn player_req(title: &str, detail: &str) -> player::PlayRequest {
    player::PlayRequest {
        rule: "Cedar".into(),
        title: title.into(),
        detail_url: detail.into(),
        road: 0,
        items: (1..=3).map(|i| player::PlayItem { name: format!("第{i}集"), url: format!("{title}/ep{i}"), local: String::new() }).collect(),
        index: 0,
        offline: false,
    }
}

fn find_Cedar() {
    // player.rs resolves through the rule store; make sure Cedar exists there.
    if rule::find("Cedar").is_none() {
        let dir = storage::data_path("player-rules");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/Cedar.json"), r#"{"name":"Cedar","searchURL":"u","searchList":"l","chapterRoads":"r"}"#).unwrap();
        rule::load(&dir, &storage::data_path("none"));
    }
}

static RULE_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn player_resolves_steps_and_saves() {
    init();
    let _g = RULE_LOCK.lock().unwrap();
    find_Cedar();
    let p = player::Player::new(player_req("player-A", "player-A/detail"), fake_resolve);
    let first = p.play(0, 0.0, 0.0);
    assert_eq!(first["status"], "正在解析播放地址…");
    assert_eq!(first["stop"], true);
    let mut cmd = None;
    wait_until("resolve", || {
        cmd = p.poll();
        cmd.is_some()
    });
    let cmd = cmd.unwrap();
    assert_eq!(cmd["load"]["url"], "player-A/ep1.m3u8");
    assert_eq!(p.step(-1, 0.0, 0.0)["osd"], "已经是第一集");
    p.play(2, 300.0, 1400.0); // saves episode 1 at 5:00
    assert_eq!(stores::history_position_for("player-A/ep1"), 300.0);
    assert_eq!(p.step(1, 0.0, 0.0)["osd"], "已经是最后一集");
    assert_eq!(p.ended(1400.0, 1400.0)["status"], "全部播放完毕，按 B 返回");
    assert_eq!(stores::history_find_title("player-A").unwrap().episode_index, 2);

    // A stale resolve (user switched episode) is dropped.
    p.play(0, 0.0, 0.0);
    p.play(1, 0.0, 0.0);
    let mut last = None;
    wait_until("second resolve", || {
        if let Some(c) = p.poll() {
            last = Some(c);
        }
        last.is_some()
    });
    std::thread::sleep(Duration::from_millis(100));
    if let Some(c) = p.poll() {
        last = Some(c);
    }
    assert_eq!(last.unwrap()["load"]["url"], "player-A/ep2.m3u8");
}

#[test]
fn player_offline_items_need_no_network() {
    init();
    let mut req = player_req("player-B", "");
    req.items[1].local = "/sd/downloads/x/index.m3u8".into();
    let p = player::Player::new(req, fake_resolve);
    let v = p.play(1, 0.0, 0.0);
    assert_eq!(v["load"]["url"], "/sd/downloads/x/index.m3u8");
    assert_eq!(v["load"]["hls"], true);
    assert!(v["title"].as_str().unwrap().ends_with("（本地）"));
    p.save(500.0, 1000.0);
    assert!(stores::history_find_title("player-B").is_none(), "offline playlists keep no history");
    assert!(player::offline_playlist("no-such-task", true).is_err());
}

#[test]
fn offline_playback_records_history() {
    init();
    // New downloads remember the source's detail page.
    download::enqueue_from("OfflineTestRule", "https://src/detail-C", "offline-C", "第1集", "offline-C/ep1");
    download::enqueue_from("OfflineTestRule", "https://src/detail-C", "offline-C", "第2集", "offline-C/ep2");
    let ids: Vec<String> = download::tasks().into_iter().filter(|t| t.title == "offline-C").map(|t| t.id).collect();
    for id in &ids {
        let t = download::tasks().into_iter().find(|t| t.id == *id).unwrap();
        let dir = download::task_dir(&t);
        std::fs::create_dir_all(&dir).unwrap();
        let file = format!("{dir}/video.ts");
        storage::write_file(&file, b"video");
        download::test_finish(id, &file);
    }
    let req = player::offline_playlist(&ids[1], true).unwrap();
    assert_eq!(req.detail_url, "https://src/detail-C");
    let p = player::Player::new(req, fake_resolve);
    p.play(1, 0.0, 0.0);
    p.save(321.0, 1400.0);
    let h = stores::history_find_title("offline-C").expect("offline playback keeps history");
    assert_eq!(h.episode_url, "offline-C/ep2");
    assert_eq!(stores::history_position_for("offline-C/ep2"), 321.0);

    // Old downloads (no detail recorded) fall back to the remembered source.
    download::enqueue("OfflineTestRule", "offline-D", "第1集", "offline-D/ep1");
    let t = download::tasks().into_iter().find(|t| t.title == "offline-D").unwrap();
    let dir = download::task_dir(&t);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{dir}/video.ts");
    storage::write_file(&file, b"video");
    download::test_finish(&t.id, &file);
    let id = t.id;
    assert!(player::offline_playlist(&id, true).unwrap().detail_url.is_empty());
    stores::anime_remember_source("offline-D", "OfflineTestRule", "https://src/detail-D", "D");
    assert_eq!(player::offline_playlist(&id, true).unwrap().detail_url, "https://src/detail-D");

    // 继续观看 finds the episode by URL even though the offline index differs from the line's.
    let roads = vec![engine::Road { name: "A".into(), names: vec!["1".into(), "2".into(), "3".into()], urls: vec!["u0".into(), "offline-C/ep2".into(), "u2".into()] }];
    let mut h2 = h.clone();
    h2.episode_index = 0;
    assert_eq!(page::locate_episode(&roads, &h2), Some((0, 1)));
    for id in ids.iter().chain([&id]) {
        download::remove(id);
    }
}

#[test]
fn offline_playback_repairs_stale_path_and_never_resolves_online() {
    init();
    // The rule is gone (dead source / rule list updated), but the downloaded video is still here.
    download::enqueue_from("GoneRule", "https://gone.example/detail", "offline-stale", "第1集", "stale/ep1");
    let t = download::tasks().into_iter().find(|t| t.title == "offline-stale").unwrap();
    let dir = download::task_dir(&t);
    std::fs::create_dir_all(&dir).unwrap();
    let real = format!("{dir}/video.ts");
    storage::write_file(&real, b"video");
    // A saved path from before the KazumiNX -> VidFox data-folder rename.
    download::test_finish(&t.id, "/sdmc/old/KazumiNX/downloads/x/video.ts");

    let req = player::offline_playlist(&t.id, false).unwrap();
    assert!(req.offline, "offline playlist must be marked as such");
    assert_eq!(req.items[0].local, real, "the stale path must be repaired");
    let p = player::Player::new(req, fake_resolve);
    let v = p.play(0, 0.0, 0.0);
    assert_eq!(v["load"]["url"], real);
    assert!(v["status"].as_str().unwrap().is_empty(), "must not fall back to an online resolve");
    download::remove(&t.id);
}

#[test]
fn offline_playlist_reports_a_missing_file() {
    init();
    download::enqueue("GoneRule2", "offline-missing", "第1集", "missing/ep1");
    let t = download::tasks().into_iter().find(|t| t.title == "offline-missing").unwrap();
    download::test_finish(&t.id, "/no/such/video.ts");
    let err = player::offline_playlist(&t.id, false).unwrap_err();
    assert!(err.contains("下载文件不存在"), "{err}");
    download::remove(&t.id);
}

// ---------- rule check ------------------------------------------------------------------------

#[test]
fn probe_and_rule_check() {
    init();
    let s = server();
    // A working site: search -> detail -> player page -> HLS whose first segment is real TS.
    for (site, seg) in [("chk_ok", ts_segment(0, 10)), ("chk_bad", b"<html>blocked</html>".to_vec())] {
        route(&format!("/{site}/search"), format!(r#"<ul class="list"><li><h3>海贼王</h3><a href="/{site}/d.html">x</a></li></ul>"#));
        route(&format!("/{site}/d.html"), format!(r#"<div class="playlist"><a href="/{site}/p.html">第01集</a></div>"#));
        route(
            &format!("/{site}/p.html"),
            format!(r#"<script>var player_aaaa={{"url":"{}/{site}/v/index.m3u8","encrypt":0}}</script>"#, s.base),
        );
        route(&format!("/{site}/v/index.m3u8"), "#EXTM3U\n#EXTINF:4,\ns0.ts\n#EXTINF:4,\ns1.ts\n#EXT-X-ENDLIST\n");
        route(&format!("/{site}/v/s0.ts"), seg);
    }
    route("/chk_none/search", r#"<html><head><title>搜索</title></head><body><ul class="list"></ul><p>没有找到相关内容</p></body></html>"#);

    let ok = check::check_rule(&site_rule("OK", &format!("{}/chk_ok", s.base)));
    assert_eq!((ok.status.as_str(), ok.stage.as_str()), ("ok", "下载"), "{ok:?}");
    assert!(ok.detail.contains("HLS TS") && ok.detail.contains("2 个分片"), "{}", ok.detail);
    assert!(ok.speed > 0);

    let bad = check::check_rule(&site_rule("BAD", &format!("{}/chk_bad", s.base)));
    assert_eq!((bad.status.as_str(), bad.stage.as_str(), bad.detail.as_str()), ("fail", "下载", "分片不是视频数据"));

    let none = check::check_rule(&site_rule("NONE", &format!("{}/chk_none", s.base)));
    assert_eq!(none.status, "unknown", "{none:?}");

    // Direct files: the first 256 KB only, even when the server ignores Range.
    let mut big = b"\0\0\0\x20ftypisom".to_vec();
    big.resize(3 * 1024 * 1024, 7);
    route("/chk_mp4/v.mp4", big);
    route("/chk_mp4/page.mp4", "<!DOCTYPE html><html>login</html>");
    let mp4 = |p: &str| VideoSource { url: format!("{}/chk_mp4/{p}", s.base), ..Default::default() };
    let (d, bps) = download::probe_source(&mp4("v.mp4")).unwrap();
    assert_eq!(d, "直链 mp4");
    assert!(bps > 0);
    assert_eq!(download::probe_source(&mp4("page.mp4")).unwrap_err(), "返回的不是视频（网页或空内容）");
    let mut req = http::Request::get(&mp4("v.mp4").url);
    req.max_bytes = 1000;
    let r = http::fetch(&req);
    assert!(r.ok(), "{}", r.error);
    assert_eq!(r.body.len(), 1000);
}

#[test]
fn rule_check_keeps_the_fastest_ten() {
    init();
    let o = |name: &str, status: &str, speed: u64| check::Outcome {
        name: name.into(),
        status: status.into(),
        stage: String::new(),
        detail: String::new(),
        speed,
        ..Default::default()
    };
    let mut results: Vec<check::Outcome> = (0..12).map(|i| o(&format!("ok{i:02}"), "ok", 1000 + i * 100)).collect();
    results.push(o("bad", "fail", 0));
    results.push(o("unk", "unknown", 0));
    let plan = check::keep_plan(&results);
    assert_eq!(plan[0], ("ok11".to_string(), true), "fastest first");
    assert_eq!(plan.iter().filter(|(_, k)| *k).count(), 10);
    let off: Vec<&str> = plan.iter().filter(|(_, k)| !*k).map(|(n, _)| n.as_str()).collect();
    assert_eq!(off, vec!["ok01", "ok00", "bad"], "the two slowest and the broken ones go off");
    assert!(!plan.iter().any(|(n, _)| n == "unk"), "a source with nothing to test keeps its state");
}

#[test]
fn dead_search_pages() {
    init();
    let parked = r#"<html><head><title>Redirecting...</title></head><body><script>location.replace("https://router.parklogic.com/x")</script></body></html>"#;
    assert_eq!(engine::dead_page(parked), Some("域名已失效（停放或出售页）"));
    assert_eq!(engine::dead_page("<html><body>This domain is for sale. Contact the owner</body></html>"), Some("域名已失效（停放或出售页）"));
    assert_eq!(engine::dead_page("<html><body><p>网站维护中</p></body></html>"), Some("网站维护中"));
    assert_eq!(engine::dead_page("<html><title>请稍候</title><body>正在验证浏览器，请稍候……</body></html>"), Some("需要浏览器验证（本机版不支持）"));
    let loader = format!("<html><head><title>Loading...</title></head><body><div id=loading></div><script>{}</script></body></html>", "x".repeat(400));
    assert_eq!(engine::dead_page(&loader), Some("页面要靠 JS 跳转（域名可能已更换，或有浏览器验证）"));
    let normal = format!("<html><head><title>樱花动漫 - 搜索</title></head><body><div class=empty>没有找到相关内容</div>{}</body></html>", "<p>nav</p>".repeat(50));
    assert_eq!(engine::dead_page(&normal), None);
    // A parked domain answering the app with an obfuscated redirect script and nothing to read.
    let stub = r#"<!-- 15 --><!DOCTYPE html><html><head><meta name="robots" content="noindex"></head><body><div id="root"></div><script>(function(){var a='aHR0';location.replace(atob(a))})()</script></body></html>"#;
    assert_eq!(engine::dead_page(stub), Some("页面要靠 JS 跳转（域名可能已更换，或有浏览器验证）"));
}

#[test]
fn hot_titles_from_the_calendar() {
    init();
    let cal = r#"[{"weekday":{"id":1},"items":[{"name":"A jp","name_cn":"甲","collection":{"doing":50}},{"name":"B jp","name_cn":"","collection":{"doing":900}}]},
                 {"weekday":{"id":2},"items":[{"name":"C jp","name_cn":"丙","collection":{"doing":300}}]}]"#;
    assert_eq!(check::hot_titles(cal, 2), vec!["B jp".to_string(), "丙".to_string()]);
    assert!(check::hot_titles("not json", 3).is_empty());
}

#[test]
fn blocked_lines_are_left_out() {
    init();
    let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    // 采集站 number their m3u8 groups per title: the key drops the number; repeats get "#2".
    assert_eq!(rule::line_keys(&names(&["线路1 · lzm3u8", "线路2 · ffm3u8"])), names(&["lzm3u8", "ffm3u8"]));
    assert_eq!(rule::line_keys(&names(&["在线播放", "在线播放", "备用"])), names(&["在线播放", "在线播放#2", "备用"]));
    let road = |n: &str| engine::Road { name: n.into(), names: vec!["1".into()], urls: vec![format!("u/{n}")] };
    let roads = || vec![road("线路1 · lzm3u8"), road("线路2 · ffm3u8"), road("线路3 · bfm3u8")];
    let r = "test-lines-rule";
    rule::set_checked_lines(r, vec![
        rule::LineCheck { name: "lzm3u8".into(), ok: true, detail: String::new() },
        rule::LineCheck { name: "ffm3u8".into(), ok: false, detail: "下载：403".into() },
    ]);
    assert_eq!(rule::lines(r).blocked, vec!["ffm3u8".to_string()]);
    let kept: Vec<String> = rule::filter_roads(r, roads()).into_iter().map(|x| x.name).collect();
    assert_eq!(kept, names(&["线路1 · lzm3u8", "线路3 · bfm3u8"]), "unchecked lines stay");
    // Blocking every line hides none.
    rule::set_line_blocked(r, "lzm3u8", true);
    rule::set_line_blocked(r, "bfm3u8", true);
    assert_eq!(rule::filter_roads(r, roads()).len(), 3);
    rule::set_line_blocked(r, "ffm3u8", false);
    assert_eq!(rule::filter_roads(r, roads()).len(), 1);
}

// ---------- ads ---------------------------------------------------------------------------------

fn metas(v: &[(String, f64, bool)]) -> Vec<adskip::Meta<'_>> {
    v.iter().map(|(u, d, disc)| adskip::Meta { uri: u, dur: *d, disc: *disc }).collect()
}

/// 100 x 4 s episode segments with `ad` (uri, disc) inserted after segment 50.
fn episode_with(ad: &[(&str, bool)]) -> Vec<(String, f64, bool)> {
    let mut v: Vec<(String, f64, bool)> = (0..50).map(|i| (format!("https://v.cdn/20240101/abc/1000kb/hls/k{i:04}.ts"), 4.0, false)).collect();
    for (u, d) in ad {
        v.push((u.to_string(), 3.0, *d));
    }
    for i in 50..100 {
        v.push((format!("https://v.cdn/20240101/abc/1000kb/hls/k{i:04}.ts"), 4.0, i == 50));
    }
    v
}

#[test]
fn ads_found_by_url_pattern() {
    init();
    let no_probe = |_: &[usize]| -> Vec<Option<adskip::Probe>> { panic!("URLs alone decide") };
    // Another host and folder, between discontinuities.
    let v = episode_with(&[("https://x.ad/v/9/a1.ts", true), ("https://x.ad/v/9/a2.ts", false)]);
    let r = adskip::detect(&metas(&v), &no_probe);
    assert_eq!(r.ad.iter().filter(|&&a| a).count(), 2);
    assert!(r.ad[50] && r.ad[51] && !r.ad[52] && !r.ad[49]);
    assert_eq!((r.blocks, r.removed_secs), (1, 6.0));
    // Same folder, another file-name pattern.
    let v = episode_with(&[("https://v.cdn/20240101/abc/1000kb/hls/adjump_01.ts", true)]);
    assert!(adskip::detect(&metas(&v), &no_probe).ad[50]);
    // Hash-named episode segments of one length stay one pattern; a pre-roll ad at the start.
    let mut v: Vec<(String, f64, bool)> = vec![("https://p.cdn/ad/pre0.ts".into(), 5.0, false), ("https://p.cdn/ad/pre1.ts".into(), 5.0, false)];
    for i in 0..80 {
        v.push((format!("https://m.cdn/vod/{}{:08x}.ts", "a1b2c3d4e5f6", i * 2654435761u64 as usize % 0xffffffff), 4.0, i == 0));
    }
    let r = adskip::detect(&metas(&v), &no_probe);
    assert!(r.ad[0] && r.ad[1] && !r.ad[2..].iter().any(|&a| a), "{:?}", r.reasons);
    // The same ad file inserted twice.
    let mut v = episode_with(&[("https://v.cdn/20240101/abc/1000kb/hls/k9999.ts", true)]);
    v.push(("https://v.cdn/20240101/abc/1000kb/hls/k9999.ts?t=2".into(), 3.0, true));
    let r = adskip::detect(&metas(&v), &no_probe);
    assert!(r.ad[50] && r.ad[101] && !r.ad[7], "{:?}", r.reasons);
    // No discontinuity: a short run from another folder still goes.
    let mut v = episode_with(&[("https://v.cdn/ads/x/1.ts", false)]);
    v[51].2 = false;
    assert!(adskip::detect(&metas(&v), &no_probe).ad[50]);
    // Short episodes and long other-folder parts are left alone.
    let short: Vec<_> = (0..40).map(|i| (format!("https://a/b/{i}.ts"), 4.0, i == 20)).collect::<Vec<_>>();
    let mut short = short;
    short[20].0 = "https://zz/q/1.ts".into();
    assert!(!adskip::detect(&metas(&short), &no_probe).ad.iter().any(|&a| a));
    let mut half = episode_with(&[]);
    for e in half.iter_mut().skip(60) {
        e.0 = e.0.replace("/abc/", "/def/other/");
    }
    assert!(!adskip::detect(&metas(&half), &no_probe).ad.iter().any(|&a| a));
}

#[test]
fn ads_found_by_probing_the_video() {
    init();
    // Same URL pattern: the block's first segment is compared with two episode segments.
    let v = episode_with(&[("https://v.cdn/20240101/abc/1000kb/hls/k9000.ts", true), ("https://v.cdn/20240101/abc/1000kb/hls/k9001.ts", false)]);
    let main = adskip::Probe { ts: Some(adskip::TsInfo { streams: vec![(0x0F, 0x101), (0x1B, 0x100)], width: 1920, height: 1080, frame_ticks: 3754, profile_level: (100, 40), audio_rate: 48000 }), bitrate: 2e6 };
    let run = |ad: adskip::Probe| {
        let asked = std::cell::RefCell::new(Vec::new());
        let r = adskip::detect(&metas(&v), &|idx: &[usize]| {
            asked.borrow_mut().extend_from_slice(idx);
            idx.iter().map(|&i| Some(if i == 50 { ad.clone() } else { main.clone() })).collect()
        });
        assert!(asked.borrow().contains(&50) && asked.borrow().len() == 4, "{:?}", asked.borrow());
        r.ad[50] && r.ad[51] && r.ad.iter().filter(|&&a| a).count() == 2
    };
    let mut p = main.clone();
    p.ts.as_mut().unwrap().width = 1280;
    p.ts.as_mut().unwrap().height = 720;
    assert!(run(p), "resolution");
    let mut p = main.clone();
    p.ts.as_mut().unwrap().streams = vec![(0x0F, 0x1E1), (0x1B, 0x1E0)];
    assert!(run(p), "PID layout");
    let mut p = main.clone();
    p.ts.as_mut().unwrap().frame_ticks = 3000; // 30 fps ad in a 23.976 fps episode
    assert!(run(p), "frame rate");
    let mut p = main.clone();
    p.ts.as_mut().unwrap().audio_rate = 44100;
    assert!(run(p), "audio sample rate");
    let mut p = main.clone();
    p.ts.as_mut().unwrap().profile_level = (100, 50);
    assert!(run(p), "H.264 level");
    let mut p = main.clone();
    p.bitrate = 8e6; // a busy OP: bitrate alone decides nothing
    p.ts.as_mut().unwrap().frame_ticks = 3753;
    assert!(!run(p), "looks like the episode: kept");
    // Dense discontinuities (every 5 segments): an ad made of two blocks is found whole even
    // when only one of them is in the first round of probes.
    let mut dense: Vec<(String, f64, bool)> = Vec::new();
    for i in 0..300usize {
        let d = if (150..156).contains(&i) { 3.0 } else if (156..160).contains(&i) { 4.0 } else { 4.0 };
        dense.push((format!("https://d.cdn/v/1/hls/{i:08x}aa.ts"), d, i % 5 == 0 || i == 156));
    }
    let ad = |i: usize| (150..160).contains(&i);
    let r = adskip::detect(&metas(&dense), &|idx: &[usize]| {
        idx.iter().map(|&i| Some(if ad(i) { adskip::Probe { ts: Some(adskip::TsInfo { frame_ticks: 3000, ..main.ts.clone().unwrap() }), bitrate: 0.0 } } else { main.clone() })).collect()
    });
    assert!((0..300).all(|i| r.ad[i] == ad(i)), "{:?}", r.reasons);
    // Failed probes keep everything.
    let r = adskip::detect(&metas(&v), &|idx: &[usize]| vec![None; idx.len()]);
    assert_eq!(r.blocks, 0);
}

#[test]
fn ts_probe_reads_streams_and_size() {
    init();
    let h = adskip::probe_ts(include_bytes!("testdata/h264_320x240.ts")).unwrap();
    assert_eq!((h.width, h.height), (320, 240));
    assert_eq!((h.audio_rate, h.profile_level, h.frame_ticks), (44100, (100, 30), 3600));
    assert!(h.streams.iter().any(|s| s.0 == 0x1B), "{:?}", h.streams);
    let h = adskip::probe_ts(include_bytes!("testdata/h264_1920x1080.ts")).unwrap();
    assert_eq!((h.width, h.height), (1920, 1080), "cropped from 1088");
    let h = adskip::probe_ts(include_bytes!("testdata/hevc_854x480.ts")).unwrap();
    assert_eq!((h.width, h.height), (854, 480));
    assert!(h.streams.iter().any(|s| s.0 == 0x24));
    assert!(adskip::probe_ts(b"not a ts").is_none());
}

#[test]
fn hls_ads_left_out_of_downloads_and_playback() {
    init();
    let s = server();
    let key = [7u8; 16];
    let mut pl = String::from("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:3\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.key\"\n");
    for i in 0..70usize {
        let mut seg = ts_segment(i as i64 * 360_000, 10);
        if i == 30 || i == 31 {
            // The ad: same naming, own clock, 30 fps (3000 ticks) instead of 25.
            // Large enough that the probe only reads its start (cut-off AES-CBC).
            seg = (0..2500).flat_map(|k| pes_packet(k as i64 * 3000)).collect();
            pl += if i == 30 { "#EXT-X-DISCONTINUITY\n" } else { "" };
        }
        if i == 32 {
            pl += "#EXT-X-DISCONTINUITY\n";
        }
        route(&format!("/hlsad/s{i}.ts"), aes_cbc_encrypt(&key, (3 + i as u128).to_be_bytes(), &seg));
        pl += &format!("#EXTINF:4,\ns{i}.ts\n");
    }
    route("/hlsad/index.m3u8", pl + "#EXT-X-ENDLIST\n");
    route("/hlsad/k.key", key.to_vec());
    let src = VideoSource { url: format!("{}/hlsad/index.m3u8", s.base), hls: true, ..Default::default() };

    let mut t = download::Task { id: "hlsad".into(), title: "广告".into(), ..Default::default() };
    download::download_source(&mut t, &src).unwrap();
    assert_eq!(t.ads, vec![30, 31]);
    assert_eq!(std::fs::read(&t.local_file).unwrap().len(), 68 * 10 * 188, "ad segments left out");
    assert!(hits_for("/hlsad/s30.ts") >= 1);

    let (clean, note) = download::ad_free_source(&src).unwrap();
    assert_eq!(note, "已跳过 1 段广告（8 秒）");
    let text = std::fs::read_to_string(&clean.url).unwrap();
    assert!(!text.contains("/s30.ts") && !text.contains("/s31.ts"), "{text}");
    assert!(text.contains(&format!("{}/hlsad/s29.ts", s.base)) && text.contains("/s32.ts"));
    // IVs are written out: implicit ones would shift once segments are gone.
    assert!(text.contains(&format!("IV=0x{:032x}", 3 + 32)), "{text}");
    assert_eq!(text.matches("#EXT-X-DISCONTINUITY").count(), 1);
    assert_eq!(text.matches("#EXTINF").count(), 68);

    stores::set_skip_ads(false);
    assert!(download::ad_free_source(&src).is_none());
    stores::set_skip_ads(true);
}

#[test]
fn vod_subscription_formats() {
    init();
    let _g = VOD_TEST_LOCK.lock().unwrap();
    // LibreTV / MoonTV config.json
    let a = vod::parse_config(r#"{"cache_time":7200,"api_site":{"lz":{"api":"https://a.example/api.php/provide/vod","name":"量子"},
        "js":{"api":"https://b.example/x.js","name":"脚本源"}}}"#.as_bytes()).unwrap();
    assert_eq!(a, vec![vod::Site { key: "lz".into(), name: "量子".into(), api: "https://a.example/api.php/provide/vod".into() }]);
    // TVBox: only type 1 (MacCMS JSON) sites
    let t = vod::parse_config(r#"{"sites":[{"key":"x","name":"XML","type":0,"api":"https://x.example/xml"},
        {"key":"j","name":"JSON","type":1,"api":"https://j.example/api.php/provide/vod/"},
        {"key":"s","name":"spider","type":3,"api":"csp_Foo"}]}"#.as_bytes()).unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].name, "JSON");
    // plain array, and a Base58 / Base64 encoded config (MoonTV hands those out)
    let json = r#"[{"name":"N","api":"https://n.example/api.php/provide/vod"}]"#;
    assert_eq!(vod::parse_config(json.as_bytes()).unwrap()[0].name, "N");
    let b58 = base58_encode(json.as_bytes());
    assert_eq!(vod::parse_config(b58.as_bytes()).unwrap()[0].api, "https://n.example/api.php/provide/vod");
    assert!(vod::parse_config(b"<html>nope</html>").is_err());
    assert!(vod::parse_config(r#"{"api_site":{}}"#.as_bytes()).unwrap_err().contains("没有可用"));
    // nothing is built in
    let _ = vod::clear();
    assert!(vod::sites().is_empty());
}

#[test]
fn vod_local_txt_sources_merge_with_subscription() {
    init();
    let _g = VOD_TEST_LOCK.lock().unwrap();
    let dir = storage::data_path("rules");
    std::fs::create_dir_all(&dir).unwrap();
    let a = format!("{dir}/a-sources.txt");
    let b = format!("{dir}/我的订阅.txt");  // any file name works
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
    let _ = vod::clear();

    // A Base58 config dropped into the rules folder as a .txt file is read on its own.
    let local = r#"[{"name":"Local","api":"https://local.example/api.php/provide/vod"}]"#;
    std::fs::write(&a, format!("{}\n", base58_encode(local.as_bytes()))).unwrap();
    assert_eq!(vod::reload_file_sites(), 1);
    assert_eq!(vod::sites()[0].name, "Local");

    // Several files are all merged, and a file may hold one config per line.
    let idx = route("/vod-merge/index.json", r#"[{"name":"Net","api":"https://net.example/api.php/provide/vod"}]"#);
    let second = r#"[{"name":"Second","api":"https://second.example/api.php/provide/vod"}]"#;
    std::fs::write(&b, base58_encode(second.as_bytes())).unwrap();
    assert_eq!(vod::subscribe(&idx).unwrap(), 3);
    let names: Vec<String> = vod::sites().iter().map(|x| x.name.clone()).collect();
    assert!(names.contains(&String::from("Net")) && names.contains(&String::from("Local")) && names.contains(&String::from("Second")));

    // Same API in the file as in the subscription: no duplicate.
    let _ = std::fs::remove_file(&b);
    let dup = r#"[{"name":"Alias","api":"https://net.example/api.php/provide/vod"}]"#;
    std::fs::write(&a, base58_encode(dup.as_bytes())).unwrap();
    assert_eq!(vod::reload_file_sites(), 1);

    // Clearing the subscription keeps the file sources; deleting the file removes them.
    let _ = std::fs::remove_file(&a);
    assert_eq!(vod::clear(), 0);
}

#[test]
fn vod_categories() {
    init();
    use vod::{ANIME, MOVIE, TV};
    for (t, m) in [("动作片", MOVIE), ("剧情片", MOVIE), ("电影片", MOVIE), ("国产剧", TV), ("连续剧", TV), ("香港剧", TV),
        ("大陆综艺", TV), ("纪录片", TV), ("短剧", ANIME), ("电影解说", ANIME), ("日韩动漫", ANIME), ("伦理片", ANIME), ("AI漫剧", ANIME), ("", ANIME)] {
        assert_eq!(vod::classify(t, "x"), m, "{t}");
    }
    assert_eq!(vod::classify("剧情片", "繁花[电影解说]"), ANIME);
    // subcategories of 短剧 only tell with their parent; 短剧 filed under a TV parent by name
    assert_eq!(vod::classify_with("现代都市", "短剧大全", "繁花错"), ANIME);
    assert_eq!(vod::classify_with("国产剧", "连续剧", "繁花"), TV);
    assert_eq!(vod::classify_with("内地剧", "电视剧", "她说繁花已落幕（AI短剧）"), ANIME);
    assert_eq!(vod::classify_with("伦理片", "电影片", "x"), ANIME);
    assert_eq!(vod::classify_with("悬疑片", "电影", "x"), MOVIE);
    assert_eq!(vod::classify_with("记录片", "电影", "x"), MOVIE);
}

#[test]
fn vod_lines_keep_direct_video_only() {
    init();
    let roads = vod::roads_of("lzyun$$$lzm3u8", "第01集$https://a.example/share/abc#第02集$https://a.example/share/def$$$第01集$https://v.example/1/index.m3u8#第02集$https://v.example/2/index.m3u8#$https://v.example/3.mp4");
    assert_eq!(roads.len(), 1, "web-player lines are dropped");
    assert_eq!(roads[0].name, "线路1 · lzm3u8");
    assert_eq!(roads[0].names, vec!["第01集", "第02集", "第3集"]);
    assert_eq!(roads[0].urls[2], "https://v.example/3.mp4");
    assert!(vod::roads_of("x", "正片$https://a.example/share/1").is_empty());
}

#[test]
fn vod_search_detail_resolve_over_http() {
    init();
    let s = server();
    let api = format!("{}/vod/api.php/provide/vod", s.base);
    route("/vod/api.php/provide/vod", r#"{"code":1,"list":[
        {"vod_id":79425,"vod_name":"繁花","type_name":"国产剧","vod_play_from":"lzyun$$$lzm3u8","vod_play_url":"第01集$https://a.example/share/1$$$第01集$https://v.example/1/index.m3u8#第02集$https://v.example/2/index.m3u8"},
        {"vod_id":"7","vod_name":"繁花盛开","type_name":"剧情片","vod_play_url":"HD$https://v.example/m.m3u8"},
        {"vod_id":8,"vod_name":"繁花错","type_name":"短剧"},
        {"vod_id":9,"vod_name":"笑探太平镇","type_name":"国产剧"}]}"#);
    let site = vod::Site { key: "t".into(), name: "测试采集".into(), api: api.clone() };
    let tv = vod::to_rule(&site, vod::TV);
    assert!(tv.supported() && tv.is_vod());
    let items = engine::search(&tv, "繁花").unwrap();
    assert_eq!(items, vec![SearchItem { name: "繁花".into(), src: format!("{api}?ac=videolist&ids=79425") }]);
    let movie = vod::to_rule(&site, vod::MOVIE);
    assert_eq!(engine::search(&movie, "繁花").unwrap()[0].name, "繁花盛开");
    assert!(server().hits.lock().unwrap().iter().any(|h| h.contains("ac=videolist&wd=%E7%B9%81%E8%8A%B1")));

    let roads = engine::chapters(&tv, &items[0].src).unwrap();
    assert_eq!(roads.len(), 1);
    assert_eq!(roads[0].urls, vec!["https://v.example/1/index.m3u8", "https://v.example/2/index.m3u8"]);
    let v = engine::resolve(&tv, &roads[0].urls[1]).unwrap();
    assert_eq!(v.url, "https://v.example/2/index.m3u8");
    assert!(v.hls && v.referer.is_empty());

    // Lookups by name find 采集站 as well as Kazumi rules; the enable switch is per site.
    vod::reset_for_tests(vec![site.clone()]);
    assert!(rule::find("测试采集").unwrap().is_vod());
    assert_eq!(rule::all_for(vod::TV).len(), 1);
    rule::set_enabled("测试采集", false);
    assert!(rule::enabled_for(vod::MOVIE).is_empty());
    rule::set_enabled("测试采集", true);
    assert_eq!(rule::enabled_for(vod::MOVIE)[0].media, vod::MOVIE);

    route("/vod2/api.php", "<html>not json</html>");
    let bad = vod::to_rule(&vod::Site { key: "b".into(), name: "坏".into(), api: format!("{}/vod2/api.php", s.base) }, vod::TV);
    assert_eq!(engine::search(&bad, "x").unwrap_err(), "不是 JSON 接口");
}

#[test]
fn favorites_and_records_per_mode() {
    init();
    assert_eq!(stores::favorite_key(1, 1292052, "肖申克的救赎", "", ""), "m1:db:1292052");
    assert_eq!(stores::favorite_key(0, 1292052, "x", "", ""), "bgm:1292052");
    assert_eq!(stores::favorite_key(2, 0, "繁花", "", ""), "m2:name:繁花");
    stores::anime_remember_info("同名-X", 5, "c", 0);
    stores::anime_remember_source("同名-X", "R", "u", "t");
    stores::anime_remember_info("同名-X", 99, "", 1);
    let r = stores::anime_get("同名-X");
    assert_eq!((r.media, r.bangumi_id, r.rule_name.as_str()), (1, 99, ""), "a film of the same name starts a fresh record");
}

#[test]
fn dead_sites_are_blacklisted_until_cleared_or_updated() {
    init();
    let o = |stage: &str, detail: &str| check::Outcome { name: "x".into(), status: "fail".into(), stage: stage.into(), detail: detail.into(), ..Default::default() };
    assert!(check::site_gone(&o("搜索", "Could not resolve hostname（Could not resolve host: a.b）")));
    assert!(check::site_gone(&o("搜索", "域名已失效（停放或出售页）")));
    assert!(check::site_gone(&o("搜索", "HTTP 404")));
    // Could be one country blocked, rate limiting or a bad moment: checked again next time.
    for d in ["Could not connect to server", "HTTP 403", "HTTP 429", "Timeout was reached", "SSL connect error", "需要浏览器验证（本机版不支持）"] {
        assert!(!check::site_gone(&o("搜索", d)), "{d}");
    }
    assert!(!check::site_gone(&o("下载", "m3u8: HTTP 404")), "a dead video is not a dead site");

    let mut r = Rule { name: "bl-test".into(), version: "1".into(), search_url: "https://a/s?k=@keyword".into(), ..Default::default() };
    rule::blacklist_add(&r, "HTTP 404");
    assert!(rule::is_blacklisted(&r));
    r.version = "2".into();
    assert!(!rule::is_blacklisted(&r), "an updated rule is checked again");
    r.version = "1".into();
    assert_eq!(rule::blacklist_remove(Some("bl-test")), 1);
    assert!(!rule::is_blacklisted(&r));
    rule::blacklist_add(&r, "HTTP 404");
    assert!(rule::blacklist_remove(None) >= 1);
    assert!(!rule::is_blacklisted(&r));
}

#[test]
fn rule_repo_base() {
    assert_eq!(rule::repo_base("https://github.com/o/r"), "https://raw.githubusercontent.com/o/r/main/");
    assert_eq!(rule::repo_base("https://github.com/o/r.git/"), "https://raw.githubusercontent.com/o/r/main/");
    assert_eq!(rule::repo_base("https://github.com/o/r/tree/dev/rules"), "https://raw.githubusercontent.com/o/r/dev/rules/");
    assert_eq!(rule::repo_base("https://x.example/rules/index.json"), "https://x.example/rules/");
    assert_eq!(rule::repo_base("https://x.example/rules/"), "https://x.example/rules/");
}

#[test]
fn rule_repo_defaults_to_kazumi() {
    init();
    let _ = std::fs::remove_file(storage::data_path("rules_repo.txt"));
    assert_eq!(rule::repo(), rule::DEFAULT_REPO);
    assert_eq!(rule::repo_base(&rule::repo()), "https://raw.githubusercontent.com/Predidit/KazumiRules/main/");
}

#[test]
fn rule_repo_address_normalization() {
    assert_eq!(rule::normalize_repo_url("github.com/Predidit/KazumiRules"), rule::DEFAULT_REPO);
    assert_eq!(rule::normalize_repo_url("  https://github.com/o/r/  "), "https://github.com/o/r");
    assert_eq!(rule::normalize_repo_url("http://x.example/rules/"), "http://x.example/rules");
}

#[test]
fn rule_repo_update_saves_address_and_blank_uses_it() {
    init();
    rule::load("", &storage::data_path("rules-settings-test"));  // the app loads the user dir at startup
    let index = route("/repo-settings/index.json", r#"[{"name":"RepoSettings"}]"#);
    let base = index.trim_end_matches("/index.json").to_string();
    route("/repo-settings/RepoSettings.json",
          r#"{"name":"RepoSettings","version":"1","searchURL":"u","searchList":"l","chapterRoads":"r"}"#);

    // Typing an address downloads the rules and remembers the address.
    assert_eq!(rule::update_from_repo(&base).unwrap(), 1);
    assert_eq!(rule::repo(), base);
    assert!(rule::find("RepoSettings").is_some());

    // Reopening with a blank answer uses the saved address, not the built-in default.
    let before = hits_for("/repo-settings/");
    assert_eq!(rule::update_from_repo("   ").unwrap(), 1);
    assert!(hits_for("/repo-settings/") > before, "blank must re-fetch the saved repository");

    // With nothing saved, the official KazumiRules repository is the default.
    let _ = std::fs::remove_file(storage::data_path("rules_repo.txt"));
    assert_eq!(rule::repo(), rule::DEFAULT_REPO);
    assert_eq!(rule::repo_base(&rule::repo()), "https://raw.githubusercontent.com/Predidit/KazumiRules/main/");
}

#[test]
fn rule_contents_url() {
    assert_eq!(rule::contents_url("https://github.com/o/r", "https://api.github.com").unwrap(),
               "https://api.github.com/repos/o/r/contents");
    assert_eq!(rule::contents_url("https://github.com/o/r.git/", "https://api.github.com").unwrap(),
               "https://api.github.com/repos/o/r/contents");
    assert_eq!(rule::contents_url("https://github.com/o/r/tree/dev/rules", "https://api.github.com").unwrap(),
               "https://api.github.com/repos/o/r/contents/rules?ref=dev");
    assert!(rule::contents_url("https://x.example/rules/", "https://api.github.com").is_err());
}

#[test]
fn rule_update_all_downloads_deprecated_rules() {
    init();
    let active = route("/allrules/Active.json",
                       r#"{"name":"Active","version":"1","searchURL":"u","searchList":"l","chapterRoads":"r"}"#);
    let gone = route("/allrules/Gone.json",
                     r#"{"name":"Gone","version":"1","deprecated":true,"searchURL":"u2","searchList":"l2","chapterRoads":"r2"}"#);
    let listing = format!(
        r#"[{{"name":"index.json","type":"file","download_url":"{active}"}},
            {{"name":"Active.json","type":"file","download_url":"{active}"}},
            {{"name":"Gone.json","type":"file","download_url":"{gone}"}},
            {{"name":"README.md","type":"file","download_url":"{gone}"}},
            {{"name":"sub","type":"dir"}}]"#
    );
    let endpoint = route("/repos/o/allrules/contents", listing);
    let user = storage::data_path("rules-all-test");

    assert_eq!(rule::fetch_all_rules(&endpoint, &user).unwrap(), 2);
    assert!(std::fs::read_to_string(storage::data_path("rules-all-test/Active.json")).unwrap().contains("Active"));
    let deprecated = std::fs::read_to_string(storage::data_path("rules-all-test/Gone.json")).unwrap();
    assert!(deprecated.contains("deprecated"));
    assert!(!std::path::Path::new(&storage::data_path("rules-all-test/index.json")).exists());
    assert!(!std::path::Path::new(&storage::data_path("rules-all-test/sub.json")).exists());
}

#[test]
fn continue_watching_finds_download_with_stale_path() {
    init();
    // 继续观看 looks the episode up by title + URL; a path from the old KazumiNX folder must not
    // hide the download (it used to, so resuming went online instead of playing the file).
    download::enqueue_from("ResumeRule", "https://r.example/detail", "resume-stale", "第3集", "resume/ep3");
    let t = download::tasks().into_iter().find(|t| t.title == "resume-stale").unwrap();
    let dir = download::task_dir(&t);
    std::fs::create_dir_all(&dir).unwrap();
    let real = format!("{dir}/video.mp4");
    storage::write_file(&real, b"video");
    download::test_finish(&t.id, "sdmc:/switch/KazumiNX/downloads/x/y/video.mp4");

    assert_eq!(download::find_done_episode("resume-stale", "resume/ep3", "").unwrap().local_file, real);
    assert_eq!(download::local_file_for_episode("OtherRule", "resume/ep3", "resume-stale", "第3集"), real);
    assert_eq!(download::first_done_of("resume-stale").unwrap().id, t.id);
    download::remove(&t.id);
    assert!(download::find_done_episode("resume-stale", "resume/ep3", "").is_none());
}
