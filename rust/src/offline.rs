//! Offline copies for favourites: adding one (and every start) saves its info page
//! (Bangumi / Douban), cover and the episode list of its source, so the page opens and the
//! downloaded episodes play without network. The fetchers keep their own disk caches; this
//! only makes sure they have run.


use crate::bangumi;
use crate::douban;
use crate::engine;
use crate::pool;
use crate::rule;
use crate::stores::{self, Favorite};

/// Saves what the page of `f` needs (in the background).
pub fn keep(f: &Favorite) {
    let f = f.clone();
    pool::general(move || keep_now(&f));
}

/// Every favourite, one by one (at start; the caches fall back to the old copy when offline).
pub fn keep_favorites() {
    pool::general(|| {
        for f in stores::favorites_list() {
            keep_now(&f);
        }
    });
}

fn keep_now(f: &Favorite) {
    let s = if f.media == 0 { bangumi::subject(f.bangumi_id, &f.name) } else { douban::subject(f.bangumi_id, &f.name) };
    for cover in [&f.cover, &s.cover] {
        if !cover.is_empty() {
            let _ = bangumi::image(cover);
        }
    }
    // The source: the favourite's own, else the one the page last used.
    let (mut rule_name, mut url) = (f.rule_name.clone(), f.detail_url.clone());
    if rule_name.is_empty() || url.is_empty() {
        let rec = stores::anime_get(&f.name);
        rule_name = rec.rule_name;
        url = rec.detail_url;
    }
    if rule_name.is_empty() || url.is_empty() {
        return; // no source picked yet: cached when the page first finds one
    }
    if let Some(r) = rule::find(&rule_name) {
        // Fresh counts feed the 更新 mark (an offline copy repeats the last count: no change).
        if let Ok(roads) = engine::chapters_cached(&r, &url) {
            stores::episodes_observed(f.media, &f.name, &rule_name, &url, engine::episode_count(&roads));
        }
    }
}

/// Favourites of `media` with watch history and episodes after the last watched one:
/// (name, how many unwatched). Gone once the newest episode is watched.
pub fn unwatched(media: u8) -> alloc::vec::Vec<(alloc::string::String, u32)> {
    stores::episode_candidates(media)
        .into_iter()
        .filter_map(|(name, c, h)| {
            let left = episodes_after(&c, &h);
            (left > 0).then_some((name, left))
        })
        .collect()
}

/// Episodes after the watched one. The history index is not reliable (an offline playlist
/// holds only the downloads, so its position is not the episode's), so: the episode URL in the
/// saved list, else the number in its name ("第08集"), else the index.
fn episodes_after(c: &stores::EpisodeCount, h: &stores::HistoryEntry) -> u32 {
    if let Some(roads) = engine::saved_chapters(&c.rule, &c.detail) {
        for road in &roads {
            if let Some(i) = road.urls.iter().position(|u| *u == h.episode_url) {
                return (road.urls.len() - i - 1) as u32;
            }
        }
    }
    let watched = crate::page::episode_number(&h.episode_name)
        .filter(|&n| n > 0 && n <= c.latest)
        .unwrap_or(h.episode_index.max(0) as u32 + 1);
    c.latest.saturating_sub(watched)
}
