//! Rule check: does a source get as far as a downloadable video? For every supported rule:
//! search test titles (up to 3 found), take the episode list, resolve episode 1 and download the
//! start of the video (`download::probe_source`) on each line (线路), timing it. When all are
//! done the fastest `KEEP` working sources are enabled and the rest disabled; the speeds rank
//! the sources, and lines that failed are blocked (`rule::Lines`).
//!
//! A source not carrying the test titles proves nothing, so the titles come in tiers: fixed
//! long-running ones, this season's most watched (Bangumi calendar), words common in titles
//! (any result will do for a playback test) and, for 采集站, the latest updates (no keyword).
//! Sources still without a result get a second round with the titles other sources played.
//! Whatever stays "unknown" keeps its enabled state and last speed: only "fail" disables.
//! Sources whose site is gone (`site_gone`) go on the blacklist (`rule::blacklist_add`) and
//! are skipped by later checks until the user clears it.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use serde::Serialize;

use crate::download;
use crate::engine::{self, SearchItem};
use crate::host::{self, info, JoinHandle};
use crate::rule::{self, Rule};
use crate::sync::{Lazy, Mutex};

/// Long-running, widely carried titles, tried in order until one is found.
const KEYWORDS: &[&str] = &["海贼王", "间谍过家家", "葬送的芙莉莲", "鬼灭之刃", "进击的巨人"];
const MOVIE_KEYWORDS: &[&str] = &["流浪地球", "让子弹飞", "哪吒之魔童闹海", "肖申克的救赎", "盗梦空间"];
const TV_KEYWORDS: &[&str] = &["繁花", "庆余年", "狂飙", "甄嬛传", "琅琊榜"];
/// Words in many anime titles: the playback test needs a result, not a particular one.
const COMMON_WORDS: &[&str] = &["第二季", "少女", "世界", "物语"];

fn keywords(rule: &Rule) -> &'static [&'static str] {
    match (rule.is_vod(), rule.media) {
        (false, _) => KEYWORDS,
        (true, crate::vod::TV) => TV_KEYWORDS,
        _ => MOVIE_KEYWORDS,
    }
}

/// This season's most watched anime (Bangumi calendar), looked up once per check.
static HOT: Lazy<Mutex<Vec<String>>> = Lazy::new(|| Mutex::new(Vec::new()));

/// The `n` titles of the Bangumi calendar most people are watching (Chinese names first).
pub fn hot_titles(calendar_json: &str, n: usize) -> Vec<String> {
    let Ok(serde_json::Value::Array(days)) = serde_json::from_str::<serde_json::Value>(calendar_json) else { return Vec::new() };
    let mut all: Vec<(i64, String)> = Vec::new();
    for d in &days {
        for it in d.get("items").and_then(|x| x.as_array()).into_iter().flatten() {
            let cn = it.get("name_cn").and_then(|x| x.as_str()).unwrap_or("");
            let name = if cn.is_empty() { it.get("name").and_then(|x| x.as_str()).unwrap_or("") } else { cn };
            let doing = it.get("collection").and_then(|c| c.get("doing")).and_then(|x| x.as_i64()).unwrap_or(0);
            if !name.is_empty() {
                all.push((doing, name.to_string()));
            }
        }
    }
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().map(|(_, n)| n).take(n).collect()
}

/// Search terms for a source, in order, without repeats.
fn candidates(rule: &Rule, extra: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |k: &str| {
        if !k.is_empty() && !out.iter().any(|x| x == k) {
            out.push(k.to_string());
        }
    };
    keywords(rule).iter().for_each(|k| add(k));
    extra.iter().for_each(|k| add(k));
    if !rule.is_vod() {
        HOT.lock().iter().for_each(|k| add(k));
        COMMON_WORDS.iter().for_each(|k| add(k));
    }
    out
}

/// Sources left enabled after a check.
pub const KEEP: usize = 10;

/// Lines of a source tried in a check.
const MAX_LINES: usize = 6;

/// Results whose title was found but did not play before a source counts as broken.
const MAX_FOUND: usize = 3;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Outcome {
    pub name: String,
    /// "ok", "fail", or "unknown" (nothing found to test: says nothing either way)
    pub status: String,
    /// last stage reached: 搜索 / 剧集 / 视频地址 / 下载
    pub stage: String,
    pub detail: String,
    /// download speed in bytes/s (0 unless "ok"): the fastest line
    pub speed: u64,
    /// every line of the title that passed ("ok" only); failed ones get blocked
    pub lines: Vec<rule::LineCheck>,
    /// the title that played ("ok" only): a test title for the sources that found nothing
    #[serde(skip)]
    pub title: String,
}

struct State {
    running: bool,
    total: usize,
    results: Vec<Outcome>,
    thread: Option<JoinHandle>,
    applied: Option<(usize, usize)>,
    /// blacklisted sources left out of this check
    skipped: usize,
}

