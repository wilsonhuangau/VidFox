//! Finds ads spliced into HLS episodes so the player and the downloader can leave them out.
//!
//! Pirate CDNs insert ads as short blocks between #EXT-X-DISCONTINUITY tags. They come from
//! another encoder and another folder, so a block is an ad when it is short and differs from
//! the episode in one of:
//! - its URLs: another host / folder / file-name pattern, an ad-like path, or segments that
//!   appear more than once (the same ad inserted several times);
//! - the video itself (first segment probed): resolution, frame rate or codec / PID layout.
//!
//! Bitrate is reported but not used: an anime's OP easily runs at 4x the bitrate of a quiet
//! scene (seen on real episodes).
//!
//! A short block that matches the episode in everything is kept. Without discontinuities only
//! short runs from another host or folder count. Episodes under 4 minutes are never touched.

use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};

use crate::engine::is_ad_url;
use crate::util::lower;

/// What the detector needs to know about a segment.
pub struct Meta<'a> {
    pub uri: &'a str,
    pub dur: f64,
    pub disc: bool, // #EXT-X-DISCONTINUITY before it
}

/// What probing one segment found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub ts: Option<TsInfo>,
    pub bitrate: f64, // bits/s from size and EXTINF
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TsInfo {
    pub streams: Vec<(u8, u16)>, // (stream_type, PID) from the PMT, sorted
    pub width: u32,              // 0 when no SPS was found
    pub height: u32,
    pub frame_ticks: u32, // typical video frame distance in 90 kHz ticks (0: unknown)
    pub profile_level: (u8, u8), // video codec profile / level from the SPS (0: unknown)
    pub audio_rate: u32,         // AAC sample rate from the first ADTS header (0: unknown)
}

pub struct Verdict {
    pub ad: Vec<bool>,
    pub reasons: Vec<String>, // one line per removed block, for the log
    pub removed_secs: f64,
    pub blocks: usize,
}

const MIN_EPISODE: f64 = 240.0;
const MAX_BLOCK: f64 = 150.0;
const MAX_PROBES: usize = 8;
const MAX_TOTAL_PROBES: usize = 16;

/// (host, folder, file-name pattern). Digit runs collapse; long mixed letter/digit names (hashes)
/// become their length, so `seg12.ts` ~ `seg345.ts` and `a8Fk2…` ~ `Zq01x…`.
fn shape(uri: &str) -> (String, String, String) {
    let u = &uri[..uri.find(['?', '#']).unwrap_or(uri.len())];
    let rest = u.find("://").map(|i| &u[i + 3..]).unwrap_or(u);
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let slash = path.rfind('/').unwrap_or(0);
    let (dir, file) = (&path[..slash], &path[slash + 1..]);
    let (stem, ext) = match file.rfind('.') {
        Some(i) => (&file[..i], &file[i..]),
        None => (file, ""),
    };
    let letters = stem.chars().any(|c| c.is_ascii_alphabetic());
    let digits = stem.chars().any(|c| c.is_ascii_digit());
    let tpl = if stem.len() >= 8 && letters && digits && stem.chars().all(|c| c.is_ascii_alphanumeric()) {
        format!("~{}{}", stem.len(), ext)
    } else {
        let mut t = String::new();
        for c in file.chars() {
            if c.is_ascii_digit() {
                if !t.ends_with('#') {
                    t.push('#');
                }
            } else {
                t.push(c);
            }
        }
        t
    };
    // Folders: digit runs collapse too (date / bitrate folders differ between parts of one CDN).
    let mut d = String::new();
    for c in dir.chars() {
        if c.is_ascii_digit() {
            if !d.ends_with('#') {
                d.push('#');
            }
        } else {
            d.push(c);
        }
    }
    (lower(host), d, tpl)
}

