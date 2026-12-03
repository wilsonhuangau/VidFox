//! Minimal libcurl bindings (values checked against curl.h 8.x).
#![allow(dead_code, non_upper_case_globals)]

use core::ffi::{c_char, c_int, c_long, c_uint, c_void};

pub type Curl = c_void;

pub const CURLOPT_URL: c_int = 10002;
pub const CURLOPT_FOLLOWLOCATION: c_int = 52;
pub const CURLOPT_HTTP_VERSION: c_int = 84;
pub const CURLOPT_MAXREDIRS: c_int = 68;
pub const CURLOPT_ACCEPT_ENCODING: c_int = 10102;
pub const CURLOPT_CONNECTTIMEOUT: c_int = 78;
pub const CURLOPT_NOSIGNAL: c_int = 99;
pub const CURLOPT_COOKIEFILE: c_int = 10031;
pub const CURLOPT_SHARE: c_int = 10100;
pub const CURLOPT_TIMEOUT: c_int = 13;
pub const CURLOPT_SSL_VERIFYPEER: c_int = 64;
pub const CURLOPT_SSL_VERIFYHOST: c_int = 81;
pub const CURLOPT_BUFFERSIZE: c_int = 98;
pub const CURLOPT_MAXCONNECTS: c_int = 71;
pub const CURLOPT_FRESH_CONNECT: c_int = 74;
pub const CURLOPT_FORBID_REUSE: c_int = 75;
pub const CURLOPT_ERRORBUFFER: c_int = 10010;
pub const CURL_ERROR_SIZE: usize = 256;
pub const CURLOPT_HTTPHEADER: c_int = 10023;
pub const CURLOPT_POST: c_int = 47;
pub const CURLOPT_POSTFIELDS: c_int = 10015;
pub const CURLOPT_POSTFIELDSIZE: c_int = 60;
pub const CURLOPT_WRITEFUNCTION: c_int = 20011;
pub const CURLOPT_WRITEDATA: c_int = 10001;
pub const CURLOPT_LOW_SPEED_LIMIT: c_int = 19;
pub const CURLOPT_LOW_SPEED_TIME: c_int = 20;
pub const CURLOPT_RESUME_FROM_LARGE: c_int = 30116;
pub const CURLOPT_XFERINFOFUNCTION: c_int = 20219;
pub const CURLOPT_XFERINFODATA: c_int = 10057;
pub const CURLOPT_NOPROGRESS: c_int = 43;
pub const CURLINFO_RESPONSE_CODE: c_int = 2097154;
pub const CURLINFO_EFFECTIVE_URL: c_int = 1048577;
pub const CURL_HTTP_VERSION_1_1: c_long = 2;
pub const CURLE_OK: c_int = 0;
pub const CURLE_ABORTED_BY_CALLBACK: c_int = 42;
pub const CURLE_RANGE_ERROR: c_int = 33;
pub const CURLE_WRITE_ERROR: c_int = 23;
pub const CURL_GLOBAL_DEFAULT: c_long = 3;
pub const CURLSHOPT_SHARE: c_int = 1;
pub const CURLSHOPT_LOCKFUNC: c_int = 3;
pub const CURLSHOPT_UNLOCKFUNC: c_int = 4;
pub const CURL_LOCK_DATA_COOKIE: c_int = 2;
pub const CURL_LOCK_DATA_DNS: c_int = 3;
pub const CURL_LOCK_DATA_SSL_SESSION: c_int = 4;
pub const CURL_LOCK_DATA_CONNECT: c_int = 5;
pub const CURL_LOCK_DATA_LAST: usize = 8;
pub const CURLUPART_URL: c_int = 0;
pub const CURLUE_OK: c_int = 0;

pub type WriteFn = extern "C" fn(*const c_char, usize, usize, *mut c_void) -> usize;
pub type XferFn = extern "C" fn(*mut c_void, i64, i64, i64, i64) -> c_int;
pub type LockFn = extern "C" fn(*mut Curl, c_int, c_int, *mut c_void);
pub type UnlockFn = extern "C" fn(*mut Curl, c_int, *mut c_void);

extern "C" {
    pub fn curl_global_init(flags: c_long) -> c_int;
    pub fn curl_easy_init() -> *mut Curl;
    pub fn curl_easy_setopt(h: *mut Curl, opt: c_int, ...) -> c_int;
    pub fn curl_easy_perform(h: *mut Curl) -> c_int;
    pub fn curl_easy_getinfo(h: *mut Curl, info: c_int, ...) -> c_int;
    pub fn curl_easy_cleanup(h: *mut Curl);
    pub fn curl_easy_strerror(code: c_int) -> *const c_char;
    pub fn curl_slist_append(list: *mut c_void, s: *const c_char) -> *mut c_void;
    pub fn curl_slist_free_all(list: *mut c_void);
    pub fn curl_share_init() -> *mut c_void;
    pub fn curl_share_cleanup(sh: *mut c_void) -> c_int;
    pub fn curl_share_setopt(sh: *mut c_void, opt: c_int, ...) -> c_int;
    pub fn curl_url() -> *mut c_void;
    pub fn curl_url_set(u: *mut c_void, part: c_int, s: *const c_char, flags: c_uint) -> c_int;
    pub fn curl_url_get(u: *mut c_void, part: c_int, out: *mut *mut c_char, flags: c_uint) -> c_int;
    pub fn curl_url_cleanup(u: *mut c_void);
    pub fn curl_free(p: *mut c_void);
}