static ST: Lazy<Mutex<State>> =
    Lazy::new(|| Mutex::new(State { running: false, total: 0, results: Vec::new(), thread: None, applied: None, skipped: 0 }));
static CANCEL: AtomicBool = AtomicBool::new(false);

fn outcome(rule: &Rule, status: &str, stage: &str, detail: String) -> Outcome {
    Outcome { name: rule.name.clone(), status: status.to_string(), stage: stage.to_string(), detail, ..Default::default() }
}

/// Checks one rule (blocking, a few requests) with every tier of test titles.
pub fn check_rule(rule: &Rule) -> Outcome {
    check_with(rule, candidates(rule, &[]), rule.is_vod())
}

/// Checks one rule with the given search terms; `browse`: also the latest updates (采集站).
fn check_with(rule: &Rule, terms: Vec<String>, browse: bool) -> Outcome {
    let mut last: Option<Outcome> = None;
    let mut searched_ok = false;
    let mut found = 0;
    for kw in &terms {
        if CANCEL.load(SeqCst) {
            return outcome(rule, "unknown", "搜索", "已取消".to_string());
        }
        let items = match engine::search(rule, kw) {
            Ok(items) => items,
            Err(e) if e == "没有结果" || e == "只有其他分类的结果" => Vec::new(),
            // The site answered earlier searches: this one is rate limiting, not a broken source.
            Err(e) if searched_ok => {
                info!("check: {} stops searching at {kw}: {e}", rule.name);
                break;
            }
            Err(e) => return outcome(rule, "fail", "搜索", e),
        };
        searched_ok = true;
        if let Some(o) = try_items(rule, kw, &items, &mut last) {
            return o;
        }
        // Found but not downloadable: sources mix CDNs per title (some region-blocked), so
        // give a few other titles a chance before calling the source broken.
        if !items.is_empty() {
            found += 1;
            if found >= MAX_FOUND {
                break;
            }
        }
    }
    if browse && found < MAX_FOUND && !CANCEL.load(SeqCst) {
        match crate::vod::latest(rule) {
            Ok(items) => {
                searched_ok = true;
                if let Some(o) = try_items(rule, "最新更新", &items, &mut last) {
                    return o;
                }
            }
            Err(e) if !searched_ok => return outcome(rule, "fail", "搜索", e),
            Err(_) => {}
        }
    }
    last.unwrap_or_else(|| {
        let why = if !searched_ok {
            "没有搜索"
        } else if rule.is_vod() {
            "测试用的片子和最新更新都没有结果，接口可能已失效"
        } else {
            "测试番剧和常见词都搜不到，搜索规则可能已失效"
        };
        outcome(rule, "unknown", "搜索", why.to_string())
    })
}

