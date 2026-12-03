//! A search across every enabled source, run on the search pool. Results arrive in
//! completion order; the UI reads them incrementally (`results_since`).

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::*};
use serde::Serialize;

use crate::engine::{self, SearchItem};
use crate::rule::{self, Rule};
use crate::sync::{Lazy, Mutex};
use crate::pool;

#[derive(Serialize, Clone, Debug)]
pub struct SourceResult {
    pub rule: String,
    pub items: Vec<SearchItem>,
    pub error: String,
}

#[derive(Default)]
struct Inner {
    keyword: String,
    results: Vec<SourceResult>,
    total: usize,
}

pub struct Session {
    inner: Mutex<Inner>,
    generation: AtomicU64,
    version: AtomicU64,
}

/// Search function used by sessions; tests replace it to run without a network.
pub type SearchFn = fn(&Rule, &str) -> Result<Vec<SearchItem>, String>;

impl Session {
    pub fn new() -> Arc<Session> {
        Arc::new(Session { inner: Mutex::new(Inner::default()), generation: AtomicU64::new(0), version: AtomicU64::new(0) })
    }

    pub fn start(self: &Arc<Self>, keyword: &str) {
        self.start_with(keyword, rule::enabled(), engine::search)
    }

    pub fn start_with(self: &Arc<Self>, keyword: &str, rules: Vec<Rule>, search: SearchFn) {
        let gen = {
            let mut inner = self.inner.lock();
            inner.keyword = String::from(keyword);
            inner.results.clear();
            inner.total = rules.len();
            self.generation.fetch_add(1, SeqCst) + 1
        };
        self.version.fetch_add(1, SeqCst);
        for r in rules {
            let me = self.clone();
            let kw = String::from(keyword);
            pool::search(move || {
                if me.generation.load(SeqCst) != gen {
                    return; // a newer search started, or the page closed
                }
                let res = search(&r, &kw);
                let (items, error) = match res {
                    Ok(items) => (items, String::new()),
                    Err(e) => (Vec::new(), e),
                };
                let mut inner = me.inner.lock();
                if me.generation.load(SeqCst) != gen {
                    return;
                }
                inner.results.push(SourceResult { rule: r.name.clone(), items, error });
                drop(inner);
                me.version.fetch_add(1, SeqCst);
            });
        }
    }

    /// Stops after the sources being searched right now; queued ones are skipped.
    pub fn cancel(&self) {
        self.generation.fetch_add(1, SeqCst);
        self.version.fetch_add(1, SeqCst);
    }

    pub fn version(&self) -> u64 {
        self.version.load(SeqCst)
    }

    pub fn keyword(&self) -> String {
        self.inner.lock().keyword.clone()
    }

    /// (finished, total)
    pub fn progress(&self) -> (usize, usize) {
        let i = self.inner.lock();
        (i.results.len(), i.total)
    }

    pub fn finished(&self) -> bool {
        let (f, t) = self.progress();
        f >= t
    }

    pub fn results_since(&self, from: usize) -> Vec<SourceResult> {
        let i = self.inner.lock();
        i.results.get(from..).map(|s| s.to_vec()).unwrap_or_default()
    }
}

// ---------- handles for the C ABI ------------------------------------------------------------

static SESSIONS: Lazy<Mutex<BTreeMap<u64, Arc<Session>>>> = Lazy::new(|| Mutex::new(BTreeMap::new()));
static NEXT_ID: AtomicU64 = AtomicU64::new(16);

/// The Search tab's session, shared across tab rebuilds: one per mode, ids 1 (动漫),
/// 2 (电影), 3 (电视剧).
pub const GLOBAL: u64 = 1;
const GLOBAL_LAST: u64 = 3;

pub fn create() -> u64 {
    let id = NEXT_ID.fetch_add(1, SeqCst);
    SESSIONS.lock().insert(id, Session::new());
    id
}

pub fn get(id: u64) -> Option<Arc<Session>> {
    let mut map = SESSIONS.lock();
    if (GLOBAL..=GLOBAL_LAST).contains(&id) {
        return Some(map.entry(id).or_insert_with(Session::new).clone());
    }
    map.get(&id).cloned()
}

pub fn free(id: u64) {
    if let Some(s) = SESSIONS.lock().remove(&id) {
        s.cancel();
    }
}
