//! MPEG-TS timestamp repair for joined HLS segments.
//!
//! HLS streams often reset their clocks at #EXT-X-DISCONTINUITY (inserted ads, spliced
//! parts). Played as one file, the timestamps then jump backwards, so the player cannot
//! work out the duration (it grows while playing) and seeking misbehaves. The fixer rewrites
//! PTS/DTS (PES headers) and PCR (adaptation fields) in place so every PID keeps counting
//! forward. Only header bytes change; the stream is otherwise untouched.

use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

pub const PACKET: usize = 188;
const WRAP: i64 = 1 << 33; // PTS/DTS/PCR base are 33-bit, 90 kHz
const FORWARD_LIMIT: i64 = 10 * 90_000; // so is a jump forward of more than 10 s

/// Per-PID clock state. Serialized with download tasks so a resumed download continues
/// with the same offsets.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clock {
    pub pid: u16,
    pub offset: i64,   // added to raw values (90 kHz)
    pub last_out: i64, // last value written (unwrapped)
    pub step: i64,     // typical distance between consecutive values
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fixer {
    pub clocks: Vec<Clock>,
    #[serde(skip)]
    pub resets: u32,
}

/// Offset of the first MPEG-TS packet. Some sites prepend a fake image header to each segment.
pub fn find_start(data: &[u8]) -> Option<usize> {
    let limit = data.len().min(65536);
    (0..limit).find(|&o| {
        data[o] == 0x47
            && (o + PACKET >= data.len() || data[o + PACKET] == 0x47)
            && (o + 2 * PACKET >= data.len() || data[o + 2 * PACKET] == 0x47)
    })
}

fn read_ts(b: &[u8]) -> i64 {
    (((b[0] as i64 >> 1) & 0x07) << 30)
        | ((b[1] as i64) << 22)
        | (((b[2] as i64) >> 1) << 15)
        | ((b[3] as i64) << 7)
        | ((b[4] as i64) >> 1)
}

fn write_ts(b: &mut [u8], v: i64) {
    let v = v.rem_euclid(WRAP);
    b[0] = (b[0] & 0xF0) | (((v >> 30) as u8 & 0x07) << 1) | 1;
    b[1] = (v >> 22) as u8;
    b[2] = ((((v >> 15) & 0x7F) as u8) << 1) | 1;
    b[3] = (v >> 7) as u8;
    b[4] = (((v & 0x7F) as u8) << 1) | 1;
}

fn read_pcr(b: &[u8]) -> i64 {
    ((b[0] as i64) << 25) | ((b[1] as i64) << 17) | ((b[2] as i64) << 9) | ((b[3] as i64) << 1) | ((b[4] as i64) >> 7)
}

fn write_pcr(b: &mut [u8], v: i64) {
    let v = v.rem_euclid(WRAP);
    b[0] = (v >> 25) as u8;
    b[1] = (v >> 17) as u8;
    b[2] = (v >> 9) as u8;
    b[3] = (v >> 1) as u8;
    b[4] = (b[4] & 0x7F) | (((v & 1) as u8) << 7);
}

impl Fixer {
    fn clock(&mut self, pid: u16) -> &mut Clock {
        let i = match self.clocks.iter().position(|c| c.pid == pid) {
            Some(i) => i,
            None => {
                self.clocks.push(Clock { pid, offset: 0, last_out: i64::MIN, step: 0 });
                self.clocks.len() - 1
            }
        };
        &mut self.clocks[i]
    }

    /// Maps a raw 33-bit value of one clock (key: the PID for PTS, PID | 0x8000 for PCR) to a
    /// continuous one, starting a new offset on a reset.
    fn map(&mut self, key: u16, raw: i64) -> i64 {
        let mut reset = false;
        let c = self.clock(key);
        if c.last_out == i64::MIN {
            c.last_out = raw;
            return raw;
        }
        // Unwrap: choose the candidate closest to the previous output.
        let base = raw + c.offset;
        let mut out = base + (c.last_out - base + WRAP / 2).div_euclid(WRAP) * WRAP;
        let diff = out - c.last_out;
        // DTS, audio PTS and PCR only count up within a stream, so any step back is a reset.
        if diff < 0 || diff > FORWARD_LIMIT {
            let step = if c.step > 0 && c.step < 90_000 { c.step } else { 3_600 };
            let target = c.last_out + step;
            c.offset += target - out;
            out = target;
            reset = true;
        } else if diff > 0 {
            c.step = if c.step == 0 { diff } else { (c.step * 7 + diff) / 8 };
        }
        if out > c.last_out {
            c.last_out = out;
        }
        if reset {
            self.resets += 1;
        }
        out
    }

    /// Rewrites the timestamps of whole TS packets in `data` (a multiple of 188 bytes).
    pub fn fix(&mut self, data: &mut [u8]) {
        for p in data.chunks_exact_mut(PACKET) {
            if p[0] != 0x47 {
                continue;
            }
            let pid = (((p[1] & 0x1F) as u16) << 8) | p[2] as u16;
            let pusi = p[1] & 0x40 != 0;
            let afc = (p[3] >> 4) & 3;
            let mut payload = 4;
            if afc & 2 != 0 {
                let len = p[4] as usize;
                if len > 0 && len >= 7 && p[5] & 0x10 != 0 {
                    // PCR: its own clock, keyed apart from the PID's PES timestamps.
                    let raw = read_pcr(&p[6..11]);
                    let out = self.map(pid | 0x8000, raw);
                    write_pcr(&mut p[6..11], out);
                }
                payload = 5 + len;
            }
            if afc & 1 == 0 || !pusi || payload + 14 > PACKET {
                continue;
            }
            let pes = &mut p[payload..];
            if pes[0] != 0 || pes[1] != 0 || pes[2] != 1 {
                continue;
            }
            let sid = pes[3];
            if matches!(sid, 0xBC | 0xBE | 0xBF | 0xF0 | 0xF1 | 0xF2 | 0xF8 | 0xFF) || pes[6] & 0xC0 != 0x80 {
                continue;
            }
            let flags = pes[7] >> 6;
            if flags & 2 == 0 {
                continue;
            }
            // The clock follows DTS (decode order, always increasing) when present; PTS of
            // reordered video frames goes back and forth. Both move by the same shift.
            let pts_raw = read_ts(&pes[9..14]);
            let has_dts = flags == 3 && payload + 19 <= PACKET;
            let clock_raw = if has_dts { read_ts(&pes[14..19]) } else { pts_raw };
            let shift = self.map(pid, clock_raw) - clock_raw;
            write_ts(&mut pes[9..14], pts_raw + shift);
            if has_dts {
                write_ts(&mut pes[14..19], clock_raw + shift);
            }
        }
    }
}

