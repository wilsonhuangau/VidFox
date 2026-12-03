//! Background work for the UI state machines. Two pools of long-lived threads (libnx cannot
//! detach threads, so workers are never joined and live as long as the app):
//! - `search`: a fixed number of workers, so a 70-source search cannot use up the Switch's
//!   sockets (2 in applet mode, 6 on Switch, 12 on desktop);
//! - `general`: grows when every worker is busy (episode lists, link checks, playback URLs),
//!   so those never wait behind a search.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

use crate::host;
use crate::sync::{Condvar, Mutex};

type Job = Box<dyn FnOnce() + Send>;

static LOW_RESOURCE: AtomicBool = AtomicBool::new(false);

/// Applet (album) mode on the Switch: little memory, 2 sockets. Set by the app at startup.
pub fn set_low_resource(on: bool) {
    LOW_RESOURCE.store(on, SeqCst);
}

pub fn low_resource() -> bool {
    LOW_RESOURCE.load(SeqCst)
}

pub struct Pool {
    queue: Mutex<VecDeque<Job>>,
    cv: Condvar,
    idle: AtomicUsize,
    threads: AtomicUsize,
    max: fn() -> usize,
}

const STACK: usize = 256 * 1024;

impl Pool {
    const fn new(max: fn() -> usize) -> Self {
        Pool { queue: Mutex::new(VecDeque::new()), cv: Condvar::new(), idle: AtomicUsize::new(0), threads: AtomicUsize::new(0), max }
    }

    pub fn spawn(&'static self, job: impl FnOnce() + Send + 'static) {
        let mut q = self.queue.lock();
        q.push_back(Box::new(job));
        let waiting = q.len();
        drop(q);
        // Start a worker when the queued jobs outnumber the idle ones and the cap allows it.
        if waiting > self.idle.load(SeqCst) {
            let n = self.threads.load(SeqCst);
            if n < (self.max)() && self.threads.compare_exchange(n, n + 1, SeqCst, SeqCst).is_ok() {
                core::mem::forget(host::spawn(STACK, move || self.worker()));
            }
        }
        self.cv.notify_all();
    }

    fn worker(&self) {
        loop {
            let job = {
                let mut q = self.queue.lock();
                loop {
                    if let Some(j) = q.pop_front() {
                        break j;
                    }
                    self.idle.fetch_add(1, SeqCst);
                    q = self.cv.wait_timeout(q, 1000);
                    self.idle.fetch_sub(1, SeqCst);
                }
            };
            job();
        }
    }
}

fn search_workers() -> usize {
    if low_resource() {
        2
    } else if cfg!(target_os = "horizon") {
        6
    } else {
        12
    }
}

fn general_workers() -> usize {
    if low_resource() { 4 } else { 16 }
}

static SEARCH: Pool = Pool::new(search_workers);
static GENERAL: Pool = Pool::new(general_workers);

pub fn search(job: impl FnOnce() + Send + 'static) {
    SEARCH.spawn(job)
}

pub fn general(job: impl FnOnce() + Send + 'static) {
    GENERAL.spawn(job)
}
