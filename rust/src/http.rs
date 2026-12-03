//! HTTP over libcurl: page/API fetches and resumable file downloads.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_void};
use core::ptr;

use crate::curl::*;
use crate::host::{self, cstr, from_cstr};
use crate::sync::Lazy;
use crate::util::DEFAULT_UA;

pub type Headers = BTreeMap<String, String>;

pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Headers,
    pub body: Vec<u8>,
    pub timeout_sec: i64,
    /// New connection, closed afterwards: for retries after a transport error, so a broken
    /// pooled connection is not picked again.
    pub fresh: bool,
    /// Stop after this many body bytes (0: no limit); the response then counts as complete.
    pub max_bytes: usize,
}

impl Request {
    pub fn get(url: &str) -> Self {
        Request { method: String::from("GET"), url: String::from(url), headers: Headers::new(), body: Vec::new(), timeout_sec: 15, fresh: false, max_bytes: 0 }
    }
}

#[derive(Default)]
pub struct Response {
    pub status: i64,
    pub body: Vec<u8>,
    pub effective_url: String,
    pub error: String,
}

impl Response {
    pub fn ok(&self) -> bool {
        self.error.is_empty() && self.status >= 200 && self.status < 400
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

// Shared by every request: one cookie jar (anti-bot cookies set by a JS redirect survive into
// the next request), the DNS cache and open connections. Requests are one short-lived handle
// each, so without the shared connection cache every HLS segment would pay a new TCP connect
// and a full TLS handshake, which is slow on the Switch and far servers.
// TLS sessions are deliberately not shared: curl 7.69 + mbedTLS keeps a session the server
// rejected, so every later handshake to that host failed with "SSL connect error".
struct Share {
    handle: *mut c_void,
    locks: Vec<*mut c_void>,
}
unsafe impl Send for Share {}
unsafe impl Sync for Share {}

extern "C" fn share_lock(_: *mut Curl, data: c_int, _: c_int, _: *mut c_void) {
    unsafe { host::kz_host_mutex_lock(SHARE.locks[data as usize]) }
}
extern "C" fn share_unlock(_: *mut Curl, data: c_int, _: *mut c_void) {
    unsafe { host::kz_host_mutex_unlock(SHARE.locks[data as usize]) }
}

static SHARE: Lazy<Share> = Lazy::new(|| unsafe {
    curl_global_init(CURL_GLOBAL_DEFAULT);
    let locks = (0..CURL_LOCK_DATA_LAST).map(|_| host::kz_host_mutex_new()).collect();
    let h = curl_share_init();
    curl_share_setopt(h, CURLSHOPT_LOCKFUNC, share_lock as LockFn);
    curl_share_setopt(h, CURLSHOPT_UNLOCKFUNC, share_unlock as UnlockFn);
    curl_share_setopt(h, CURLSHOPT_SHARE, CURL_LOCK_DATA_COOKIE as c_long);
    curl_share_setopt(h, CURLSHOPT_SHARE, CURL_LOCK_DATA_DNS as c_long);
    curl_share_setopt(h, CURLSHOPT_SHARE, CURL_LOCK_DATA_CONNECT as c_long);
    Share { handle: h, locks }
});

static ABORT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Makes every transfer in flight (and later ones) fail fast; used when the app quits.
pub fn abort_all() {
    ABORT.store(true, core::sync::atomic::Ordering::SeqCst);
}

fn aborted() -> bool {
    ABORT.load(core::sync::atomic::Ordering::SeqCst)
}

/// Easy handles alive right now (each may be inside curl_easy_perform, and each is attached
/// to the shared connection cache until curl_easy_cleanup).
static LIVE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Quitting: aborts every transfer, waits up to `timeout_ms` until no easy handle is left,
/// then closes the shared connection cache. libnx closes the socket service right after the
/// app returns from main(): a thread still in a socket call crashes (poll on a closed socket)
/// and keep-alive connections left open in the cache make socketExit hang. Returns false if
/// transfers were still running at the timeout (e.g. a blocking DNS lookup curl cannot
/// interrupt); the cache is then left alone.
pub fn shutdown(timeout_ms: u32) -> bool {
    use core::sync::atomic::Ordering::SeqCst;
    abort_all();
    let deadline = crate::host::now_ms() + timeout_ms as u64;
    while LIVE.load(SeqCst) > 0 {
        if crate::host::now_ms() >= deadline {
            return false;
        }
        crate::host::sleep_ms(10);
    }
    // No handle is attached any more and Easy::new refuses new ones: closing the cache closes
    // the idle keep-alive sockets.
    unsafe { curl_share_cleanup(SHARE.handle) };
    true
}

extern "C" fn abort_check(_: *mut c_void, _: i64, _: i64, _: i64, _: i64) -> c_int {
    aborted() as c_int
}

pub fn global_init() {
    let _ = SHARE.handle;
}

fn strerror(code: c_int) -> String {
    unsafe { from_cstr(curl_easy_strerror(code)) }
}

/// An easy handle plus the C strings it points at (they must outlive perform()).
struct Easy {
    h: *mut Curl,
    keep: Vec<Vec<u8>>,
    headers: *mut c_void,
    errbuf: Box<[u8; CURL_ERROR_SIZE]>,
}

/// Transfers running at once (see `Easy::perform`).
static ACTIVE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
const MAX_ACTIVE: usize = if cfg!(target_os = "vita") { 12 } else if cfg!(target_os = "horizon") { 24 } else { 32 }; // 16 segment workers + UI
const CURLE_SSL_CONNECT_ERROR: c_int = 35;

impl Easy {
    fn new(url: &str, timeout_sec: i64) -> Option<Easy> {
        use core::sync::atomic::Ordering::SeqCst;
        // Counted before the abort check (shutdown() sets the flag, then waits for LIVE == 0),
        // so no handle can attach to the shared cache once shutdown() has closed it.
        LIVE.fetch_add(1, SeqCst);
        if aborted() {
            LIVE.fetch_sub(1, SeqCst);
            return None;
        }
        let share = SHARE.handle;
        let h = unsafe { curl_easy_init() };
        if h.is_null() {
            LIVE.fetch_sub(1, SeqCst);
            return None;
        }
        let mut e = Easy { h, keep: Vec::new(), headers: ptr::null_mut(), errbuf: Box::new([0; CURL_ERROR_SIZE]) };
        let eb = e.errbuf.as_mut_ptr() as *mut c_void;
        e.set_ptr(CURLOPT_ERRORBUFFER, eb);
        e.set_str(CURLOPT_URL, url);
        e.set_long(CURLOPT_FOLLOWLOCATION, 1);
        e.set_long(CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_1_1);
        e.set_long(CURLOPT_MAXREDIRS, 8);
        e.set_str(CURLOPT_ACCEPT_ENCODING, "");
        e.set_long(CURLOPT_CONNECTTIMEOUT, 10);
        e.set_long(CURLOPT_NOSIGNAL, 1);
        e.set_str(CURLOPT_COOKIEFILE, "");
        e.set_ptr(CURLOPT_SHARE, share);
        // easy_perform caps the shared cache at this (default 5). TLS is mbedTLS in the app
        // (tools/build_curl_switch.sh), so this only bounds memory and open sockets.
        e.set_long(CURLOPT_MAXCONNECTS, if cfg!(target_os = "horizon") { 20 } else { 24 }); // keeps 16 segment connections alive
        if timeout_sec > 0 {
            e.set_long(CURLOPT_TIMEOUT, timeout_sec as c_long);
        }
        if cfg!(any(target_os = "horizon", target_os = "vita")) {
            // No CA bundle mbedTLS can use on the Switch (or the Vita); homebrew clients skip verification.
            e.set_long(CURLOPT_SSL_VERIFYPEER, 0);
            e.set_long(CURLOPT_SSL_VERIFYHOST, 0);
            e.set_long(CURLOPT_BUFFERSIZE, 128 * 1024);
        }
        Some(e)
    }
    fn set_long(&mut self, opt: c_int, v: c_long) {
        unsafe { curl_easy_setopt(self.h, opt, v) };
    }
    fn set_ptr(&mut self, opt: c_int, p: *mut c_void) {
        unsafe { curl_easy_setopt(self.h, opt, p) };
    }
    fn set_str(&mut self, opt: c_int, s: &str) {
        let c = cstr(s);
        unsafe { curl_easy_setopt(self.h, opt, c.as_ptr() as *const c_char) };
        self.keep.push(c);
    }
    fn set_headers(&mut self, h: &Headers) {
        let mut has_ua = false;
        for (k, v) in h {
            if v.is_empty() {
                continue;
            }
            if k.eq_ignore_ascii_case("user-agent") {
                has_ua = true;
            }
            let line = cstr(&format!("{k}: {v}"));
            self.headers = unsafe { curl_slist_append(self.headers, line.as_ptr() as *const c_char) };
        }
        if !has_ua {
            let line = cstr(&format!("User-Agent: {DEFAULT_UA}"));
            self.headers = unsafe { curl_slist_append(self.headers, line.as_ptr() as *const c_char) };
        }
        let list = self.headers;
        self.set_ptr(CURLOPT_HTTPHEADER, list);
    }
    fn perform(&mut self) -> c_int {
        use core::sync::atomic::Ordering::SeqCst;
        // A cap on transfers at once (sockets and memory on the Switch). With devkitPro's curl,
        // TLS went through the system ssl service (~8 connections per app, then "SSL connect
        // error" everywhere); curl is now built on mbedTLS, and the retry stays for flaky
        // handshakes.
        loop {
            if aborted() {
                return CURLE_ABORTED_BY_CALLBACK;
            }
            let n = ACTIVE.load(SeqCst);
            if n < MAX_ACTIVE && ACTIVE.compare_exchange(n, n + 1, SeqCst, SeqCst).is_ok() {
                break;
            }
            host::sleep_ms(10);
        }
        let mut rc = unsafe { curl_easy_perform(self.h) };
        for wait in [400, 1500] {
            if rc != CURLE_SSL_CONNECT_ERROR || aborted() {
                break;
            }
            host::sleep_ms(wait);
            rc = unsafe { curl_easy_perform(self.h) };
        }
        ACTIVE.fetch_sub(1, SeqCst);
        rc
    }
    /// curl's message for `rc` plus the detail it wrote (e.g. the mbedTLS error behind
    /// "SSL connect error").
    fn error(&self, rc: c_int) -> String {
        let mut s = strerror(rc);
        let n = self.errbuf.iter().position(|&b| b == 0).unwrap_or(CURL_ERROR_SIZE);
        let detail = String::from_utf8_lossy(&self.errbuf[..n]);
        let detail = detail.trim();
        if !detail.is_empty() && detail != s {
            s = format!("{s}（{detail}）");
        }
        s
    }
    fn status(&self) -> i64 {
        let mut s: c_long = 0;
        unsafe { curl_easy_getinfo(self.h, CURLINFO_RESPONSE_CODE, &mut s as *mut c_long) };
        s as i64
    }
    fn effective_url(&self) -> Option<String> {
        let mut p: *const c_char = ptr::null();
        unsafe { curl_easy_getinfo(self.h, CURLINFO_EFFECTIVE_URL, &mut p as *mut *const c_char) };
        if p.is_null() { None } else { Some(unsafe { from_cstr(p) }) }
    }
}

impl Drop for Easy {
    fn drop(&mut self) {
        unsafe {
            curl_easy_cleanup(self.h);
            if !self.headers.is_null() {
                curl_slist_free_all(self.headers);
            }
        }
        LIVE.fetch_sub(1, core::sync::atomic::Ordering::SeqCst);
    }
}

extern "C" fn write_vec(p: *const c_char, size: usize, n: usize, ud: *mut c_void) -> usize {
    let v = unsafe { &mut *(ud as *mut Vec<u8>) };
    v.extend_from_slice(unsafe { core::slice::from_raw_parts(p as *const u8, size * n) });
    size * n
}

struct Limited {
    body: Vec<u8>,
    max: usize,
}

extern "C" fn write_limited(p: *const c_char, size: usize, n: usize, ud: *mut c_void) -> usize {
    let l = unsafe { &mut *(ud as *mut Limited) };
    let room = l.max - l.body.len();
    let take = (size * n).min(room);
    l.body.extend_from_slice(unsafe { core::slice::from_raw_parts(p as *const u8, take) });
    if l.body.len() >= l.max { 0 } else { size * n } // 0 stops the transfer
}

extern "C" fn write_file(p: *const c_char, size: usize, n: usize, ud: *mut c_void) -> usize {
    unsafe { host::kz_host_fwrite(ud, p as *const c_void, size * n) }
}

pub fn fetch(req: &Request) -> Response {
    let mut res = Response::default();
    let Some(mut e) = Easy::new(&req.url, req.timeout_sec) else {
        res.error = String::from("curl init failed");
        return res;
    };
    e.set_headers(&req.headers);
    if req.fresh {
        e.set_long(CURLOPT_FRESH_CONNECT, 1);
        e.set_long(CURLOPT_FORBID_REUSE, 1);
    }
    if req.method == "POST" {
        e.set_long(CURLOPT_POST, 1);
        e.set_long(CURLOPT_POSTFIELDSIZE, req.body.len() as c_long);
        e.set_ptr(CURLOPT_POSTFIELDS, req.body.as_ptr() as *mut c_void);
    }
    let mut body: Vec<u8> = Vec::new();
    let mut limited = Limited { body: Vec::new(), max: req.max_bytes };
    e.set_ptr(CURLOPT_XFERINFOFUNCTION, abort_check as XferFn as *mut c_void);
    e.set_long(CURLOPT_NOPROGRESS, 0);
    if req.max_bytes > 0 {
        e.set_ptr(CURLOPT_WRITEFUNCTION, write_limited as WriteFn as *mut c_void);
        e.set_ptr(CURLOPT_WRITEDATA, &mut limited as *mut Limited as *mut c_void);
    } else {
        e.set_ptr(CURLOPT_WRITEFUNCTION, write_vec as WriteFn as *mut c_void);
        e.set_ptr(CURLOPT_WRITEDATA, &mut body as *mut Vec<u8> as *mut c_void);
    }
    let rc = e.perform();
    if req.max_bytes > 0 {
        body = core::mem::take(&mut limited.body);
    }
    let cut_short = req.max_bytes > 0 && body.len() >= req.max_bytes && rc == CURLE_WRITE_ERROR;
    if rc != CURLE_OK && !cut_short {
        res.error = e.error(rc);
    }
    res.status = e.status();
    res.effective_url = e.effective_url().unwrap_or_else(|| req.url.clone());
    if res.error.is_empty() && (res.status < 200 || res.status >= 400) {
        res.error = format!("HTTP {}", res.status);
    }
    res.body = body;
    res
}

pub fn get_text(url: &str, headers: &[(&str, &str)]) -> Response {
    let mut req = Request::get(url);
    for (k, v) in headers {
        req.headers.insert(k.to_string(), v.to_string());
    }
    fetch(&req)
}

struct Progress<'a> {
    f: &'a mut dyn FnMut(u64, u64) -> bool,
    offset: u64,
}

extern "C" fn xfer_info(p: *mut c_void, dltotal: i64, dlnow: i64, _: i64, _: i64) -> c_int {
    let ctx = unsafe { &mut *(p as *mut Progress) };
    if aborted() {
        return 1;
    }
    let total = if dltotal > 0 { ctx.offset + dltotal as u64 } else { 0 };
    if (ctx.f)(ctx.offset + dlnow.max(0) as u64, total) { 0 } else { 1 }
}

/// Downloads to `path` via a ".part" file, resuming an earlier partial file when the server
/// supports ranges. `progress(downloaded, total)` returns false to abort.
pub fn download_file(
    url: &str,
    headers: &Headers,
    path: &str,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<(), String> {
    let part = format!("{path}.part");
    let mut offset = host::stat(&part).map(|s| s.size.max(0) as u64).unwrap_or(0);
    for _ in 0..2 {
        let Some(file) = host::File::open(&part, if offset > 0 { "ab" } else { "wb" }) else {
            return Err(format!("cannot open {part}"));
        };
        let Some(mut e) = Easy::new(url, 0) else { return Err(String::from("curl init failed")) };
        e.set_long(CURLOPT_LOW_SPEED_LIMIT, 1);
        e.set_long(CURLOPT_LOW_SPEED_TIME, 30);
        e.set_headers(headers);
        if offset > 0 {
            unsafe { curl_easy_setopt(e.h, CURLOPT_RESUME_FROM_LARGE, offset as i64) };
        }
        e.set_ptr(CURLOPT_WRITEFUNCTION, write_file as WriteFn as *mut c_void);
        e.set_ptr(CURLOPT_WRITEDATA, file.raw());
        let mut ctx = Box::new(Progress { f: &mut *progress, offset });
        e.set_ptr(CURLOPT_XFERINFOFUNCTION, xfer_info as XferFn as *mut c_void);
        e.set_ptr(CURLOPT_XFERINFODATA, &mut *ctx as *mut Progress as *mut c_void);
        e.set_long(CURLOPT_NOPROGRESS, 0);
        let rc = e.perform();
        let status = e.status();
        let err = if rc != CURLE_OK { e.error(rc) } else { String::new() };
        drop(e);
        drop(ctx);
        let closed = file.close();

        if offset > 0 && (status == 200 || status == 416 || rc == CURLE_RANGE_ERROR) {
            // Server ignored or rejected the range: start over once.
            host::unlink(&part);
            offset = 0;
            continue;
        }
        if rc != CURLE_OK {
            host::warning!("download: {url} at {offset}+: {err}");
            return Err(err);
        }
        if status >= 400 {
            return Err(format!("HTTP {status}"));
        }
        if !closed {
            return Err(format!("写入失败（{}）", host::strerror(host::errno())));
        }
        host::unlink(path);
        if !host::rename(&part, path) {
            return Err(String::from("rename failed"));
        }
        return Ok(());
    }
    Err(String::from("download failed"))
}

/// Resolves `rel` against `base` (RFC 3986); returns `rel` unchanged if it cannot be resolved.
pub fn url_resolve(base: &str, rel: &str) -> String {
    if rel.is_empty() {
        return String::from(base);
    }
    if rel.starts_with("//") {
        return match base.find("://") {
            Some(p) => format!("{}{}", &base[..p + 1], rel),
            None => format!("https:{rel}"),
        };
    }
    let mut out = String::from(rel);
    unsafe {
        let u = curl_url();
        let b = cstr(base);
        let r = cstr(rel);
        if curl_url_set(u, CURLUPART_URL, b.as_ptr() as _, 0) == CURLUE_OK
            && curl_url_set(u, CURLUPART_URL, r.as_ptr() as _, 0) == CURLUE_OK
        {
            let mut s: *mut c_char = ptr::null_mut();
            if curl_url_get(u, CURLUPART_URL, &mut s, 0) == CURLUE_OK {
                out = from_cstr(s);
                curl_free(s as *mut c_void);
            }
        }
        curl_url_cleanup(u);
    }
    out
}

/// Serialises headers as a JSON object (for the C ABI).
pub fn headers_from_json(v: &serde_json::Value) -> Headers {
    let mut h = Headers::new();
    if let Some(o) = v.as_object() {
        for (k, val) in o {
            if let Some(s) = val.as_str() {
                h.insert(k.clone(), String::from(s));
            }
        }
    }
    h
}

