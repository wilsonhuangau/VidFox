//! State of one 番剧页 (anime page): Bangumi info, the parallel source search, automatic
//! source choice (known-playable first, then match quality; each auto choice is checked by
//! resolving episode 1 and replaced when it cannot play), the episode list, continue-watching
//! and this anime's downloads. The C++ page only renders `snapshot()` and forwards input.
//!
//! A search result does not mean the source plays, so every source that answers is checked in
//! the background, a few at a time (`Check`): episode list, episode 1 resolved, the first bit
//! of the video downloaded, on up to `CHECK_ITEMS` results x `CHECK_LINES` lines. Only sources
//! that passed are listed (`shown`, append-only so the UI's row indexes stay valid) and picked
//! automatically; the others are named in the fail note. A checked episode list is reused.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::*};
use serde_json::{json, Value};

use crate::bangumi::{self, Subject};
use crate::download;
use crate::engine::{self, Road, SearchItem, VideoSource};
use crate::host::info;
use crate::player::{PlayItem, PlayRequest};
use crate::pool;
use crate::rule::{self, Rule};
use crate::search::{SearchFn, Session};
use crate::storage;
use crate::stores;
use crate::sync::{Lazy, Mutex};
use crate::util::clip;

/// Network-facing functions, replaceable in tests.
#[derive(Clone, Copy)]
pub struct Backend {
    pub search: SearchFn,
    pub chapters: fn(&Rule, &str) -> Result<Vec<Road>, String>,
    pub resolve: fn(&Rule, &str) -> Result<VideoSource, String>,
    /// Downloads the start of a resolved video: (description, bytes/s).
    pub probe: fn(&VideoSource) -> Result<(String, u64), String>,
    /// True while a video plays: background checks wait.
    pub busy: fn() -> bool,
    pub find_rule: fn(&str) -> Option<Rule>,
    pub enabled: fn() -> Vec<Rule>,
    pub subject: fn(i64, &str) -> Subject,
    /// Douban subject for the 电影 / 电视剧 modes.
    pub douban: fn(i64, &str) -> Subject,
}

impl Backend {
    pub fn real() -> Backend {
        Backend {
            search: engine::search,
            chapters: engine::chapters_cached,
            resolve: engine::resolve,
            probe: download::probe_quick,
            busy: crate::player::any_open,
            find_rule: rule::find,
            enabled: rule::enabled,
            subject: bangumi::subject,
            douban: crate::douban::subject,
        }
    }
}

