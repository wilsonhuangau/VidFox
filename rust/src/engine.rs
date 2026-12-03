//! Native (no WebView) version of Kazumi's XPath rule engine: search, episode lists, and
//! finding a playable media URL in an episode page without running JavaScript.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use serde::Serialize;
use serde_json::Value;

use crate::http::{self, url_resolve, Headers, Request, Response};
use crate::rule::Rule;
use crate::util::*;
use crate::xml::Doc;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SearchItem {
    pub name: String,
    pub src: String, // absolute detail-page URL
}

#[derive(Serialize, serde::Deserialize, Default, Clone, Debug)]
pub struct Road {
    pub name: String,
    pub names: Vec<String>,
    pub urls: Vec<String>, // absolute episode-page URLs
}

#[derive(Serialize, serde::Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoSource {
    pub url: String,     // m3u8 / mp4
    pub referer: String, // sent by the player and the downloader
    pub user_agent: String,
    pub hls: bool,
}

impl VideoSource {
    pub fn headers(&self) -> Headers {
        let mut h = Headers::new();
        if !self.referer.is_empty() {
            h.insert(String::from("Referer"), self.referer.clone());
        }
        h.insert(
            String::from("User-Agent"),
            String::from(if self.user_agent.is_empty() { DEFAULT_UA } else { &self.user_agent }),
        );
        h
    }
}

fn page_headers(rule: &Rule, referer: &str) -> Headers {
    let mut h = Headers::new();
    h.insert(String::from("User-Agent"), String::from(if rule.user_agent.is_empty() { DEFAULT_UA } else { &rule.user_agent }));
    h.insert(String::from("Referer"), String::from(referer));
    h.insert(String::from("Accept"), String::from("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"));
    h.insert(String::from("Accept-Language"), String::from("zh-CN,zh;q=0.9"));
    h
}

/// Small anti-bot pages that only do `window.location.replace('...')`: follow them natively.
pub(crate) fn js_redirect_target(body: &str) -> Option<String> {
    if body.len() > 6000 {
        return None;
    }
    let b = body.as_bytes();
    for pat in ["location.replace(", "location.href=", "location.href =", "window.location=", "window.location =", "location.assign("] {
        let Some(p) = body.find(pat) else { continue };
        let mut p = p + pat.len();
        while p < b.len() && (b[p] == b' ' || b[p] == b'(') {
            p += 1;
        }
        if p >= b.len() || (b[p] != b'\'' && b[p] != b'"') {
            continue;
        }
        let q = b[p] as char;
        let Some(e) = body[p + 1..].find(q) else { continue };
        return Some(String::from(&body[p + 1..p + 1 + e]));
    }
    None
}

fn fetch_page(mut req: Request) -> Response {
    let mut res = http::fetch(&req);
    for _ in 0..3 {
        if !res.ok() {
            break;
        }
        // Redirect stubs are tiny; skip the text conversion for real pages.
        if res.body.len() > 6000 {
            break;
        }
        let Some(target) = js_redirect_target(&res.text()) else { break };
        req.url = url_resolve(&res.effective_url, &target);
        req.method = String::from("GET");
        req.body.clear();
        res = http::fetch(&req);
    }
    res
}

fn is_captcha_page(body: &str) -> bool {
    ["请验证", "安全验证", "人机验证", "Just a moment", "cf-browser-verification", "challenge-platform"]
        .iter()
        .any(|m| body.contains(m))
}

/// Why a page that gave no search results is not a real result page: a parked or for-sale
/// domain, a maintenance notice, a browser check, or a JS-only redirect. None when it looks
/// like an ordinary page (the site may simply not carry the title).
pub(crate) fn dead_page(body: &str) -> Option<&'static str> {
    let lower = body.to_ascii_lowercase();
    let has = |marks: &[&str]| marks.iter().any(|m| lower.contains(m));
    if has(&["parklogic", "sedoparking", "domain is for sale", "is for sale", "buy this domain", "域名出售", "正在出售", "域名转让"]) {
        return Some("域名已失效（停放或出售页）");
    }
    if has(&["网站维护中", "站点维护中", "系统维护中"]) {
        return Some("网站维护中");
    }
    if has(&["正在验证浏览器", "checking your browser", "security check", "ddos protection", "请启用 javascript", "请开启javascript", "enable javascript and cookies"]) {
        return Some("需要浏览器验证（本机版不支持）");
    }
    let title = lower.find("<title>").and_then(|a| lower[a + 7..].find("</title>").map(|b| String::from(lower[a + 7..a + 7 + b].trim()))).unwrap_or_default();
    // A few KB of page whose only content is a loader script: the real page needs JS.
    if body.len() < 12 * 1024 && (title.starts_with("loading") || title.starts_with("redirecting") || title == "请稍候" || visible_chars(&lower) < 8) {
        return Some("页面要靠 JS 跳转（域名可能已更换，或有浏览器验证）");
    }
    None
}

