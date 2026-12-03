//! std implementation of the C++ host layer (src/host/host.cpp) for `cargo test`.
#![allow(clippy::missing_safety_doc)]

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

extern "C" {
    fn fopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
    fn fread(buf: *mut c_void, size: usize, n: usize, f: *mut c_void) -> usize;
    fn fwrite(buf: *const c_void, size: usize, n: usize, f: *mut c_void) -> usize;
    fn fclose(f: *mut c_void) -> c_int;
    fn fflush(f: *mut c_void) -> c_int;
    fn fseeko(f: *mut c_void, off: i64, whence: c_int) -> c_int;
    fn free(p: *mut c_void);
    fn posix_memalign(out: *mut *mut c_void, align: usize, size: usize) -> c_int;
}

struct RawMutex {
    locked: Mutex<bool>,
    cv: Condvar,
}

unsafe fn raw_lock(m: *mut c_void) {
    let m = &*(m as *const RawMutex);
    let mut g = m.locked.lock().unwrap();
    while *g {
        g = m.cv.wait(g).unwrap();
    }
    *g = true;
}

unsafe fn raw_unlock(m: *mut c_void) {
    let m = &*(m as *const RawMutex);
    *m.locked.lock().unwrap() = false;
    m.cv.notify_one();
}

struct RawCond {
    gen: Mutex<u64>,
    cv: Condvar,
}