/// The value with the largest total duration.
fn heaviest<T: PartialEq + Clone>(items: impl Iterator<Item = (T, f64)>) -> Option<T> {
    let mut acc: Vec<(T, f64)> = Vec::new();
    for (k, d) in items {
        match acc.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 += d,
            None => acc.push((k, d)),
        }
    }
    acc.into_iter().fold(None, |best: Option<(T, f64)>, e| match best {
        Some(b) if b.1 >= e.1 => Some(b),
        _ => Some(e),
    }).map(|(k, _)| k)
}

fn dur_of(segs: &[Meta], r: &core::ops::Range<usize>) -> f64 {
    segs[r.clone()].iter().map(|s| s.dur.max(0.0)).sum()
}

/// How a probed block differs from the episode, or None when it looks the same.
fn differs(main: &[Probe], p: &Probe) -> Option<String> {
    let main_ts = main.iter().find_map(|m| m.ts.as_ref());
    if let (Some(m), Some(t)) = (main_ts, p.ts.as_ref()) {
        if m.width > 0 && t.width > 0 && (m.width, m.height) != (t.width, t.height) {
            return Some(format!("分辨率 {}x{}，正片 {}x{}", t.width, t.height, m.width, m.height));
        }
        if m.frame_ticks > 0 && t.frame_ticks > 0 && m.frame_ticks.abs_diff(t.frame_ticks) * 100 > m.frame_ticks * 3 {
            return Some(format!("帧率 {:.2}，正片 {:.2}", 90000.0 / t.frame_ticks as f64, 90000.0 / m.frame_ticks as f64));
        }
        if m.audio_rate > 0 && t.audio_rate > 0 && m.audio_rate != t.audio_rate {
            return Some(format!("音频采样率 {}，正片 {}", t.audio_rate, m.audio_rate));
        }
        if m.profile_level.1 > 0 && t.profile_level.1 > 0 && m.profile_level != t.profile_level {
            return Some(format!("编码档次/级别 {:?}，正片 {:?}", t.profile_level, m.profile_level));
        }
        if !m.streams.is_empty() && !t.streams.is_empty() && m.streams != t.streams {
            return Some(format!("流结构 {:?}，正片 {:?}", t.streams, m.streams));
        }
    }
    None
}