/// Characters of text a browser would show (scripts, styles, tags and spaces left out).
fn visible_chars(lower_html: &str) -> usize {
    let mut n = 0;
    let mut rest = lower_html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            n += rest.chars().filter(|c| !c.is_whitespace()).count();
            break;
        };
        n += rest[..lt].chars().filter(|c| !c.is_whitespace()).count();
        rest = &rest[lt..];
        // Skip the whole element for scripts and styles, else just the tag.
        let close = if rest.starts_with("<script") { "</script>" } else if rest.starts_with("<style") { "</style>" } else { ">" };
        match rest.find(close) {
            Some(e) => rest = &rest[e + close.len()..],
            None => break,
        }
    }
    n
}

/// The balanced {...} object starting at `start` (which must be '{').
pub(crate) fn balanced_object(s: &str, start: usize) -> Option<&str> {
    let b = s.as_bytes();
    let (mut depth, mut in_str, mut quote) = (0i32, false, 0u8);
    let mut i = start;
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                in_str = false;
            }
        } else if c == b'"' || c == b'\'' {
            in_str = true;
            quote = c;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                return s.get(start..=i);
            }
        }
        i += 1;
    }
    None
}

fn is_url_char(c: u8) -> bool {
    c > 32 && !matches!(c, b'"' | b'\'' | b'<' | b'>' | b'`' | b'\\' | b'(' | b')' | b',' | b' ')
}

pub(crate) fn is_ad_url(url: &str) -> bool {
    let l = lower(url);
    let path = &l[..l.find('?').unwrap_or(l.len())];
    let file = &path[path.rfind('/').map(|i| i + 1).unwrap_or(0)..];
    ["/ad/", "/ads/", "advert", "guanggao", "/gg/"].iter().any(|m| path.contains(m))
        || ["ad.", "ads.", "adposter", "ad_", "ad-", "poster", "preroll"].iter().any(|m| file.starts_with(m))
}

pub fn looks_like_media(u: &str) -> bool {
    if !u.starts_with("http") {
        return false;
    }
    let l = lower(u);
    let path = &l[..l.find('?').unwrap_or(l.len())];
    [".m3u8", ".mp4", ".flv", ".mkv"].iter().any(|e| path.ends_with(e)) || l.contains(".m3u8")
}

/// MacCMS pages: `var player_aaaa = {"url":"...","encrypt":0,...}`.
pub fn extract_player_url(html: &str) -> String {
    let mut pos = 0;
    while let Some(off) = html[pos..].find("player_") {
        let at = pos + off;
        pos = at + 7;
        let (Some(eq), Some(brace)) = (html[at..].find('=').map(|x| x + at), html[at..].find('{').map(|x| x + at)) else {
            continue;
        };
        if brace < eq || brace - eq > 4 {
            continue;
        }
        let Some(obj) = balanced_object(html, brace) else { continue };
        let Ok(j) = serde_json::from_str::<Value>(obj) else { continue };
        let Some(url) = j.get("url").and_then(Value::as_str) else { continue };
        let enc = match j.get("encrypt") {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
            _ => 0,
        };
        return match enc {
            1 => url_decode(url),
            2 => url_decode(&String::from_utf8_lossy(&base64_decode(url))),
            _ => String::from(url),
        };
    }
    String::new()
}