fn cpath(p: *const c_char) -> String {
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn errno_of(e: &std::io::Error) -> c_int {
    e.raw_os_error().unwrap_or(5)
}

#[no_mangle]
pub unsafe extern "C" fn kz_host_aligned_alloc(align: usize, size: usize) -> *mut c_void {
    let mut p = std::ptr::null_mut();
    if posix_memalign(&mut p, align, size) == 0 { p } else { std::ptr::null_mut() }
}

#[no_mangle]
pub extern "C" fn kz_host_mutex_new() -> *mut c_void {
    Box::into_raw(Box::new(RawMutex { locked: Mutex::new(false), cv: Condvar::new() })) as *mut c_void
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_mutex_free(m: *mut c_void) {
    drop(Box::from_raw(m as *mut RawMutex));
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_mutex_lock(m: *mut c_void) {
    raw_lock(m)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_mutex_unlock(m: *mut c_void) {
    raw_unlock(m)
}

#[no_mangle]
pub extern "C" fn kz_host_cond_new() -> *mut c_void {
    Box::into_raw(Box::new(RawCond { gen: Mutex::new(0), cv: Condvar::new() })) as *mut c_void
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_cond_free(c: *mut c_void) {
    drop(Box::from_raw(c as *mut RawCond));
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_cond_wait(c: *mut c_void, m: *mut c_void, ms: u32) {
    let c = &*(c as *const RawCond);
    let g = c.gen.lock().unwrap();
    let start = *g;
    raw_unlock(m); // notify needs c.gen, which we hold, so no wake-up is lost
    let (g, _) = c.cv.wait_timeout_while(g, Duration::from_millis(ms as u64), |x| *x == start).unwrap();
    drop(g);
    raw_lock(m);
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_cond_notify_all(c: *mut c_void) {
    let c = &*(c as *const RawCond);
    *c.gen.lock().unwrap() += 1;
    c.cv.notify_all();
}

struct SendPtr(usize);
unsafe impl Send for SendPtr {}

#[no_mangle]
pub extern "C" fn kz_host_spawn(f: extern "C" fn(*mut c_void), arg: *mut c_void, stack: usize) -> *mut c_void {
    let a = SendPtr(arg as usize);
    let h = std::thread::Builder::new()
        .stack_size(stack.max(256 * 1024))
        .spawn(move || {
            let a = a;
            f(a.0 as *mut c_void)
        })
        .unwrap();
    Box::into_raw(Box::new(h)) as *mut c_void
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_join(t: *mut c_void) {
    if !t.is_null() {
        let _ = Box::from_raw(t as *mut std::thread::JoinHandle<()>).join();
    }
}
#[no_mangle]
pub extern "C" fn kz_host_sleep_ms(ms: u32) {
    std::thread::sleep(Duration::from_millis(ms as u64));
}
#[no_mangle]
pub extern "C" fn kz_host_now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1_000_000
}
#[no_mangle]
pub extern "C" fn kz_host_unix_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

#[no_mangle]
pub unsafe extern "C" fn kz_host_fopen(path: *const c_char, mode: *const c_char) -> *mut c_void {
    fopen(path, mode)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_fread(f: *mut c_void, buf: *mut c_void, n: usize) -> usize {
    fread(buf, 1, n, f)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_fwrite(f: *mut c_void, buf: *const c_void, n: usize) -> usize {
    fwrite(buf, 1, n, f)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_fclose(f: *mut c_void) -> c_int {
    fclose(f)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_fflush(f: *mut c_void) -> c_int {
    fflush(f)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_fseek(f: *mut c_void, off: i64) -> c_int {
    fseeko(f, off, 0)
}
#[no_mangle]
pub extern "C" fn kz_host_truncate(path: *const c_char, len: i64) -> c_int {
    match std::fs::OpenOptions::new().write(true).open(cpath(path)) {
        Ok(f) if f.set_len(len as u64).is_ok() => 0,
        _ => -1,
    }
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_stat(path: *const c_char, size: *mut i64, is_dir: *mut c_int) -> c_int {
    match std::fs::metadata(cpath(path)) {
        Ok(m) => {
            *size = m.len() as i64;
            *is_dir = m.is_dir() as c_int;
            0
        }
        Err(_) => -1,
    }
}
#[no_mangle]
pub extern "C" fn kz_host_mkdir(path: *const c_char) -> c_int {
    match std::fs::create_dir(cpath(path)) {
        Ok(()) => 0,
        Err(e) => errno_of(&e),
    }
}
#[no_mangle]
pub extern "C" fn kz_host_rmdir(path: *const c_char) -> c_int {
    if std::fs::remove_dir(cpath(path)).is_ok() { 0 } else { -1 }
}
#[no_mangle]
pub extern "C" fn kz_host_unlink(path: *const c_char) -> c_int {
    if std::fs::remove_file(cpath(path)).is_ok() { 0 } else { -1 }
}
#[no_mangle]
pub extern "C" fn kz_host_rename(from: *const c_char, to: *const c_char) -> c_int {
    if std::fs::rename(cpath(from), cpath(to)).is_ok() { 0 } else { -1 }
}
#[no_mangle]
pub extern "C" fn kz_host_list_dir(path: *const c_char, cb: extern "C" fn(*mut c_void, *const c_char, c_int), ctx: *mut c_void) -> c_int {
    let Ok(rd) = std::fs::read_dir(cpath(path)) else { return -1 };
    for e in rd.flatten() {
        let name = CString::new(e.file_name().to_string_lossy().as_bytes()).unwrap();
        cb(ctx, name.as_ptr(), e.path().is_dir() as c_int);
    }
    0
}
#[no_mangle]
pub extern "C" fn kz_host_errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_strerror(err: c_int, buf: *mut c_char, n: usize) {
    let s = CString::new(std::io::Error::from_raw_os_error(err).to_string()).unwrap();
    let b = s.as_bytes_with_nul();
    let len = b.len().min(n);
    std::ptr::copy_nonoverlapping(b.as_ptr() as *const c_char, buf, len);
    *buf.add(len - 1) = 0;
}
#[no_mangle]
pub extern "C" fn kz_host_getenv(name: *const c_char) -> *const c_char {
    // Returned pointers must stay valid: keep one CString per variable.
    static CACHE: OnceLock<Mutex<HashMap<String, CString>>> = OnceLock::new();
    let n = cpath(name);
    let Ok(v) = std::env::var(&n) else { return std::ptr::null() };
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap();
    c.entry(n).or_insert_with(|| CString::new(v).unwrap()).as_ptr()
}
#[no_mangle]
pub extern "C" fn kz_host_log(level: c_int, msg: *const c_char) {
    if std::env::var("KZ_TEST_LOG").is_ok() {
        eprintln!("[core {level}] {}", cpath(msg));
    }
}
#[no_mangle]
pub unsafe extern "C" fn kz_host_xml_free(p: *mut c_void) {
    free(p) // xmlFree defaults to free()
}