/// Marks ad segments. `probe` fetches the given segments (in parallel) and returns one result
/// per index, None where fetching failed.
pub fn detect(segs: &[Meta], probe: &dyn Fn(&[usize]) -> Vec<Option<Probe>>) -> Verdict {
    let n = segs.len();
    let mut v = Verdict { ad: vec![false; n], reasons: Vec::new(), removed_secs: 0.0, blocks: 0 };
    let total: f64 = segs.iter().map(|s| s.dur.max(0.0)).sum();
    if n < 4 || total < MIN_EPISODE {
        return v;
    }
    let shapes: Vec<_> = segs.iter().map(|s| shape(s.uri)).collect();
    // Episode segments never repeat; an ad inserted several times does.
    let path = |u: &str| String::from(&u[..u.find(['?', '#']).unwrap_or(u.len())]);
    let paths: Vec<String> = segs.iter().map(|s| path(s.uri)).collect();
    let mut sorted: Vec<&String> = paths.iter().collect();
    sorted.sort();
    let repeated: Vec<bool> = paths
        .iter()
        .map(|p| {
            let i = sorted.partition_point(|x| *x < p);
            sorted.get(i + 1) == Some(&p)
        })
        .collect();
    let Some(main_shape) = heaviest(shapes.iter().cloned().zip(segs.iter().map(|s| s.dur))) else { return v };
    let short = |d: f64| d <= MAX_BLOCK && d <= total * 0.25;

    // Blocks between discontinuities.
    let mut blocks: Vec<core::ops::Range<usize>> = Vec::new();
    let mut start = 0;
    for i in 1..n {
        if segs[i].disc {
            blocks.push(start..i);
            start = i;
        }
    }
    blocks.push(start..n);

    let mut to_probe: Vec<usize> = Vec::new(); // block numbers
    if blocks.len() >= 2 {
        for (b, r) in blocks.iter().enumerate() {
            let d = dur_of(segs, r);
            if !short(d) {
                continue;
            }
            let ad_urls = segs[r.clone()].iter().filter(|s| is_ad_url(s.uri)).count();
            let bshape = heaviest(r.clone().map(|i| (shapes[i].clone(), segs[i].dur))).unwrap();
            let reps = r.clone().filter(|&i| repeated[i]).count();
            let why = if ad_urls * 2 > r.len() {
                Some(String::from("广告地址"))
            } else if reps * 2 > r.len() {
                Some(String::from("片段在列表里重复出现"))
            } else if bshape.0 != main_shape.0 || bshape.1 != main_shape.1 {
                Some(format!("地址不同：{}{}", bshape.0, bshape.1))
            } else if bshape.2 != main_shape.2 {
                Some(format!("文件名格式不同：{}，正片 {}", bshape.2, main_shape.2))
            } else {
                None
            };
            match why {
                Some(w) => mark(&mut v, segs, r.clone(), &w),
                None => to_probe.push(b),
            }
        }
    }

    // Same URLs as the episode: compare the video itself.
    if !to_probe.is_empty() {
        // Some CDNs put a discontinuity every few segments, so there can be dozens of
        // candidates: probe first the ones whose segment lengths differ most from the episode's
        // (an ad comes from another encoder with another segment length).
        let med = |mut d: Vec<f64>| {
            d.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            d.get(d.len() / 2).copied().unwrap_or(0.0)
        };
        let main_med = med(segs.iter().map(|s| s.dur).collect());
        let off = |b: usize| {
            let m = med(segs[blocks[b].clone()].iter().map(|s| s.dur).collect());
            let d = m - main_med;
            if d < 0.0 { -d } else { d }
        };
        to_probe.sort_by(|&a, &b| off(b).partial_cmp(&off(a)).unwrap_or(core::cmp::Ordering::Equal).then(a.cmp(&b)));
        let candidates = to_probe.clone();
        let mut batch: Vec<usize> = candidates.iter().copied().take(MAX_PROBES).collect();
        let mut probed: Vec<usize> = Vec::new();
        // Reference: three segments spread over the episode (not first in a block, not already
        // marked); the ones that agree with another one describe the episode.
        let mut ref_idx: Vec<usize> = Vec::new();
        for f in [3usize, 5, 7] {
            let mut i = n * f / 10;
            while i < n && (v.ad[i] || segs[i].disc) {
                i += 1;
            }
            if i < n && !ref_idx.contains(&i) {
                ref_idx.push(i);
            }
        }
        let mut main: Vec<Probe> = Vec::new();
        let mut first = true;
        while !batch.is_empty() {
            let mut idx: Vec<usize> = if first { ref_idx.clone() } else { Vec::new() };
            let refs = idx.len();
            idx.extend(batch.iter().map(|&b| blocks[b].start));
            let got = probe(&idx);
            if first {
                let r: Vec<Probe> = got[..refs].iter().flatten().cloned().collect();
                main = r
                    .iter()
                    .enumerate()
                    .filter(|(k, p)| r.len() == 1 || r.iter().enumerate().any(|(j, q)| j != *k && differs(&[q.clone()], p).is_none()))
                    .map(|(_, p)| p.clone())
                    .collect();
                first = false;
            }
            if main.is_empty() {
                break;
            }
            let mut found = Vec::new();
            for (k, &b) in batch.iter().enumerate() {
                probed.push(b);
                if let Some(Some(p)) = got.get(refs + k) {
                    if let Some(w) = differs(&main, p) {
                        mark(&mut v, segs, blocks[b].clone(), &w);
                        found.push(b);
                    }
                }
            }
            // An ad often spans several blocks: check the short neighbours of the ones found.
            batch = candidates
                .iter()
                .copied()
                .filter(|c| !probed.contains(c) && found.iter().any(|&f| f + 1 == *c || *c + 1 == f))
                .take(MAX_TOTAL_PROBES.saturating_sub(probed.len()))
                .collect();
        }
    }

    // Repeated segments without discontinuities around them.
    let mut i = 0;
    while i < n {
        if v.ad[i] || !repeated[i] {
            i += 1;
            continue;
        }
        let s = i;
        while i < n && !v.ad[i] && repeated[i] {
            i += 1;
        }
        let d = dur_of(segs, &(s..i));
        if d <= 60.0 && d <= total * 0.1 {
            mark(&mut v, segs, s..i, "片段在列表里重复出现");
        }
    }

    // Short runs from another host / folder, with or without discontinuities.
    let mut i = 0;
    while i < n {
        if v.ad[i] || (shapes[i].0 == main_shape.0 && shapes[i].1 == main_shape.1) {
            i += 1;
            continue;
        }
        let s = i;
        while i < n && !v.ad[i] && shapes[i].0 == shapes[s].0 && shapes[i].1 == shapes[s].1 {
            i += 1;
        }
        let d = dur_of(segs, &(s..i));
        if d <= 60.0 && d <= total * 0.1 {
            mark(&mut v, segs, s..i, &format!("地址不同：{}{}", shapes[s].0, shapes[s].1));
        }
    }

    // Never cut a large part of an episode: something is off, keep everything.
    if v.removed_secs > total * 0.3 {
        v.reasons.push(format!("判定 {:.0} 秒为广告，超过三成，不跳过", v.removed_secs));
        v.ad = vec![false; n];
        v.removed_secs = 0.0;
        v.blocks = 0;
    }
    v
}

