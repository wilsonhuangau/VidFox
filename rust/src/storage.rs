//! Data folder and file helpers.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::host;
use crate::sync::Lazy;

static DATA_ROOT: Lazy<String> = Lazy::new(|| {
    let root = match host::getenv("VIDFOX_HOME") {
        Some(r) => r,
        None => default_root(),
    };
    let _ = make_dirs(&root);
    root
});

#[cfg(target_os = "horizon")]
fn default_root() -> String {
    String::from("sdmc:/switch/VidFox")
}

#[cfg(target_os = "vita")]
fn default_root() -> String {
    String::from("ux0:data/VidFox")
}

#[cfg(not(any(target_os = "horizon", target_os = "vita")))]
fn default_root() -> String {
    format!("{}/.vidfox", host::getenv("HOME").unwrap_or_else(|| String::from(".")))
}

/// sdmc:/switch/VidFox on Switch, ux0:data/VidFox on PS Vita, ~/.vidfox on desktop (override: VIDFOX_HOME).
pub fn data_root() -> &'static str {
    &DATA_ROOT
}

pub fn data_path(rel: &str) -> String {
    format!("{}/{}", data_root(), rel)
}

pub fn read_file(path: &str) -> Option<Vec<u8>> {
    let mut f = host::File::open(path, "rb")?;
    let mut out = Vec::new();
    f.read_to_end(&mut out);
    Some(out)
}

pub fn read_string(path: &str) -> Option<String> {
    read_file(path).map(|b| String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// Atomic write through a temp file.
pub fn write_file(path: &str, data: &[u8]) -> bool {
    let tmp = format!("{path}.tmp");
    let Some(mut f) = host::File::open(&tmp, "wb") else { return false };
    if !f.write_all(data) || !f.close() {
        host::unlink(&tmp);
        return false;
    }
    // rename() replaces the old file atomically where the filesystem allows it; only when it
    // refuses (FAT on the Switch) is the old file removed first.
    if host::rename(&tmp, path) {
        return true;
    }
    host::unlink(path);
    host::rename(&tmp, path)
}

/// Creates every missing folder of `path`. Err holds the errno of the last failed mkdir.
pub fn make_dirs(path: &str) -> Result<(), i32> {
    if path.is_empty() {
        return Err(2);
    }
    // Keep a "sdmc:/" style prefix intact.
    let start = path.find(":/").map(|c| c + 2).unwrap_or(0);
    let mut last_err = 0;
    let b = path.as_bytes();
    for i in start..=b.len() {
        if i == b.len() || b[i] == b'/' {
            let cur = &path[..i];
            if !cur.is_empty() && cur != "/" && cur.len() > start {
                let e = host::mkdir(cur);
                if e != 0 && e != 17 /* EEXIST */ {
                    last_err = e;
                }
            }
        }
    }
    match host::stat(path) {
        Some(st) if st.is_dir => Ok(()),
        _ => Err(if last_err != 0 { last_err } else { host::errno() }),
    }
}

pub fn file_exists(path: &str) -> bool {
    host::stat(path).is_some()
}

pub fn file_size(path: &str) -> i64 {
    host::stat(path).map(|s| s.size).unwrap_or(-1)
}

pub fn remove_tree(path: &str) -> bool {
    let Some(st) = host::stat(path) else { return true };
    if st.is_dir {
        if let Some(entries) = host::list_dir(path) {
            for (name, _) in entries {
                remove_tree(&format!("{path}/{name}"));
            }
        }
        return host::rmdir(path);
    }
    host::unlink(path)
}

pub fn sanitize_file_name(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 32 { '_' } else { c })
        .collect();
    while out.ends_with(' ') || out.ends_with('.') {
        out.pop();
    }
    if out.len() > 120 {
        let mut cut = 120;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    if out.is_empty() { String::from("untitled") } else { out }
}
