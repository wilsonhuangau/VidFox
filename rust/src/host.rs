//! C functions provided by the C++ host (`src/host/host.cpp`) and libc, with safe wrappers.

use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{c_char, c_int, c_void};

#[cfg_attr(test, allow(dead_code))]
extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn realloc(p: *mut c_void, size: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    #[link_name = "abort"]
    fn c_abort() -> !;

    fn kz_host_aligned_alloc(align: usize, size: usize) -> *mut c_void;

    pub fn kz_host_mutex_new() -> *mut c_void;
    pub fn kz_host_mutex_free(m: *mut c_void);
    pub fn kz_host_mutex_lock(m: *mut c_void);
    pub fn kz_host_mutex_unlock(m: *mut c_void);
    pub fn kz_host_cond_new() -> *mut c_void;
    pub fn kz_host_cond_free(c: *mut c_void);
    pub fn kz_host_cond_wait(c: *mut c_void, m: *mut c_void, timeout_ms: u32);
    pub fn kz_host_cond_notify_all(c: *mut c_void);

    fn kz_host_spawn(f: extern "C" fn(*mut c_void), arg: *mut c_void, stack: usize) -> *mut c_void;
    fn kz_host_join(t: *mut c_void);
    fn kz_host_sleep_ms(ms: u32);
    fn kz_host_now_ms() -> u64;
    fn kz_host_unix_secs() -> i64;

    fn kz_host_fopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
    fn kz_host_fread(f: *mut c_void, buf: *mut c_void, n: usize) -> usize;
    pub fn kz_host_fwrite(f: *mut c_void, buf: *const c_void, n: usize) -> usize;
    fn kz_host_fclose(f: *mut c_void) -> c_int;
    fn kz_host_fflush(f: *mut c_void) -> c_int;
    fn kz_host_fseek(f: *mut c_void, off: i64) -> c_int;
    fn kz_host_truncate(path: *const c_char, len: i64) -> c_int;
    fn kz_host_stat(path: *const c_char, size: *mut i64, is_dir: *mut c_int) -> c_int;
    fn kz_host_mkdir(path: *const c_char) -> c_int;
    fn kz_host_rmdir(path: *const c_char) -> c_int;
    fn kz_host_unlink(path: *const c_char) -> c_int;
    fn kz_host_rename(from: *const c_char, to: *const c_char) -> c_int;
    fn kz_host_list_dir(
        path: *const c_char,
        cb: extern "C" fn(*mut c_void, *const c_char, c_int),
        ctx: *mut c_void,
    ) -> c_int;
    fn kz_host_errno() -> c_int;
    fn kz_host_strerror(err: c_int, buf: *mut c_char, n: usize);
    fn kz_host_getenv(name: *const c_char) -> *const c_char;
    fn kz_host_log(level: c_int, msg: *const c_char);
}

#[cfg_attr(test, allow(dead_code))]
pub fn abort() -> ! {
    unsafe { c_abort() }
}

// ---------- allocator ---------------------------------------------------------------------

#[cfg_attr(test, allow(dead_code))]
pub struct Malloc;

#[cfg_attr(test, allow(dead_code))]
const MIN_ALIGN: usize = 16;

unsafe impl GlobalAlloc for Malloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if l.align() <= MIN_ALIGN {
            malloc(l.size().max(1)) as *mut u8
        } else {
            kz_host_aligned_alloc(l.align(), l.size().max(1)) as *mut u8
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, _l: Layout) {
        free(p as *mut c_void)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        if l.align() <= MIN_ALIGN {
            return realloc(p as *mut c_void, new_size.max(1)) as *mut u8;
        }
        let n = self.alloc(Layout::from_size_align_unchecked(new_size, l.align()));
        if !n.is_null() {
            core::ptr::copy_nonoverlapping(p, n, l.size().min(new_size));
            free(p as *mut c_void);
        }
        n
    }
}

// ---------- C strings ---------------------------------------------------------------------

/// NUL-terminated copy of `s` (interior NULs are cut off).
pub fn cstr(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let mut v = Vec::with_capacity(end + 1);
    v.extend_from_slice(&b[..end]);
    v.push(0);
    v
}

/// Copies a borrowed C string (NULL -> "").
pub unsafe fn from_cstr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| *p.add(i) != 0).count();
    let bytes = core::slice::from_raw_parts(p as *const u8, len);
    String::from_utf8_lossy(bytes).into_owned()
}

// ---------- logging -----------------------------------------------------------------------

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum LogLevel {
    Error = 0,
    Warning = 1,
    Info = 2,
    Debug = 3,
}

pub fn log(level: LogLevel, msg: &str) {
    let c = cstr(msg);
    unsafe { kz_host_log(level as c_int, c.as_ptr() as *const c_char) }
}

macro_rules! info {
    ($($t:tt)*) => { $crate::host::log($crate::host::LogLevel::Info, &alloc::format!($($t)*)) };
}
pub(crate) use info;

macro_rules! warning {
    ($($t:tt)*) => { $crate::host::log($crate::host::LogLevel::Warning, &alloc::format!($($t)*)) };
}
pub(crate) use warning;

// ---------- time / threads ----------------------------------------------------------------

pub fn sleep_ms(ms: u32) {
    unsafe { kz_host_sleep_ms(ms) }
}

/// Monotonic milliseconds.
pub fn now_ms() -> u64 {
    unsafe { kz_host_now_ms() }
}

pub fn unix_secs() -> i64 {
    unsafe { kz_host_unix_secs() }
}

pub struct JoinHandle(*mut c_void);
unsafe impl Send for JoinHandle {}