fn mark(v: &mut Verdict, segs: &[Meta], r: core::ops::Range<usize>, why: &str) {
    let d = dur_of(segs, &r);
    v.reasons.push(format!("分片 {}-{}（{:.1} 秒）：{}", r.start + 1, r.end, d, why));
    for i in r {
        v.ad[i] = true;
    }
    v.removed_secs += d;
    v.blocks += 1;
}

// ---------- MPEG-TS probing --------------------------------------------------------------------

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let b = *self.d.get(self.pos / 8)?;
        let v = (b >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(v as u32)
    }
    fn bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.pos += n;
        (self.pos <= self.d.len() * 8).then_some(())
    }
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1 + self.bits(zeros)? as u64) as u32)
    }
    fn se(&mut self) -> Option<i32> {
        let k = self.ue()? as i64;
        Some(if k % 2 == 1 { ((k + 1) / 2) as i32 } else { -(k / 2) as i32 })
    }
}

/// NAL payload without emulation-prevention bytes.
fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// Width and height from an H.264 SPS (NAL header included).
pub fn h264_sps_size(nal: &[u8]) -> Option<(u32, u32, u8, u8)> {
    let d = unescape(nal.get(1..)?);
    let mut r = Bits { d: &d, pos: 0 };
    let profile = r.bits(8)?;
    r.skip(8)?;
    let level = r.bits(8)? as u8;
    r.ue()?;
    let mut chroma = 1;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma = r.ue()?;
        if chroma == 3 {
            r.skip(1)?;
        }
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
        if r.bit()? == 1 {
            for i in 0..if chroma != 3 { 8 } else { 12 } {
                if r.bit()? == 1 {
                    let size = if i < 6 { 16 } else { 64 };
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..size {
                        if next != 0 {
                            next = (last + r.se()? + 256) % 256;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.skip(1)?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()?.min(255) {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?;
    r.skip(1)?;
    let w = r.ue()? + 1;
    let h = r.ue()? + 1;
    let frame_mbs_only = r.bit()?;
    if frame_mbs_only == 0 {
        r.skip(1)?;
    }
    r.skip(1)?;
    let (mut cl, mut cr, mut ct, mut cb) = (0, 0, 0, 0);
    if r.bit()? == 1 {
        cl = r.ue()?;
        cr = r.ue()?;
        ct = r.ue()?;
        cb = r.ue()?;
    }
    let (cx, cy) = match chroma {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let cy = cy * (2 - frame_mbs_only);
    let width = (w * 16).checked_sub(cx * (cl + cr))?;
    let height = ((2 - frame_mbs_only) * h * 16).checked_sub(cy * (ct + cb))?;
    Some((width, height, profile as u8, level))
}

/// Width and height from an HEVC SPS (2-byte NAL header included).
pub fn hevc_sps_size(nal: &[u8]) -> Option<(u32, u32, u8, u8)> {
    let d = unescape(nal.get(2..)?);
    let mut r = Bits { d: &d, pos: 0 };
    r.skip(4)?;
    let sub = r.bits(3)? as usize;
    r.skip(1)?;
    r.skip(3)?;
    let profile = r.bits(5)? as u8;
    r.skip(80)?; // compatibility / constraint flags
    let level = r.bits(8)? as u8;
    let mut flags = [(0, 0); 8];
    for f in flags.iter_mut().take(sub) {
        *f = (r.bit()?, r.bit()?);
    }
    if sub > 0 {
        r.skip(2 * (8 - sub))?;
    }
    for &(p, l) in flags.iter().take(sub) {
        r.skip(88 * p as usize + 8 * l as usize)?;
    }
    r.ue()?;
    let chroma = r.ue()?;
    if chroma == 3 {
        r.skip(1)?;
    }
    let w = r.ue()?;
    let h = r.ue()?;
    if r.bit()? == 1 {
        let (sx, sy) = match chroma {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let (l, rr, t, b) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
        return Some((w.checked_sub(sx * (l + rr))?, h.checked_sub(sy * (t + b))?, profile, level));
    }
    Some((w, h, profile, level))
}

/// Streams and video size of a TS segment (decrypted, from its first packet).
pub fn probe_ts(data: &[u8]) -> Option<TsInfo> {
    let start = crate::ts::find_start(data)?;
    let mut pmt_pid: Option<u16> = None;
    let mut streams: Vec<(u8, u16)> = Vec::new();
    let mut video: Option<(u8, u16)> = None;
    let mut es: Vec<u8> = Vec::new();
    let mut info = TsInfo::default();
    let mut stamps: Vec<i64> = Vec::new();
    let mut sps_done = false;
    let mut audio: Option<u16> = None;
    for p in data[start..].chunks_exact(crate::ts::PACKET) {
        if p[0] != 0x47 {
            continue;
        }
        let pid = (((p[1] & 0x1F) as u16) << 8) | p[2] as u16;
        let pusi = p[1] & 0x40 != 0;
        let afc = (p[3] >> 4) & 3;
        let mut off = 4;
        if afc & 2 != 0 {
            off = 5 + p[4] as usize;
        }
        if afc & 1 == 0 || off >= p.len() {
            continue;
        }
        let pay = &p[off..];
        if (pid == 0 || Some(pid) == pmt_pid) && pusi && streams.is_empty() {
            let ptr = pay[0] as usize;
            let Some(sec) = pay.get(1 + ptr..) else { continue };
            if sec.len() < 8 {
                continue;
            }
            let len = ((((sec[1] & 0x0F) as usize) << 8) | sec[2] as usize).min(sec.len().saturating_sub(3));
            let body = &sec[..3 + len];
            if pid == 0 && sec[0] == 0 {
                let mut i = 8;
                while i + 4 <= body.len().saturating_sub(4) {
                    let prog = ((body[i] as u16) << 8) | body[i + 1] as u16;
                    if prog != 0 {
                        pmt_pid = Some((((body[i + 2] & 0x1F) as u16) << 8) | body[i + 3] as u16);
                        break;
                    }
                    i += 4;
                }
            } else if sec[0] == 2 && body.len() >= 12 {
                let pil = (((body[10] & 0x0F) as usize) << 8) | body[11] as usize;
                let mut i = 12 + pil;
                while i + 5 <= body.len().saturating_sub(4) {
                    let st = body[i];
                    let epid = (((body[i + 1] & 0x1F) as u16) << 8) | body[i + 2] as u16;
                    let eil = (((body[i + 3] & 0x0F) as usize) << 8) | body[i + 4] as usize;
                    streams.push((st, epid));
                    if video.is_none() && matches!(st, 0x1B | 0x24) {
                        video = Some((st, epid));
                    }
                    if audio.is_none() && st == 0x0F {
                        audio = Some(epid);
                    }
                    i += 5 + eil;
                }
                streams.sort();
                info.streams = streams.clone();
            }
            continue;
        }
        let is_pes = pusi && pay.len() > 9 && pay[..3] == [0, 0, 1];
        // AAC: sample rate from the ADTS header at the start of the first audio PES.
        if Some(pid) == audio && is_pes && info.audio_rate == 0 {
            let a = pay.get(9 + pay[8] as usize..).unwrap_or(&[]);
            if a.len() >= 3 && a[0] == 0xFF && a[1] & 0xF0 == 0xF0 {
                const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
                info.audio_rate = RATES.get(((a[2] >> 2) & 0x0F) as usize).copied().unwrap_or(0);
            }
            continue;
        }
        // Video: the PMT's, or without a PMT any PES with a video stream id.
        let is_video = match video {
            Some((_, vpid)) => pid == vpid,
            None => is_pes && (0xE0..=0xEF).contains(&pay[3]),
        };
        if !is_video {
            continue;
        }
        if is_pes && stamps.len() < 64 {
            let flags = pay[7] >> 6;
            if flags & 2 != 0 && pay.len() >= 14 {
                // DTS when present (decode order counts up evenly), else PTS.
                let at = if flags == 3 && pay.len() >= 19 { 14 } else { 9 };
                let b = &pay[at..at + 5];
                stamps.push(
                    (((b[0] as i64 >> 1) & 7) << 30) | ((b[1] as i64) << 22) | ((b[2] as i64 >> 1) << 15) | ((b[3] as i64) << 7) | (b[4] as i64 >> 1),
                );
            }
        }
        if !sps_done && es.len() < 256 * 1024 {
            if is_pes {
                let hl = 9 + pay[8] as usize;
                es.extend_from_slice(pay.get(hl..).unwrap_or(&[]));
            } else if !es.is_empty() {
                es.extend_from_slice(pay);
            }
            if let Some(size) = find_sps(&es, video.map(|v| v.0).unwrap_or(0x1B)) {
                info.width = size.0;
                info.height = size.1;
                info.profile_level = (size.2, size.3);
                sps_done = true;
                es = Vec::new();
            }
        }
        if sps_done && stamps.len() >= 64 && (audio.is_none() || info.audio_rate > 0) {
            break;
        }
    }
    // Median distance between consecutive frames.
    let mut d: Vec<i64> = stamps.windows(2).map(|w| w[1] - w[0]).filter(|&x| x > 0 && x < 90_000).collect();
    if d.len() >= 3 {
        d.sort();
        info.frame_ticks = d[d.len() / 2] as u32;
    }
    (!info.streams.is_empty() || info.width > 0 || info.frame_ticks > 0).then_some(info)
}

/// Looks for a complete SPS in an Annex-B elementary stream.
fn find_sps(es: &[u8], stream_type: u8) -> Option<(u32, u32, u8, u8)> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= es.len() {
        if es[i] == 0 && es[i + 1] == 0 && es[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    for (k, &s) in starts.iter().enumerate() {
        let Some(&h) = es.get(s) else { continue };
        let is_sps = if stream_type == 0x24 { (h >> 1) & 0x3F == 33 } else { h & 0x1F == 7 };
        if !is_sps {
            continue;
        }
        // Only a NAL followed by another start code is known to be complete.
        let end = starts.get(k + 1)?.saturating_sub(3);
        let nal = &es[s..end.max(s)];
        return if stream_type == 0x24 { hevc_sps_size(nal) } else { h264_sps_size(nal) };
    }
    None
}