/// First number in an episode name ("第05集" -> 5, "EP 12 END" -> 12).
pub fn episode_number(name: &str) -> Option<u32> {
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let digits: String = name[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Where a history entry's episode is in `roads`: by its URL first (entries saved from an
/// offline playlist carry the playlist position, not the line's index), then the stored
/// road / index if that still exists.
/// The watched episode as a finished download (same title and episode URL), as a playlist of
/// that source's downloads.
fn offline_continue(h: &stores::HistoryEntry) -> Option<PlayRequest> {
    let t = download::find_done_episode(&h.title, &h.episode_url, &h.episode_name)?;
    crate::player::offline_playlist(&t.id, true).ok()
}

/// The first finished download of `title`, as a playlist of that source's downloads.
fn offline_first(title: &str) -> Option<PlayRequest> {
    let t = download::tasks().into_iter().find(|t| t.title == title && t.state == download::DONE && storage::file_exists(&t.local_file))?;
    crate::player::offline_playlist(&t.id, true).ok()
}

fn download_source_for(title: &str, rule_name: &str) -> Option<download::Task> {
    download::tasks().into_iter().find(|t| t.title == title && t.rule_name == rule_name && t.state == download::DONE)
}

/// A source this title was downloaded from (finished downloads that know their detail page).
fn download_source(title: &str) -> Option<download::Task> {
    download::tasks().into_iter().find(|t| t.title == title && t.state == download::DONE && !t.detail.is_empty() && rule::is_enabled(&t.rule_name))
}

/// What to say when the episode list could not be loaded.
fn failed_note(st: &State) -> String {
    if st.note.is_empty() { String::from("获取剧集失败，可以在上面换一个来源。") } else { st.note.clone() }
}

pub fn locate_episode(roads: &[engine::Road], h: &stores::HistoryEntry) -> Option<(usize, usize)> {
    let (r, i) = (h.road_index.max(0) as usize, h.episode_index.max(0) as usize);
    if roads.get(r).and_then(|x| x.urls.get(i)) == Some(&h.episode_url) {
        return Some((r, i));
    }
    for (ri, road) in roads.iter().enumerate() {
        if let Some(ii) = road.urls.iter().position(|u| *u == h.episode_url) {
            return Some((ri, ii));
        }
    }
    roads.get(r).filter(|x| i < x.urls.len()).map(|_| (r, i))
}

/// Index of the episode called `wanted` in another source's list: same name, else the
/// only episode with the same number.
pub fn match_episode(names: &[String], wanted: &str) -> Option<usize> {
    let w = wanted.trim();
    if let Some(i) = names.iter().position(|n| n.trim() == w) {
        return Some(i);
    }
    let num = episode_number(w)?;
    let mut hits = names.iter().enumerate().filter(|(_, n)| episode_number(n) == Some(num));
    let first = hits.next()?.0;
    if hits.next().is_some() { None } else { Some(first) }
}

/// 3 exact, 2 result contains the name, 1 name contains the result, 0 unrelated.
pub fn match_score(item: &str, name: &str) -> i32 {
    if item == name {
        3
    } else if item.contains(name) {
        2
    } else if name.contains(item) {
        1
    } else {
        0
    }
}

#[derive(Clone, Debug)]
pub struct Source {
    pub rule: String,
    pub items: Vec<SearchItem>,
    pub pick: usize,
}

/// Lines of a result tried by the background check.
const CHECK_LINES: usize = 3;
/// Results of a source tried (the best match first, then other matching ones).
const CHECK_ITEMS: usize = 2;

/// Background playback check of one source's chosen result.
#[derive(Clone, Debug)]
enum Check {
    Queued,
    Running,
    Ok(Playable),
    Fail(#[allow(dead_code)] String), // the reason also goes to `bad`, which the list shows
}

#[derive(Clone, Debug)]
struct Playable {
    url: String,
    roads: Vec<Road>,
    /// first line that played (index into `roads`)
    road: usize,
    speed: u64,
}

/// For each result URL in turn: the episode list, then episode 1 of up to `CHECK_LINES` lines,
/// until one downloads.
fn quick_check(b: &Backend, rule: &Rule, urls: &[String]) -> Result<Playable, String> {
    let mut err = String::from("没有剧集");
    for url in urls {
        let roads = match (b.chapters)(rule, url) {
            Ok(r) => rule::filter_roads(&rule.name, r),
            Err(e) => {
                err = format!("剧集：{e}");
                continue;
            }
        };
        for (ri, road) in roads.iter().enumerate().take(CHECK_LINES) {
            let Some(ep) = road.urls.first() else { continue };
            match (b.resolve)(rule, ep).and_then(|src| (b.probe)(&src)) {
                Ok((_, speed)) => return Ok(Playable { url: url.clone(), roads: roads.clone(), road: ri, speed }),
                Err(e) => err = e,
            }
        }
    }
    Err(err)
}

/// Sources checked at once on a page.
fn check_threads() -> usize {
    if pool::low_resource() { 1 } else { 3 }
}

fn speed_text(bps: u64) -> String {
    if bps >= 1024 * 1024 { format!("{:.1} MB/s", bps as f64 / 1048576.0) } else { format!("{} KB/s", bps / 1024) }
}

/// Best untried source: known-playable ones first, then by match quality. With
/// `any_match == false` only results that name this anime count.
#[allow(dead_code)]
pub fn choose(sources: &[Source], bad: &BTreeMap<String, String>, current: &str, name: &str, any_match: bool) -> Option<usize> {
    choose_ex(sources, bad, current, name, any_match, false)
}

/// `title_first`: match quality outranks the source ranking (电影 / 电视剧: 采集站 carry many
/// similarly named entries, and every one of them plays).
pub fn choose_ex(sources: &[Source], bad: &BTreeMap<String, String>, current: &str, name: &str, any_match: bool, title_first: bool) -> Option<usize> {
    let mut best: Option<(i32, usize)> = None;
    for (i, s) in sources.iter().enumerate() {
        if bad.contains_key(&s.rule) || s.rule == current {
            continue;
        }
        let m = match_score(&s.items[s.pick].name, name);
        if !any_match && m == 0 {
            continue;
        }
        let rank = rule::playable_rank(&s.rule);
        let rank = if rank < 0 { 100 } else { rank };
        let key = if title_first { (3 - m) * 1000 + rank } else { rank * 10 + (3 - m) };
        if best.map_or(true, |(k, _)| key < k) {
            best = Some((key, i));
        }
    }
    best.map(|(_, i)| i)
}

fn best_pick(items: &[SearchItem], name: &str) -> usize {
    let mut pick = 0;
    for (i, it) in items.iter().enumerate() {
        if match_score(&it.name, name) > match_score(&items[pick].name, name) {
            pick = i;
        }
    }
    pick
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Roads {
    None,
    Loading,
    Ready,
    Failed,
}

#[derive(Default, Clone)]
struct Selection {
    rule: String,
    url: String,
    title: String,
    road: usize,
}

struct State {
    media: u8,
    name: String,
    cover: String,
    bangumi_id: i64,
    subject: Option<Subject>,
    keyword: String,
    search: Arc<Session>,
    search_gen: u64,
    seen_search_version: u64,
    consumed: usize,
    finish_handled: bool,
    sources: Vec<Source>,
    failed: Vec<String>,
    bad: BTreeMap<String, String>,
    verified: BTreeSet<String>,
    checks: BTreeMap<String, Check>,
    check_queue: Vec<String>,
    check_running: usize,
    check_gen: u64,
    /// sources listed, as indexes into `sources`: the ones that passed, in that order
    shown: Vec<usize>,
    /// sources whose result the user chose (X): only that result is checked
    pinned: BTreeSet<String>,
    /// the user picked a source on this page (a remembered one that fails is then kept)
    picked: bool,
    auto_mode: bool, // until the user picks a source by hand
    sel: Selection,
    roads: Vec<Road>,
    roads_state: Roads,
    roads_version: u64,
    note: String,
    load_token: u64,
    pending_play: bool,
    events: Vec<Value>,
    version: u64,
    closed: bool,
}

impl State {
    /// In auto mode with nothing usable chosen yet.
    fn needs_pick(&self) -> bool {
        self.auto_mode && (self.sel.rule.is_empty() || self.bad.contains_key(&self.sel.rule))
    }
    fn touch(&mut self) {
        self.version += 1;
    }
    fn notify(&mut self, text: String) {
        self.events.push(json!({ "type": "notify", "text": text }));
    }
    fn set_note(&mut self, note: &str) {
        // A note replaces the episode grid.
        self.roads.clear();
        self.roads_version += 1;
        if self.roads_state != Roads::Loading {
            self.roads_state = Roads::Failed;
        }
        self.note = String::from(note);
    }
}

pub struct Page {
    st: Mutex<State>,
    backend: Backend,
}

pub enum Action {
    Play(PlayRequest),
    Notify(String),
}

impl Page {
    #[allow(dead_code)]
    pub fn open(name: &str, bangumi_id: i64, cover: &str, rule: &str, url: &str, title: &str, backend: Backend) -> Arc<Page> {
        Self::open_in(0, name, bangumi_id, cover, rule, url, title, backend)
    }

    /// `media`: 0 动漫 (Bangumi info, Kazumi rules), 1 电影 / 2 电视剧 (Douban info, 采集站).
    #[allow(clippy::too_many_arguments)]
    pub fn open_in(media: u8, name: &str, bangumi_id: i64, cover: &str, rule: &str, url: &str, title: &str, backend: Backend) -> Arc<Page> {
        let mut rec = stores::anime_get(name);
        if rec.media != media {
            rec = stores::AnimeRecord::default(); // the same name in another mode
        }
        let bangumi_id = if bangumi_id != 0 { bangumi_id } else { rec.bangumi_id };
        let cover = if cover.is_empty() { rec.cover.clone() } else { String::from(cover) };
        let mut sel = Selection::default();
        let mut auto_mode = true;
        if !rule.is_empty() {
            sel = Selection { rule: rule.into(), url: url.into(), title: String::from(if title.is_empty() { name } else { title }), road: 0 };
        } else if !rec.rule_name.is_empty() && rule::is_enabled(&rec.rule_name) {
            auto_mode = false; // a source the user picked or played before
            sel = Selection { rule: rec.rule_name.clone(), url: rec.detail_url.clone(), title: rec.result_title.clone(), road: rec.road.max(0) as usize };
        } else if let Some(t) = download_source(name) {
            auto_mode = false; // the source the episodes were downloaded from works offline too
            sel = Selection { rule: t.rule_name.clone(), url: t.detail.clone(), title: String::from(name), road: 0 };
        }
        stores::anime_remember_info(name, bangumi_id, &cover, media);
        let page = Arc::new(Page {
            st: Mutex::new(State {
                media,
                name: name.into(),
                cover,
                bangumi_id,
                subject: None,
                keyword: String::new(),
                search: Session::new(),
                search_gen: 0,
                seen_search_version: u64::MAX,
                consumed: 0,
                finish_handled: false,
                sources: Vec::new(),
                failed: Vec::new(),
                bad: BTreeMap::new(),
                verified: BTreeSet::new(),
                checks: BTreeMap::new(),
                check_queue: Vec::new(),
                check_running: 0,
                check_gen: 0,
                shown: Vec::new(),
                pinned: BTreeSet::new(),
                picked: false,
                auto_mode,
                sel: Selection::default(),
                roads: Vec::new(),
                roads_state: Roads::None,
                roads_version: 1,
                note: String::new(),
                load_token: 0,
                pending_play: false,
                events: Vec::new(),
                version: 1,
                closed: false,
            }),
            backend,
        });
        {
            let mut st = page.st.lock();
            page.start_search(&mut st, name);
            if !sel.rule.is_empty() {
                st.sel = Selection { road: 0, ..sel.clone() };
                // Same rule and URL as st.sel, so the remembered line survives.
                let road = Some(sel.road);
                page.select(&mut st, &sel.rule, &sel.url, &sel.title, false, road);
            } else {
                st.note = String::from("正在搜索播放源，并逐个确认能否播放；确认能播放后自动选择。");
            }
        }
        page.load_subject();
        page
    }

    fn load_subject(self: &Arc<Self>) {
        let (id, name, media) = {
            let st = self.st.lock();
            (st.bangumi_id, st.name.clone(), st.media)
        };
        let me = self.clone();
        pool::general(move || {
            let s = if media == 0 { (me.backend.subject)(id, &name) } else { (me.backend.douban)(id, &name) };
            let mut st = me.st.lock();
            if st.closed {
                return;
            }
            if s.id != 0 {
                st.bangumi_id = s.id;
                if !s.cover.is_empty() {
                    st.cover = s.cover.clone();
                }
                stores::anime_remember_info(&st.name, s.id, &s.cover, st.media);
            }
            st.subject = Some(s);
            st.touch();
        });
    }

    pub fn close(&self) {
        let mut st = self.st.lock();
        st.closed = true;
        st.search.cancel();
    }

    pub fn search_keyword(self: &Arc<Self>, keyword: &str) {
        let mut st = self.st.lock();
        self.start_search(&mut st, keyword);
    }

    fn start_search(self: &Arc<Self>, st: &mut State, keyword: &str) {
        st.keyword = String::from(keyword);
        st.search.cancel();
        st.search = Session::new();
        st.search.start_with(keyword, (self.backend.enabled)(), self.backend.search);
        st.search_gen += 1;
        st.seen_search_version = u64::MAX;
        st.consumed = 0;
        st.finish_handled = false;
        st.sources.clear();
        st.failed.clear();
        st.checks.clear();
        st.check_queue.clear();
        st.check_gen += 1;
        st.shown.clear();
        st.pinned.clear();
        st.touch();
    }

    /// Takes in new search results; auto-picks a source while in auto mode.
    fn sync(self: &Arc<Self>, st: &mut State) {
        let v = st.search.version();
        if v == st.seen_search_version {
            return;
        }
        st.seen_search_version = v;
        let fresh = st.search.results_since(st.consumed);
        st.consumed += fresh.len();
        for r in fresh {
            if r.items.is_empty() {
                st.failed.push(r.rule);
                continue;
            }
            if st.sources.iter().any(|s| s.rule == r.rule) {
                continue;
            }
            let pick = best_pick(&r.items, &st.name);
            // 电影 / 电视剧: only an exact title is picked before every source has answered.
            let first_matches = if st.media == 0 {
                match_score(&r.items[0].name, &st.name) > 0
            } else {
                match_score(&r.items[pick].name, &st.name) == 3
            };
            let rule_name = r.rule.clone();
            st.sources.push(Source { rule: r.rule, items: r.items, pick });
            Self::enqueue_check(st, &rule_name, first_matches);
            // Auto-pick the first source whose result names this anime (also when the source
            // picked so far turned out not to play, which used to leave the page stuck).
            if st.needs_pick() && first_matches {
                self.auto_pick_next(st, false);
            }
        }
        self.pump(st);
        if !st.finish_handled && st.search.finished() {
            st.finish_handled = true;
            if st.needs_pick() {
                self.auto_pick_next(st, true);
            }
            Self::waiting_note(st);
        }
        st.touch();
    }

    fn auto_pick_next(self: &Arc<Self>, st: &mut State, any_match: bool) {
        // Only sources whose check passed.
        let mut unproven = st.bad.clone();
        for s in &st.sources {
            if !matches!(st.checks.get(&s.rule), Some(Check::Ok(p)) if p.url == s.items[s.pick].src) {
                unproven.insert(s.rule.clone(), String::new());
            }
        }
        let found = choose_ex(&st.sources, &unproven, &st.sel.rule, &st.name, any_match, st.media != 0);
        match found {
            Some(i) => {
                let s = &st.sources[i];
                let (rule, it) = (s.rule.clone(), s.items[s.pick].clone());
                let road = match st.checks.get(&rule) {
                    Some(Check::Ok(p)) if p.url == it.src => Some(p.road),
                    _ => None,
                };
                self.select(st, &rule, &it.src, &it.name, false, road);
            }
            None => {
                Self::waiting_note(st);
                st.touch();
            }
        }
    }

    /// `road`: the line to show (kept when the source does not change and it is None).
    fn select(self: &Arc<Self>, st: &mut State, rule: &str, url: &str, title: &str, user: bool, road: Option<usize>) {
        if user {
            st.auto_mode = false;
        }
        let Some(rule_obj) = (self.backend.find_rule)(rule) else {
            st.set_note(&format!("规则不存在：{rule}"));
            st.touch();
            return;
        };
        let same = rule == st.sel.rule && url == st.sel.url && matches!(st.roads_state, Roads::Loading | Roads::Ready);
        if rule != st.sel.rule || url != st.sel.url {
            st.sel.road = road.unwrap_or(0);
        } else if let Some(r) = road {
            st.sel.road = r;
        }
        st.sel.rule = rule.into();
        st.sel.url = url.into();
        st.sel.title = title.into();
        if user {
            stores::anime_remember_source(&st.name, rule, url, title);
        }
        st.touch();
        if same {
            if st.roads_state == Roads::Ready && st.sel.road >= st.roads.len() {
                st.sel.road = 0;
            }
            return;
        }
        st.roads.clear();
        st.roads_version += 1;
        st.roads_state = Roads::Loading;
        st.note = String::from("正在获取剧集列表…");
        st.load_token += 1;
        let token = st.load_token;
        let me = self.clone();
        let url = String::from(url);
        // A source that passed its check already has the episode list.
        let known = match st.checks.get(rule) {
            Some(Check::Ok(p)) if p.url == url => Some(p.roads.clone()),
            _ => None,
        };
        pool::general(move || {
            let res = match known {
                Some(roads) => Ok(roads),
                None => (me.backend.chapters)(&rule_obj, &url),
            };
            me.on_chapters(token, user, res);
        });
    }

    fn on_chapters(self: &Arc<Self>, token: u64, user: bool, res: Result<Vec<Road>, String>) {
        let mut st = self.st.lock();
        if st.closed || token != st.load_token {
            return;
        }
        match res {
            Err(e) => {
                st.roads_state = Roads::Failed;
                st.note = format!("获取剧集失败：{e}。可以在上面换一个来源。");
                let r = st.sel.rule.clone();
                st.bad.insert(r, String::from("获取剧集失败"));
                if st.auto_mode {
                    self.auto_pick_next(&mut st, true);
                }
            }
            Ok(roads) => {
                // A grown list arms the 更新 mark of a favourite (opening the page does not clear it).
                stores::episodes_observed(st.media, &st.name, &st.sel.rule, &st.sel.url, engine::episode_count(&roads));
                // Lines the source check found broken are left out (all stay if all are).
                st.roads = rule::filter_roads(&st.sel.rule, roads);
                st.roads_state = Roads::Ready;
                st.roads_version += 1;
                st.note.clear();
                if st.sel.road >= st.roads.len() {
                    st.sel.road = 0;
                }
                Self::adopt_checked_road(&mut st);
                // A source with finished downloads stays (it is also what plays offline).
                if st.auto_mode && download_source_for(&st.name, &st.sel.rule).is_none() {
                    self.verify(&mut st);
                }
                if st.pending_play {
                    st.pending_play = false;
                    match self.play_continue_locked(&mut st) {
                        Action::Play(req) => st.events.push(json!({ "type": "play", "request": req })),
                        Action::Notify(t) => st.notify(t),
                    }
                } else if user {
                    st.events.push(json!({ "type": "focusEpisodes" }));
                }
            }
        }
        st.touch();
    }

    /// Auto-picked sources are checked by resolving episode 1; failures move to the next one.
    fn verify(self: &Arc<Self>, st: &mut State) {
        let Some(road) = st.roads.get(st.sel.road) else { return };
        let Some(url) = road.urls.first().cloned() else { return };
        if st.verified.contains(&st.sel.rule) {
            stores::anime_remember_source(&st.name, &st.sel.rule, &st.sel.url, &st.sel.title);
            return;
        }
        // The background check of this result decides (and moves on when it fails).
        let url_now = st.sel.url.clone();
        if st.sources.iter().any(|s| s.rule == st.sel.rule && s.items[s.pick].src == url_now) && st.checks.contains_key(&st.sel.rule) {
            return;
        }
        let Some(rule_obj) = (self.backend.find_rule)(&st.sel.rule) else { return };
        let token = st.load_token;
        let me = self.clone();
        pool::general(move || {
            let res = (me.backend.resolve)(&rule_obj, &url);
            let mut st = me.st.lock();
            if st.closed {
                return;
            }
            let rule = rule_obj.name.clone();
            match res {
                Ok(_) => {
                    st.verified.insert(rule.clone());
                    if rule == st.sel.rule {
                        stores::anime_remember_source(&st.name, &st.sel.rule, &st.sel.url, &st.sel.title);
                    }
                }
                Err(e) => {
                    info!("verify: {rule} cannot play: {e}");
                    st.bad.insert(rule.clone(), e);
                    if token == st.load_token && st.auto_mode {
                        st.notify(format!("{rule} 无法直接播放，换下一个来源"));
                        me.auto_pick_next(&mut st, true);
                    }
                }
            }
            st.touch();
        });
    }

    /// Queues the playback check of a source's chosen result; results that name this title go
    /// ahead of the others.
    fn enqueue_check(st: &mut State, rule: &str, front: bool) {
        if st.checks.contains_key(rule) {
            return;
        }
        st.checks.insert(rule.into(), Check::Queued);
        if front {
            let at = st.check_queue.iter().position(|r| !st.sources.iter().any(|s| s.rule == *r && match_score(&s.items[s.pick].name, &st.name) > 0)).unwrap_or(st.check_queue.len());
            st.check_queue.insert(at, rule.into());
        } else {
            st.check_queue.push(rule.into());
        }
    }

    /// Starts queued checks, `check_threads()` at a time; none while a video plays (they would
    /// take its bandwidth), the next poll resumes them.
    fn pump(self: &Arc<Self>, st: &mut State) {
        if st.closed || (self.backend.busy)() {
            return;
        }
        while st.check_running < check_threads() && !st.check_queue.is_empty() {
            let rule = st.check_queue.remove(0);
            let Some(src) = st.sources.iter().find(|s| s.rule == rule) else {
                st.checks.remove(&rule);
                continue;
            };
            let mut urls = alloc::vec![src.items[src.pick].src.clone()];
            if !st.pinned.contains(&rule) {
                for it in &src.items {
                    if urls.len() < CHECK_ITEMS && !urls.contains(&it.src) && match_score(&it.name, &st.name) > 0 {
                        urls.push(it.src.clone());
                    }
                }
            }
            let Some(rule_obj) = (self.backend.find_rule)(&rule) else {
                st.checks.insert(rule, Check::Fail(String::from("规则不存在")));
                continue;
            };
            st.checks.insert(rule.clone(), Check::Running);
            st.check_running += 1;
            let (me, gen) = (self.clone(), st.check_gen);
            pool::general(move || {
                let res = quick_check(&me.backend, &rule_obj, &urls);
                me.on_check(gen, &rule, &urls, res);
            });
        }
    }

    /// Auto mode, source picked before its check finished: when the line shown was tried and
    /// failed (lines are tried in order), show the one that played.
    fn adopt_checked_road(st: &mut State) {
        let road = match st.checks.get(&st.sel.rule) {
            Some(Check::Ok(p)) if p.url == st.sel.url => p.road,
            _ => return,
        };
        if st.auto_mode && st.sel.road < road && st.roads_state == Roads::Ready && road < st.roads.len() {
            st.sel.road = road;
        }
    }

    fn on_check(self: &Arc<Self>, gen: u64, rule: &str, tried: &[String], res: Result<Playable, String>) {
        let mut st = self.st.lock();
        st.check_running = st.check_running.saturating_sub(1);
        let idx = st.sources.iter().position(|s| s.rule == rule);
        let current = gen == st.check_gen && idx.map_or(false, |i| tried.contains(&st.sources[i].items[st.sources[i].pick].src));
        let (Some(idx), true, false) = (idx, current, st.closed) else {
            self.pump(&mut st);
            return;
        };
        match res {
            Ok(p) => {
                info!("check: {rule} plays ({} · line {})", speed_text(p.speed), p.road + 1);
                // The result that played becomes the source's pick.
                if let Some(i) = st.sources[idx].items.iter().position(|it| it.src == p.url) {
                    st.sources[idx].pick = i;
                }
                if !st.shown.contains(&idx) {
                    st.shown.push(idx);
                }
                st.verified.insert(rule.into());
                st.bad.remove(rule);
                let url = p.url.clone();
                st.checks.insert(rule.into(), Check::Ok(p));
                if st.sel.rule == rule && st.sel.url == url {
                    stores::anime_remember_source(&st.name, &st.sel.rule, &st.sel.url, &st.sel.title);
                    Self::adopt_checked_road(&mut st);
                }
                if st.needs_pick() {
                    let any = st.finish_handled;
                    self.auto_pick_next(&mut st, any);
                }
            }
            Err(e) => {
                info!("check: {rule} cannot play: {e}");
                st.checks.insert(rule.into(), Check::Fail(e.clone()));
                st.bad.insert(rule.into(), e);
                // A source shown because it was remembered or chosen earlier, not on this page.
                if st.sel.rule == rule && !st.picked && download_source_for(&st.name, rule).is_none() {
                    st.auto_mode = true;
                    st.notify(format!("{rule} 无法直接播放，换下一个来源"));
                    self.auto_pick_next(&mut st, true);
                }
            }
        }
        Self::waiting_note(&mut st);
        st.touch();
        self.pump(&mut st);
    }

    /// With nothing usable chosen: says checks are still running, or that none of the sources
    /// with results plays.
    fn waiting_note(st: &mut State) {
        if !st.needs_pick() || st.roads_state == Roads::Loading {
            return;
        }
        let pending = st.checks.values().filter(|c| matches!(c, Check::Queued | Check::Running)).count();
        if pending > 0 || !st.finish_handled {
            st.set_note(&format!("正在确认哪些来源能播放（还有 {pending} 个在检测）…"));
        } else if st.sources.is_empty() {
            st.set_note("没有来源搜到这部作品。可以用「换关键词搜索」试试别名，或在「规则」里启用更多来源。");
        } else {
            st.set_note(&format!("{} 个来源搜到了结果，但都无法播放。可以用「换关键词搜索」试试别名，或在「规则」里启用更多来源。", st.sources.len()));
        }
    }

    // ---- commands --------------------------------------------------------------------------

    /// The user picked a source (and optionally another result of it, -1 = current).
    pub fn pick(self: &Arc<Self>, source: usize, item: i32) {
        let mut st = self.st.lock();
        // `source` is a row of the listed (checked) sources.
        let Some(&source) = st.shown.get(source) else { return };
        st.picked = true;
        let Some(s) = st.sources.get_mut(source) else { return };
        let mut changed = false;
        if item >= 0 && (item as usize) < s.items.len() && s.pick != item as usize {
            s.pick = item as usize;
            changed = true;
        }
        let (rule, it) = (s.rule.clone(), s.items[s.pick].clone());
        if changed {
            // Another result of the source: check that one instead.
            st.checks.remove(&rule);
            st.check_queue.retain(|r| *r != rule);
            st.pinned.insert(rule.clone());
            Self::enqueue_check(&mut st, &rule, true);
            self.pump(&mut st);
        }
        self.select(&mut st, &rule, &it.src, &it.name, true, None);
    }

    pub fn set_road(&self, road: usize) {
        let mut st = self.st.lock();
        if road < st.roads.len() {
            st.sel.road = road;
            stores::anime_remember_road(&st.name, road as i32);
            st.touch();
        }
    }

    pub fn play_continue(self: &Arc<Self>) -> Action {
        let mut st = self.st.lock();
        let a = self.play_continue_locked(&mut st);
        st.touch();
        a
    }

    fn play_continue_locked(self: &Arc<Self>, st: &mut State) -> Action {
        let history = stores::history_find_title(&st.name);
        // Offline first: a downloaded copy of the episode being watched plays right away, with
        // or without network.
        if let Some(req) = history.as_ref().and_then(offline_continue) {
            return Action::Play(req);
        }
        if let Some(h) = history {
            if h.rule_name != st.sel.rule || h.detail_url != st.sel.url {
                if (self.backend.find_rule)(&h.rule_name).is_some() {
                    st.pending_play = true;
                    let title = st.sources.iter().find(|s| s.rule == h.rule_name).map(|s| s.items[s.pick].name.clone()).unwrap_or_else(|| st.name.clone());
                    // Keep the line the episode was on (the old page lost it here).
                    self.select(st, &h.rule_name, &h.detail_url, &title, false, Some(h.road_index.max(0) as usize));
                    return Action::Notify(format!("切换到上次观看的来源：{}", h.rule_name));
                }
            } else if st.roads_state != Roads::Ready {
                if st.roads_state == Roads::Failed {
                    return Action::Notify(failed_note(st));
                }
                st.pending_play = true;
                return Action::Notify(String::from("剧集列表加载中，加载好后自动播放…"));
            } else if let Some((road, index)) = locate_episode(&st.roads, &h) {
                return Action::Play(self.playlist_locked(st, road, index));
            }
        }
        if st.roads_state != Roads::Ready {
            // Nothing watched yet and no episode list: start with the downloads.
            if let Some(req) = offline_first(&st.name) {
                return Action::Play(req);
            }
            if st.sel.rule.is_empty() {
                return Action::Notify(String::from("还在查找播放源…"));
            }
            if st.roads_state == Roads::Failed {
                return Action::Notify(failed_note(st));
            }
            st.pending_play = true;
            return Action::Notify(String::from("剧集列表加载中，加载好后自动播放…"));
        }
        let road = st.sel.road;
        Action::Play(self.playlist_locked(st, road, 0))
    }

    pub fn playlist(self: &Arc<Self>, road: usize, index: usize) -> Option<PlayRequest> {
        let mut st = self.st.lock();
        if st.roads.get(road).map_or(true, |r| index >= r.urls.len()) {
            return None;
        }
        Some(self.playlist_locked(&mut st, road, index))
    }

    fn playlist_locked(&self, st: &mut State, road: usize, index: usize) -> PlayRequest {
        let r = &st.roads[road];
        let items = r.names.iter().zip(&r.urls).map(|(n, u)| PlayItem { name: n.clone(), url: u.clone(), local: String::new() }).collect();
        stores::anime_remember_source(&st.name, &st.sel.rule, &st.sel.url, &st.sel.title);
        // Applet mode: free the sockets and memory the source search holds before playing.
        if pool::low_resource() {
            st.search.cancel();
        }
        PlayRequest { rule: st.sel.rule.clone(), title: st.name.clone(), detail_url: st.sel.url.clone(), road: road as i32, items, index: index as i32 }
    }

    /// (added, episode name)
    pub fn download(&self, index: usize) -> Option<(bool, String)> {
        let st = self.st.lock();
        let road = st.roads.get(st.sel.road)?;
        let (name, url) = (road.names.get(index)?, road.urls.get(index)?);
        Some((download::enqueue_from(&st.sel.rule, &st.sel.url, &st.name, name, url), name.clone()))
    }

    pub fn download_all(&self) -> usize {
        self.download_from(0)
    }

    /// Queues episode `index` and every later one of the current line (newest last); returns
    /// how many were newly added.
    pub fn download_from(&self, index: usize) -> usize {
        let st = self.st.lock();
        let Some(road) = st.roads.get(st.sel.road) else { return 0 };
        road.names
            .iter()
            .zip(&road.urls)
            .skip(index)
            .filter(|(n, u)| download::enqueue_from(&st.sel.rule, &st.sel.url, &st.name, n, u))
            .count()
    }

    pub fn toggle_favorite(&self) -> bool {
        let st = self.st.lock();
        stores::favorites_toggle(stores::Favorite { bangumi_id: st.bangumi_id, name: st.name.clone(), cover: st.cover.clone(), media: st.media, ..Default::default() })
    }

    // ---- views -----------------------------------------------------------------------------

    /// Download status per episode of the current line ("" when not downloaded).
    pub fn episode_status(&self) -> Vec<String> {
        let st = self.st.lock();
        let Some(road) = st.roads.get(st.sel.road) else { return Vec::new() };
        let tasks = download::tasks();
        let by_id: BTreeMap<&str, &download::Task> = tasks.iter().map(|t| (t.id.as_str(), t)).collect();
        road.urls
            .iter()
            .map(|u| match by_id.get(download::make_id(&st.sel.rule, u).as_str()) {
                Some(t) if t.state == download::DONE => String::from("✓ 已下载"),
                Some(t) => t.state_text(),
                None => String::new(),
            })
            .collect()
    }

    /// This anime's download tasks: [{id, label, status, state}].
    pub fn downloads(&self) -> Value {
        let name = self.st.lock().name.clone();
        let list: Vec<Value> = download::tasks()
            .iter()
            .filter(|t| t.title == name)
            .map(|t| {
                let status = if t.state == download::DONE && !t.merging { String::from("已下载 · A 离线播放") } else { t.state_text() };
                json!({ "id": t.id, "label": format!("{} · {}", t.episode_name, t.rule_name), "status": status, "state": t.state })
            })
            .collect();
        Value::Array(list)
    }

    /// Batch operation on this anime's downloads (see `download::batch`).
    pub fn downloads_batch(&self, op: &str) -> usize {
        let name = self.st.lock().name.clone();
        download::batch(&name, op)
    }

    /// Sources that can replace a download's source: [{index, label}] (index into `sources`).
    pub fn alt_sources(&self, task_id: &str) -> Value {
        let st = self.st.lock();
        let Some(t) = download::tasks().into_iter().find(|t| t.id == task_id) else { return Value::Array(Vec::new()) };
        let list: Vec<Value> = st
            .sources
            .iter()
            .enumerate()
            .filter(|(i, s)| st.shown.contains(i) && s.rule != t.rule_name && !s.items.is_empty())
            .map(|(i, s)| {
                let mut label = format!("{} · {}", s.rule, s.items[s.pick].name);
                if let Some(why) = st.bad.get(&s.rule) {
                    label += &format!("（{why}）");
                }
                json!({ "index": i, "label": label })
            })
            .collect();
        Value::Array(list)
    }

    /// Downloads the same episode as `task_id` from source `source` instead: fetches that
    /// source's episode list, finds the episode by name or number, queues it and drops the
    /// old task. The outcome arrives as a notify event.
    pub fn redownload(self: &Arc<Self>, task_id: &str, source: usize) {
        let st = self.st.lock();
        let Some(t) = download::tasks().into_iter().find(|t| t.id == task_id) else { return };
        let Some(s) = st.sources.get(source) else { return };
        let (rule_name, url) = (s.rule.clone(), s.items[s.pick].src.clone());
        let name = st.name.clone();
        drop(st);
        let me = self.clone();
        pool::general(move || {
            let text = (|| {
                let rule = (me.backend.find_rule)(&rule_name).ok_or_else(|| format!("规则不存在：{rule_name}"))?;
                let roads = (me.backend.chapters)(&rule, &url).map_err(|e| format!("{rule_name} 获取剧集失败：{e}"))?;
                let (road, i) = roads
                    .iter()
                    .enumerate()
                    .find_map(|(r, road)| match_episode(&road.names, &t.episode_name).map(|i| (r, i)))
                    .ok_or_else(|| format!("{rule_name} 没有「{}」", t.episode_name))?;
                let (ep_name, ep_url) = (&roads[road].names[i], &roads[road].urls[i]);
                download::enqueue_from(&rule_name, &url, &name, ep_name, ep_url);
                download::remove(&t.id);
                Ok::<String, String>(format!("改用 {rule_name} 下载：{ep_name}"))
            })()
            .unwrap_or_else(|e| e);
            let mut st = me.st.lock();
            st.notify(text);
            st.touch();
        });
    }

    /// Everything the page shows, or None when nothing changed since `known_version` and the
    /// episode list is known at `known_roads`. Pending events are handed out once.
    pub fn poll(self: &Arc<Self>, known_version: u64, known_roads: u64) -> Option<Value> {
        let mut st = self.st.lock();
        self.sync(&mut st);
        self.pump(&mut st);
        if st.version == known_version && st.events.is_empty() {
            return None;
        }
        let (done, total) = st.search.progress();
        let finished = done >= total;
        let sources: Vec<Value> = st
            .shown
            .iter()
            .filter_map(|&i| st.sources.get(i))
            .map(|s| {
                let it = &s.items[s.pick];
                let check = match st.checks.get(&s.rule) {
                    Some(Check::Ok(p)) if p.url == it.src => format!("可播放 {}", speed_text(p.speed)),
                    Some(Check::Running) => String::from("检测中…"),
                    Some(Check::Queued) => String::from("等待检测"),
                    _ => String::new(),
                };
                let check = if check.is_empty() { check } else { format!("{check} · ") };
                let mut status = match st.bad.get(&s.rule) {
                    Some(why) => format!("✗ 无法直接播放：{}", clip(why, 40)),
                    None if s.rule == st.sel.rule => format!("✓ 正在使用 · {check}{}", clip(&it.name, 60)),
                    None if check.starts_with("可播放") => format!("✓ {check}{}", clip(&it.name, 60)),
                    None => format!("{check}{}", clip(&it.name, 60)),
                };
                if s.items.len() > 1 {
                    status += &format!("（共 {} 条）", s.items.len());
                }
                let names: Vec<&str> = s.items.iter().map(|i| i.name.as_str()).collect();
                json!({ "rule": s.rule, "status": status, "pick": s.pick, "names": names })
            })
            .collect();
        // Sources left out of the list: no result, or a result that does not play.
        let mut left_out: Vec<String> = st.failed.iter().map(|r| format!("{r}（无结果）")).collect();
        for (i, s) in st.sources.iter().enumerate() {
            if !st.shown.contains(&i) {
                if let Some(Check::Fail(e)) = st.checks.get(&s.rule) {
                    left_out.push(format!("{}（{}）", s.rule, clip(e, 24)));
                }
            }
        }
        let fail_note = if left_out.is_empty() {
            String::new()
        } else {
            let head: Vec<&str> = left_out.iter().take(10).map(|s| s.as_str()).collect();
            format!("不显示（{}）：{}{}", left_out.len(), head.join("，"), if left_out.len() > 10 { "…" } else { "" })
        };
        let pending = st.checks.values().filter(|c| matches!(c, Check::Queued | Check::Running)).count();
        let continue_label = match stores::history_find_title(&st.name) {
            Some(h) => {
                let p = h.position.max(0.0) as i64;
                format!("▶ 继续 {} {:02}:{:02}", clip(&h.episode_name, 24), p / 60, p % 60)
            }
            None => String::from("▶ 开始观看"),
        };
        let fav = stores::favorites_contains(&stores::favorite_key(st.media, st.bangumi_id, &st.name, "", ""))
            || stores::favorites_contains(&stores::favorite_key(st.media, 0, &st.name, "", ""));
        let road_label = st
            .roads
            .get(st.sel.road)
            .map(|r| format!("{} · 共 {} 条线路 · A 切换", r.name, st.roads.len()))
            .unwrap_or_default();
        let mut v = json!({
            "version": st.version,
            "media": st.media,
            "keyword": st.keyword,
            "searchGen": st.search_gen,
            "sourcesSubtitle": format!("{}{}/{} · {} 个确认可播放{} · A 选择 · X 换条目",
                if finished { "已搜索 " } else { "搜索中 " }, done, total, st.shown.len(),
                if pending > 0 { format!("，{pending} 个检测中") } else { String::new() }),
            "sources": sources,
            "failNote": fail_note,
            "sel": { "rule": st.sel.rule, "url": st.sel.url, "title": st.sel.title, "road": st.sel.road },
            "episodesTitle": if st.sel.rule.is_empty() { String::from("剧集") } else { format!("剧集 · {}", st.sel.rule) },
            "episodesSubtitle": clip(&st.sel.title, 80),
            "roadsReady": st.roads_state == Roads::Ready,
            "roadsVersion": st.roads_version,
            "roadCount": st.roads.len(),
            "roadLabel": road_label,
            "note": st.note,
            "continueLabel": continue_label,
            "favorite": fav,
            "cover": st.cover,
            "events": core::mem::take(&mut st.events),
        });
        if known_roads != st.roads_version {
            v["roads"] = serde_json::to_value(&st.roads).unwrap_or(Value::Null);
        }
        if let Some(s) = &st.subject {
            v["subject"] = serde_json::to_value(s).unwrap_or(Value::Null);
        }
        Some(v)
    }

    #[cfg(test)]
    pub fn debug(&self) -> (String, Roads, usize, bool, Vec<String>) {
        let st = self.st.lock();
        (st.sel.rule.clone(), st.roads_state, st.sel.road, st.auto_mode, st.bad.keys().cloned().collect())
    }
}

impl Action {
    pub fn to_json(&self) -> Value {
        match self {
            Action::Play(r) => json!({ "action": "play", "request": r }),
            Action::Notify(t) => json!({ "action": "notify", "text": t }),
        }
    }
}

// ---------- handles -----------------------------------------------------------------------------

static PAGES: Lazy<Mutex<BTreeMap<u64, Arc<Page>>>> = Lazy::new(|| Mutex::new(BTreeMap::new()));
static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn register(p: Arc<Page>) -> u64 {
    let id = NEXT.fetch_add(1, SeqCst);
    PAGES.lock().insert(id, p);
    id
}

pub fn get(id: u64) -> Option<Arc<Page>> {
    PAGES.lock().get(&id).cloned()
}

pub fn free(id: u64) {
    let p = PAGES.lock().remove(&id);
    if let Some(p) = p {
        p.close();
    }
}