impl JoinHandle {
    pub fn join(self) {
        unsafe { kz_host_join(self.0) }
        core::mem::forget(self);
    }
}

impl Drop for JoinHandle {
    // libnx cannot detach threads, so every thread is joined.
    fn drop(&mut self) {
        unsafe { kz_host_join(self.0) }
    }
}

extern "C" fn trampoline<F: FnOnce()>(arg: *mut c_void) {
    let f = unsafe { alloc::boxed::Box::from_raw(arg as *mut F) };
    f();
}

/// Starts a joinable OS thread with the given stack size.
pub fn spawn<F: FnOnce() + Send + 'static>(stack: usize, f: F) -> JoinHandle {
    let arg = alloc::boxed::Box::into_raw(alloc::boxed::Box::new(f)) as *mut c_void;
    let h = unsafe { kz_host_spawn(trampoline::<F>, arg, stack) };
    if h.is_null() {
        // Could not start a thread: run inline rather than lose the work.
        trampoline::<F>(arg);
    }
    JoinHandle(h)
}

// ---------- files ---------------------------------------------------------------------------

pub struct File(*mut c_void);
unsafe impl Send for File {}

impl File {
    pub fn open(path: &str, mode: &str) -> Option<File> {
        let p = cstr(path);
        let m = cstr(mode);
        let f = unsafe { kz_host_fopen(p.as_ptr() as _, m.as_ptr() as _) };
        if f.is_null() { None } else { Some(File(f)) }
    }
    pub fn raw(&self) -> *mut c_void {
        self.0
    }
    pub fn write_all(&mut self, data: &[u8]) -> bool {
        data.is_empty() || unsafe { kz_host_fwrite(self.0, data.as_ptr() as _, data.len()) } == data.len()
    }
    pub fn read_to_end(&mut self, out: &mut Vec<u8>) {
        let mut buf = [0u8; 16384];
        loop {
            let n = unsafe { kz_host_fread(self.0, buf.as_mut_ptr() as _, buf.len()) };
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
    }
    /// Reads up to `buf.len()` bytes; 0 at end of file.
    pub fn read(&mut self, buf: &mut [u8]) -> usize {
        unsafe { kz_host_fread(self.0, buf.as_mut_ptr() as _, buf.len()) }
    }
    pub fn flush(&mut self) -> bool {
        unsafe { kz_host_fflush(self.0) == 0 }
    }
    pub fn seek(&mut self, offset: u64) -> bool {
        unsafe { kz_host_fseek(self.0, offset as i64) == 0 }
    }
    /// Closes the file; false when buffered data could not be written.
    pub fn close(self) -> bool {
        let ok = unsafe { kz_host_fclose(self.0) } == 0;
        core::mem::forget(self);
        ok
    }
}

impl Drop for File {
    fn drop(&mut self) {
        unsafe { kz_host_fclose(self.0) };
    }
}

pub struct Stat {
    pub size: i64,
    pub is_dir: bool,
}

pub fn stat(path: &str) -> Option<Stat> {
    let p = cstr(path);
    let mut size = 0i64;
    let mut dir: c_int = 0;
    if unsafe { kz_host_stat(p.as_ptr() as _, &mut size, &mut dir) } == 0 {
        Some(Stat { size, is_dir: dir != 0 })
    } else {
        None
    }
}

/// mkdir; returns 0 or the errno.
pub fn mkdir(path: &str) -> i32 {
    let p = cstr(path);
    unsafe { kz_host_mkdir(p.as_ptr() as _) }
}

pub fn rmdir(path: &str) -> bool {
    let p = cstr(path);
    unsafe { kz_host_rmdir(p.as_ptr() as _) == 0 }
}

pub fn unlink(path: &str) -> bool {
    let p = cstr(path);
    unsafe { kz_host_unlink(p.as_ptr() as _) == 0 }
}

pub fn truncate(path: &str, len: u64) -> bool {
    let p = cstr(path);
    unsafe { kz_host_truncate(p.as_ptr() as _, len as i64) == 0 }
}

pub fn rename(from: &str, to: &str) -> bool {
    let a = cstr(from);
    let b = cstr(to);
    unsafe { kz_host_rename(a.as_ptr() as _, b.as_ptr() as _) == 0 }
}

extern "C" fn list_cb(ctx: *mut c_void, name: *const c_char, is_dir: c_int) {
    let out = unsafe { &mut *(ctx as *mut Vec<(String, bool)>) };
    out.push((unsafe { from_cstr(name) }, is_dir != 0));
}

/// Entries of a directory (without "." and ".."), or None if it cannot be opened.
pub fn list_dir(path: &str) -> Option<Vec<(String, bool)>> {
    let p = cstr(path);
    let mut out: Vec<(String, bool)> = Vec::new();
    let rc = unsafe { kz_host_list_dir(p.as_ptr() as _, list_cb, &mut out as *mut _ as *mut c_void) };
    if rc == 0 { Some(out) } else { None }
}

pub fn errno() -> i32 {
    unsafe { kz_host_errno() }
}

pub fn strerror(err: i32) -> String {
    let mut buf = [0u8; 128];
    unsafe { kz_host_strerror(err, buf.as_mut_ptr() as *mut c_char, buf.len()) };
    unsafe { from_cstr(buf.as_ptr() as *const c_char) }
}

pub fn getenv(name: &str) -> Option<String> {
    let n = cstr(name);
    let p = unsafe { kz_host_getenv(n.as_ptr() as _) };
    if p.is_null() { None } else { Some(unsafe { from_cstr(p) }) }
}