/// First http(s) .m3u8 / .mp4 URL anywhere in the text (escaped slashes allowed), skipping ads.
pub fn find_media_url(raw: &str) -> String {
    let text = raw.replace("\\/", "/");
    let b = text.as_bytes();
    for ext in [".m3u8", ".mp4"] {
        let mut pos = 0;
        while let Some(off) = text[pos..].find(ext) {
            let at = pos + off;
            let ext_end = at + ext.len();
            pos = ext_end;
            let Some(start) = text[..at].rfind("http") else { continue };
            // Only real URLs: a percent-encoded one ("https%3A%2F%2F…", e.g. inside an
            // iframe's ?url=) would resolve to a bogus relative link; step 3 decodes those.
            let rest = &text[start..];
            if !rest.starts_with("http://") && !rest.starts_with("https://") {
                continue;
            }
            if ext_end - start > 2048 || !b[start..ext_end].iter().all(|&c| is_url_char(c)) {
                continue;
            }
            let mut end = ext_end;
            while end < b.len() && is_url_char(b[end]) {
                end += 1;
            }
            let url = &text[start..end];
            if is_ad_url(url) {
                continue;
            }
            return String::from(url);
        }
    }
    String::new()
}

pub fn search(rule: &Rule, keyword: &str) -> Result<Vec<SearchItem>, String> {
    if rule.is_vod() {
        return crate::vod::search(rule, keyword);
    }
    let mut url = rule.search_url.replace("@keyword", &url_encode_component(keyword));
    let mut req = Request::get("");
    req.headers = page_headers(rule, rule.effective_referer());
    if rule.use_post {
        req.method = String::from("POST");
        if let Some(q) = url.find('?') {
            req.body = Vec::from(&url.as_bytes()[q + 1..]);
            url.truncate(q);
        }
        req.headers.insert(String::from("Content-Type"), String::from("application/x-www-form-urlencoded"));
    }
    req.url = url;
    let res = fetch_page(req);
    if !res.ok() {
        return Err(res.error);
    }
    let body = res.text();
    if is_captcha_page(&body) {
        return Err(String::from("需要验证码（本机版不支持）"));
    }
    let doc = Doc::parse(body.as_bytes(), &res.effective_url);
    if !doc.ok() {
        return Err(String::from("HTML 解析失败"));
    }
    let mut items = Vec::new();
    for node in doc.query(&rule.search_list, None) {
        let names = doc.query(&rule.search_name, Some(node));
        let links = doc.query(&rule.search_result, Some(node));
        let (Some(n), Some(l)) = (names.first(), links.first()) else { continue };
        let name = trim(&n.text());
        let href = trim(&l.attr("href"));
        if name.is_empty() || href.is_empty() {
            continue;
        }
        items.push(SearchItem { name, src: url_resolve(&rule.base_url, &href) });
    }
    if items.is_empty() {
        if let Some(why) = dead_page(&body) {
            return Err(String::from(why));
        }
        return Err(String::from("没有结果"));
    }
    Ok(items)
}

/// Episodes of a title: the longest line (lines usually carry the same episodes).
pub fn episode_count(roads: &[Road]) -> u32 {
    roads.iter().map(|r| r.urls.len()).max().unwrap_or(0) as u32
}

fn saved_chapters_path(rule_name: &str, detail_url: &str) -> String {
    format!("{}/{}.json", crate::storage::data_path("chapters"), crate::download::make_id(rule_name, detail_url))
}

/// The episode list `chapters_cached` last saved for a source page, without fetching.
pub fn saved_chapters(rule_name: &str, detail_url: &str) -> Option<Vec<Road>> {
    crate::storage::read_string(&saved_chapters_path(rule_name, detail_url)).and_then(|t| serde_json::from_str(&t).ok())
}

/// `chapters`, with the last list kept on the SD card: without network the page still shows
/// the episodes, and the downloaded ones play.
pub fn chapters_cached(rule: &Rule, detail_url: &str) -> Result<Vec<Road>, String> {
    let dir = crate::storage::data_path("chapters");
    let path = saved_chapters_path(&rule.name, detail_url);
    match chapters(rule, detail_url) {
        Ok(roads) => {
            if roads.iter().any(|r| !r.urls.is_empty()) {
                if let Ok(text) = serde_json::to_string(&roads) {
                    let _ = crate::storage::make_dirs(&dir);
                    crate::storage::write_file(&path, text.as_bytes());
                }
            }
            Ok(roads)
        }
        Err(e) => match crate::storage::read_string(&path).and_then(|t| serde_json::from_str::<Vec<Road>>(&t).ok()) {
            Some(roads) if !roads.is_empty() => {
                crate::host::info!("chapters: {} offline copy ({e})", rule.name);
                Ok(roads)
            }
            _ => Err(e),
        },
    }
}

