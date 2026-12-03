//! String and URL helpers.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
Chrome/131.0.0.0 Safari/537.36";
pub const APP_UA: &str = "VidFox/0.1 (Nintendo Switch homebrew)";

/// FNV-1a with the basis the C++ version used (1469598103934665603, not the standard
/// 14695981039346656037). Download ids and folders depend on it, so it must not change.
pub fn fnv1a64(s: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for &c in s.as_bytes() {
        h ^= c as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

/// 16 hex digits of the FNV-1a hash (ids and ASCII folder names).
pub fn fnv1a(s: &str) -> String {
    format!("{:016x}", fnv1a64(s))
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c | 0x0b)
}

/// Trims ASCII whitespace at both ends, then U+00A0 / U+3000 at the start.
pub fn trim(s: &str) -> String {
    let b = s.as_bytes();
    let (mut start, mut end) = (0, b.len());
    while start < end && is_ws(b[start]) {
        start += 1;
    }
    while end > start && is_ws(b[end - 1]) {
        end -= 1;
    }
    let mut r = &s[start..end];
    loop {
        if let Some(x) = r.strip_prefix('\u{a0}') {
            r = x;
        } else if let Some(x) = r.strip_prefix('\u{3000}') {
            r = x;
        } else {
            break;
        }
    }
    String::from(r)
}

pub fn strip_whitespace(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\r')).collect()
}

pub fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

pub fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            out.push(c as char);
        } else {
            out.push('%');
            out.push(HEX[(c >> 4) as usize] as char);
            out.push(HEX[(c & 15) as usize] as char);
        }
    }
    out
}

fn hexval(c: u8) -> Option<u32> {
    (c as char).to_digit(16)
}

/// Percent-decoding, plus JavaScript escape() style %uXXXX.
pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hexval(b[i + 1]), hexval(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        if b[i] == b'%' && i + 5 < b.len() && (b[i + 1] == b'u' || b[i + 1] == b'U') {
            let digits = &b[i + 2..i + 6];
            if let Some(cp) = digits.iter().try_fold(0u32, |acc, &d| hexval(d).map(|v| acc * 16 + v)) {
                let ch = char::from_u32(cp).unwrap_or('\u{fffd}');
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                i += 6;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encodes spaces and non-ASCII bytes that some sites leave raw in media URLs.
pub fn url_escape_unsafe(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for &c in url.as_bytes() {
        if c <= 32 || c >= 0x7f || c == b'"' || c == b'<' || c == b'>' {
            out.push('%');
            out.push(HEX[(c >> 4) as usize] as char);
            out.push(HEX[(c & 15) as usize] as char);
        } else {
            out.push(c as char);
        }
    }
    out
}

/// scheme://host[:port]
pub fn url_origin(url: &str) -> String {
    let Some(p) = url.find("://") else { return String::new() };
    match url[p + 3..].find('/') {
        Some(e) => String::from(&url[..p + 3 + e]),
        None => String::from(url),
    }
}

pub fn url_query_param(url: &str, key: &str) -> String {
    let Some(q) = url.find('?') else { return String::new() };
    let mut qs = &url[q + 1..];
    if let Some(h) = qs.find('#') {
        qs = &qs[..h];
    }
    for kv in qs.split('&') {
        if let Some(eq) = kv.find('=') {
            if &kv[..eq] == key {
                return String::from(&kv[eq + 1..]);
            }
        }
    }
    String::new()
}

pub fn base64_decode(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut val, mut bits): (u32, i32) = (0, -8);
    for &c in input.as_bytes() {
        if c == b'=' {
            break;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        val = (val << 6) | v as u32;
        bits += 6;
        if bits >= 0 {
            out.push(((val >> bits) & 0xff) as u8);
            bits -= 8;
        }
    }
    out
}

/// File extension of a URL path (".ts"), or `def` unless it is short alphanumeric ASCII.
pub fn ext_of(url: &str, def: &str) -> String {
    let path = &url[..url.find('?').unwrap_or(url.len())];
    let slash = path.rfind('/');
    let Some(dot) = path.rfind('.') else { return String::from(def) };
    if matches!(slash, Some(s) if dot < s) {
        return String::from(def);
    }
    let ext = &path[dot..];
    if ext.len() > 6 || !ext[1..].bytes().all(|c| c.is_ascii_alphanumeric()) {
        return String::from(def);
    }
    String::from(ext)
}

/// Lines like std::getline: "\r\n" or "\n" endings, no trailing empty line.
pub fn split_lines(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if s.is_empty() || s.ends_with('\n') {
        v.pop();
    }
    v
}

/// At most `max_bytes` of `s` (whole UTF-8 characters), with "…" when cut.
pub fn clip(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return String::from(s);
    }
    let mut n = max_bytes;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    format!("{}…", &s[..n])
}
