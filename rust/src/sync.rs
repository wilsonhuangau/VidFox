//! Blocking lock, condition variable and lazy global on top of the host's OS primitives.
//! (A spin lock is not an option: Horizon does not preempt threads of equal priority on one
//! core, so a spinning thread can starve the holder forever.)

use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::mem::MaybeUninit;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicPtr, AtomicU8, Ordering};

use crate::host::*;

/// The OS lock is created on first use, so `new` is const and works in statics.
pub struct Mutex<T> {
    raw: AtomicPtr<c_void>,
    data: UnsafeCell<T>,
}

fn lazy_raw(slot: &AtomicPtr<c_void>, make: unsafe extern "C" fn() -> *mut c_void, free: unsafe extern "C" fn(*mut c_void)) -> *mut c_void {
    let p = slot.load(Ordering::Acquire);
    if !p.is_null() {
        return p;
    }
    let n = unsafe { make() };
    match slot.compare_exchange(core::ptr::null_mut(), n, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => n,
        Err(existing) => {
            unsafe { free(n) };
            existing
        }
    }
}

unsafe impl<T: Send> Send for Mutex<T> {}
unsafe impl<T: Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(v: T) -> Self {
        Mutex { raw: AtomicPtr::new(core::ptr::null_mut()), data: UnsafeCell::new(v) }
    }
    fn raw(&self) -> *mut c_void {
        lazy_raw(&self.raw, kz_host_mutex_new, kz_host_mutex_free)
    }
    pub fn lock(&self) -> MutexGuard<'_, T> {
        unsafe { kz_host_mutex_lock(self.raw()) };
        MutexGuard { m: self }
    }
}

impl<T> Drop for Mutex<T> {
    fn drop(&mut self) {
        let p = *self.raw.get_mut();
        if !p.is_null() {
            unsafe { kz_host_mutex_free(p) }
        }
    }
}

pub struct MutexGuard<'a, T> {
    m: &'a Mutex<T>,
}

impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.m.data.get() }
    }
}

impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.m.data.get() }
    }
}

impl<T> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        unsafe { kz_host_mutex_unlock(self.m.raw()) }
    }
}

pub struct Condvar {
    raw: AtomicPtr<c_void>,
}

unsafe impl Send for Condvar {}
unsafe impl Sync for Condvar {}

impl Condvar {
    pub const fn new() -> Self {
        Condvar { raw: AtomicPtr::new(core::ptr::null_mut()) }
    }
    fn raw(&self) -> *mut c_void {
        lazy_raw(&self.raw, kz_host_cond_new, kz_host_cond_free)
    }
    pub fn notify_all(&self) {
        unsafe { kz_host_cond_notify_all(self.raw()) }
    }
    /// Waits for a notification or `ms` milliseconds; the lock is held again on return.
    pub fn wait_timeout<'a, T>(&self, g: MutexGuard<'a, T>, ms: u32) -> MutexGuard<'a, T> {
        unsafe { kz_host_cond_wait(self.raw(), g.m.raw(), ms) };
        g
    }
}

impl Drop for Condvar {
    fn drop(&mut self) {
        let p = *self.raw.get_mut();
        if !p.is_null() {
            unsafe { kz_host_cond_free(p) }
        }
    }
}

/// A global initialised on first use.
pub struct Lazy<T> {
    state: AtomicU8, // 0 empty, 1 initialising, 2 ready
    val: UnsafeCell<MaybeUninit<T>>,
    init: fn() -> T,
}

unsafe impl<T: Send + Sync> Sync for Lazy<T> {}

impl<T> Lazy<T> {
    pub const fn new(init: fn() -> T) -> Self {
        Lazy { state: AtomicU8::new(0), val: UnsafeCell::new(MaybeUninit::uninit()), init }
    }
}

impl<T> Deref for Lazy<T> {
    type Target = T;
    fn deref(&self) -> &T {
        loop {
            match self.state.load(Ordering::Acquire) {
                2 => return unsafe { (*self.val.get()).assume_init_ref() },
                0 if self.state.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok() => {
                    unsafe { (*self.val.get()).write((self.init)()) };
                    self.state.store(2, Ordering::Release);
                }
                _ => sleep_ms(1),
            }
        }
    }
}