pub fn chapters(rule: &Rule, detail_url: &str) -> Result<Vec<Road>, String> {
    if rule.is_vod() {
        return crate::vod::chapters(rule, detail_url);
    }
    let mut req = Request::get(detail_url);
    req.headers = page_headers(rule, rule.effective_referer());
    let res = fetch_page(req);
    if !res.ok() {
        return Err(res.error);
    }
    let body = res.text();
    if is_captcha_page(&body) {
        return Err(String::from("需要验证码（本机版不支持）"));
    }
    let doc = Doc::parse(body.as_bytes(), &res.effective_url);
    let mut roads = Vec::new();
    for road_node in doc.query(&rule.chapter_roads, None) {
        let mut road = Road::default();
        for e in doc.query(&rule.chapter_result, Some(road_node)) {
            let href = trim(&e.attr("href"));
            if href.is_empty() {
                continue;
            }
            let name = strip_whitespace(&e.text());
            let ep = road.urls.len() + 1;
            road.urls.push(url_resolve(&rule.base_url, &href));
            road.names.push(if name.is_empty() { format!("第{ep}集") } else { name });
        }
        if road.urls.is_empty() {
            continue;
        }
        road.name = format!("播放列表{}", roads.len() + 1);
        roads.push(road);
    }
    if roads.is_empty() {
        return Err(String::from("没有找到剧集"));
    }
    Ok(roads)
}

pub fn resolve(rule: &Rule, episode_url: &str) -> Result<VideoSource, String> {
    if rule.is_vod() {
        return crate::vod::resolve(rule, episode_url);
    }
    let mut req = Request::get(episode_url);
    req.headers = page_headers(rule, rule.effective_referer());
    let res = fetch_page(req);
    if !res.ok() {
        return Err(res.error);
    }
    let page = res.text();
    let base = res.effective_url.clone();
    let finish = |url: &str, referer: &str| {
        let url = url_escape_unsafe(&url_resolve(&base, url));
        let hls = lower(&url).contains(".m3u8");
        Ok(VideoSource { url, referer: String::from(referer), user_agent: rule.user_agent.clone(), hls })
    };

    // 1. MacCMS player config.
    let player = extract_player_url(&page);
    if looks_like_media(&player) && !is_ad_url(&player) {
        return finish(&player, episode_url);
    }

    // 2. Media URL embedded anywhere in the page.
    let inline = find_media_url(&page);
    if !inline.is_empty() {
        return finish(&inline, episode_url);
    }

    // 3. <iframe> players: the media URL is often a query parameter, or sits in the iframe
    //    document itself.
    let doc = Doc::parse(page.as_bytes(), &base);
    let mut frames: Vec<String> = vec![];
    if player.starts_with("http") && !is_ad_url(&player) {
        frames.push(player.clone());
    }
    for f in doc.query("//iframe", None) {
        for a in ["src", "data-src"] {
            let s = trim(&f.attr(a));
            if !s.is_empty() && !s.starts_with("about:") && !s.starts_with("javascript:") {
                frames.push(url_resolve(&base, &s));
            }
        }
    }
    for v in doc.query("//video|//video/source", None) {
        let src = v.attr("src");
        if looks_like_media(&url_resolve(&base, &src)) {
            return finish(&src, episode_url);
        }
    }
    drop(doc);

    for frame in &frames {
        for key in ["url", "v", "vid", "src"] {
            let p = url_decode(&url_query_param(frame, key));
            if looks_like_media(&p) && !is_ad_url(&p) {
                return finish(&p, frame);
            }
        }
        let mut fr = Request::get(frame);
        fr.headers = page_headers(rule, episode_url);
        let fres = fetch_page(fr);
        if !fres.ok() {
            continue;
        }
        let ftext = fres.text();
        let m = find_media_url(&ftext);
        if !m.is_empty() {
            return finish(&url_resolve(&fres.effective_url, &m), frame);
        }
        let p2 = extract_player_url(&ftext);
        if looks_like_media(&p2) && !is_ad_url(&p2) {
            return finish(&p2, frame);
        }
    }

    if !player.is_empty() {
        let head: String = player.chars().take(24).collect();
        Err(format!("播放地址需要 JS 解析（{head}…），本机版暂不支持"))
    } else {
        Err(String::from("页面里没有可直接播放的地址，此源需要 WebView"))
    }
}