/// Tries the first two results (a title can match a movie or a special without episodes):
/// the episode list, then episode 1 of every line. Some(outcome) when one line downloads;
/// failures go to `last`.
fn try_items(rule: &Rule, kw: &str, items: &[SearchItem], last: &mut Option<Outcome>) -> Option<Outcome> {
    for item in items.iter().take(2) {
        let roads = match engine::chapters(rule, &item.src) {
            Ok(r) => r,
            Err(e) => {
                *last = Some(outcome(rule, "fail", "剧集", e));
                continue;
            }
        };
        let keys = rule::line_keys(&roads.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
        let lines: Vec<(String, String)> = roads
            .iter()
            .zip(&keys)
            .filter_map(|(r, k)| r.urls.first().map(|u| (k.clone(), u.clone())))
            .take(MAX_LINES)
            .collect();
        if lines.is_empty() {
            *last = Some(outcome(rule, "fail", "剧集", "没有剧集".to_string()));
            continue;
        }
        // Lines (线路) often sit on different CDNs: each is tried, the source passes when
        // one works, and the ones that fail get blocked when the check is applied.
        let mut checked: Vec<rule::LineCheck> = Vec::new();
        let mut best: Option<(u64, String)> = None;
        for (line, res) in probe_lines(rule, lines) {
            match res {
                Ok((d, speed)) => {
                    checked.push(rule::LineCheck { name: line.clone(), ok: true, detail: d.clone() });
                    if best.as_ref().map_or(true, |(s, _)| speed > *s) {
                        best = Some((speed, alloc::format!("{kw} · {line}：{d}")));
                    }
                }
                Err((stage, e)) => {
                    checked.push(rule::LineCheck { name: line.clone(), ok: false, detail: alloc::format!("{stage}：{e}") });
                    *last = Some(outcome(rule, "fail", stage, e));
                }
            }
        }
        if let Some((speed, detail)) = best {
            let mut o = outcome(rule, "ok", "下载", detail);
            o.speed = speed.max(1);
            o.lines = checked;
            o.title = item.name.clone();
            return Some(o);
        }
    }
    None
}

type LineResult = Result<(String, u64), (&'static str, String)>;

/// Resolves and probes episode 1 of each line, `line_threads()` at a time; results in order.
fn probe_lines(rule: &Rule, lines: Vec<(String, String)>) -> Vec<(String, LineResult)> {
    let n = lines.len();
    let slots: Arc<Mutex<Vec<Option<LineResult>>>> = Arc::new(Mutex::new((0..n).map(|_| None).collect()));
    let lines = Arc::new(lines);
    {
        let (rule, lines, slots) = (rule.clone(), lines.clone(), slots.clone());
        par_each(n, line_threads(), move |i| {
            let res = engine::resolve(&rule, &lines[i].1)
                .map_err(|e| ("视频地址", e))
                .and_then(|src| download::probe_source(&src).map_err(|e| ("下载", e)));
            slots.lock()[i] = Some(res);
        });
    }
    let slots = slots.lock();
    lines.iter().zip(slots.iter()).filter_map(|((l, _), r)| r.clone().map(|r| (l.clone(), r))).collect()
}

/// Runs `f(0..n)` on `threads` workers and waits; stops handing out work once cancelled.
fn par_each<F: Fn(usize) + Send + Sync + 'static>(n: usize, threads: usize, f: F) {
    let f = Arc::new(f);
    let next = Arc::new(AtomicUsize::new(0));
    let workers: Vec<JoinHandle> = (0..threads.clamp(1, n.max(1)))
        .map(|_| {
            let (f, next) = (f.clone(), next.clone());
            host::spawn(256 * 1024, move || loop {
                let i = next.fetch_add(1, SeqCst);
                if i >= n || CANCEL.load(SeqCst) {
                    return;
                }
                f(i);
            })
        })
        .collect();
    for w in workers {
        w.join();
    }
}

/// Lines of one source probed at once.
fn line_threads() -> usize {
    if crate::pool::low_resource() { 1 } else { 3 }
}

/// Sources checked at once (each also probes `line_threads()` lines at once).
pub fn source_threads() -> usize {
    if crate::pool::low_resource() {
        2
    } else if cfg!(target_os = "horizon") {
        6
    } else {
        8
    }
}

/// Checks every supported rule in the background (`threads` at a time). False if a check
/// is already running.
pub fn start(threads: usize) -> bool {
    let mut st = ST.lock();
    if st.running {
        return false;
    }
    if let Some(t) = st.thread.take() {
        t.join(); // the previous run has finished
    }
    let supported: Vec<Rule> = rule::all().into_iter().filter(|r| r.supported()).collect();
    let n = supported.len();
    let rules: Vec<Rule> = supported.into_iter().filter(|r| !rule::is_blacklisted(r)).collect();
    st.skipped = n - rules.len();
    st.running = true;
    st.total = rules.len();
    st.results.clear();
    st.applied = None;
    CANCEL.store(false, SeqCst);
    let threads = threads.clamp(1, 16).min(rules.len().max(1));
    st.thread = Some(host::spawn(64 * 1024, move || run(rules, threads)));
    true
}

fn run(rules: Vec<Rule>, threads: usize) {
    info!("check: {} rules, {} at a time", rules.len(), threads);
    if rules.iter().any(|r| !r.is_vod()) {
        let (text, err) = crate::bangumi::calendar();
        let hot = hot_titles(&text, 3);
        info!("check: this season's titles {:?}{}", hot, if err.is_empty() { String::new() } else { alloc::format!(" ({err})") });
        *HOT.lock() = hot;
    }
    let rules = Arc::new(rules);
    {
        let rules = rules.clone();
        par_each(rules.len(), threads, move |i| {
            let o = check_rule(&rules[i]);
            info!("check: {} {} {} {}", o.name, o.status, o.stage, o.detail);
            ST.lock().results.push(o);
        });
    }
    second_round(&rules, threads);
    let mut st = ST.lock();
    if !CANCEL.load(SeqCst) {
        for o in st.results.iter_mut().filter(|o| site_gone(o)) {
            if let Some(r) = rules.iter().find(|r| r.name == o.name) {
                rule::blacklist_add(r, &o.detail);
                o.detail += "（已加入失效黑名单）";
            }
        }
        st.applied = Some(apply(&st.results));
    }
    st.running = false;
    let ok = st.results.iter().filter(|o| o.status == "ok").count();
    let unknown = st.results.iter().filter(|o| o.status == "unknown").count();
    info!("check: done, {ok}/{} downloadable, {unknown} unknown, applied {:?}", st.results.len(), st.applied);
}

/// Sources that found none of the test titles try the titles other sources of the same kind
/// played in this check.
fn second_round(rules: &Arc<Vec<Rule>>, threads: usize) {
    if CANCEL.load(SeqCst) {
        return;
    }
    let (todo, played): (Vec<usize>, Vec<(String, bool)>) = {
        let st = ST.lock();
        let kind = |name: &str| rules.iter().find(|r| r.name == name).map(|r| r.is_vod());
        let played = st.results.iter().filter(|o| o.status == "ok" && !o.title.is_empty()).filter_map(|o| kind(&o.name).map(|k| (o.title.clone(), k))).collect();
        let todo = st
            .results
            .iter()
            .filter(|o| o.status == "unknown" && o.detail != "没有搜索")
            .filter_map(|o| rules.iter().position(|r| r.name == o.name))
            .collect();
        (todo, played)
    };
    if todo.is_empty() || played.is_empty() {
        return;
    }
    info!("check: second round, {} sources with {} played titles", todo.len(), played.len());
    let rules = rules.clone();
    let todo = Arc::new(todo);
    let played = Arc::new(played);
    let n = todo.len();
    par_each(n, threads, move |j| {
        let r = &rules[todo[j]];
        let mut terms: Vec<String> = Vec::new();
        for (t, vod) in played.iter() {
            if *vod == r.is_vod() && !terms.contains(t) && !keywords(r).contains(&t.as_str()) {
                terms.push(t.clone());
            }
        }
        terms.truncate(4);
        if terms.is_empty() {
            return;
        }
        let o = check_with(r, terms, false);
        info!("check: {} (round 2) {} {} {}", o.name, o.status, o.stage, o.detail);
        if o.status != "unknown" {
            let mut st = ST.lock();
            if let Some(slot) = st.results.iter_mut().find(|x| x.name == o.name) {
                *slot = o;
            }
        }
    });
}

/// The site itself is gone, not just unreachable right now: the domain does not resolve, it is
/// parked or for sale, or the search page is 404 / 410. Refused connections, timeouts, TLS
/// resets, 403 / 429 and browser checks are left out: they come and go, and some are a site
/// blocking one country or rate limiting.
pub fn site_gone(o: &Outcome) -> bool {
    o.status == "fail"
        && o.stage == "搜索"
        && ["Could not resolve host", "域名已失效", "HTTP 404", "HTTP 410"].iter().any(|m| o.detail.contains(m))
}

pub fn cancel() {
    CANCEL.store(true, SeqCst);
}

/// {running, total, done, results: [Outcome], applied: {enabled, disabled} | null}, results
/// fastest first, then failed, then unknown.
pub fn status() -> serde_json::Value {
    let st = ST.lock();
    let mut results = st.results.clone();
    sort_results(&mut results);
    let applied = st.applied.map(|(on, off)| serde_json::json!({ "enabled": on, "disabled": off }));
    serde_json::json!({ "running": st.running, "total": st.total, "done": st.results.len(), "results": results, "applied": applied, "skipped": st.skipped })
}

fn sort_results(r: &mut [Outcome]) {
    let class = |o: &Outcome| match o.status.as_str() {
        "ok" => 0,
        "fail" => 1,
        _ => 2,
    };
    r.sort_by(|a, b| class(a).cmp(&class(b)).then(b.speed.cmp(&a.speed)).then_with(|| a.name.cmp(&b.name)));
}

/// Saves the speeds (they rank the sources), enables the `KEEP` fastest working sources and
/// disables the failed and slower ones. "unknown" sources keep their state and last speed.
/// Returns (enabled, disabled).
pub fn apply(results: &[Outcome]) -> (usize, usize) {
    let speeds: BTreeMap<String, u64> = results
        .iter()
        .filter_map(|o| if o.status == "unknown" { rule::speed(&o.name).map(|s| (o.name.clone(), s)) } else { Some((o.name.clone(), o.speed)) })
        .collect();
    rule::set_speeds(speeds);
    // Working sources: the lines that failed are hidden from episode lists.
    for o in results.iter().filter(|o| o.status == "ok" && !o.lines.is_empty()) {
        rule::set_checked_lines(&o.name, o.lines.clone());
    }
    let plan = keep_plan(results);
    for (name, keep) in &plan {
        rule::set_enabled(name, *keep);
    }
    let on = plan.iter().filter(|(_, k)| *k).count();
    (on, plan.len() - on)
}

/// (rule, stays enabled) fastest first: the `KEEP` fastest working sources stay on, failed
/// ones go off; "unknown" ones are left out (unchanged).
pub fn keep_plan(results: &[Outcome]) -> Vec<(String, bool)> {
    let mut sorted: Vec<Outcome> = results.iter().filter(|o| o.status != "unknown").cloned().collect();
    sort_results(&mut sorted);
    sorted.into_iter().enumerate().map(|(i, o)| (o.name, o.status == "ok" && i < KEEP)).collect()
}
