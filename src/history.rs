//! Past uploads, kept only on this PC: history.json plus small thumbnails.
use crate::{
    config::{self, Service},
    gfx,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub service: Service,
    pub link: String,
    #[serde(default)]
    pub delete: String,
    pub when: u64,
    /// When the upload goes away: by the service itself, or because Hookshot will delete it.
    #[serde(default)]
    pub until: Option<u64>,
    pub w: u32,
    pub h: u32,
    pub size: u64,
    #[serde(default)]
    pub app: String,
    /// Fingerprint of the image, to reuse the link when the same picture is uploaded again.
    #[serde(default)]
    pub print: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
pub fn fingerprint(data: &[u8]) -> u64 {
    let h = data.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    h ^ (data.len() as u64).rotate_left(32)
}

thread_local!(static LIST: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) });

fn file() -> PathBuf {
    config::dir().join("history.json")
}
pub fn thumb_path(id: u64) -> PathBuf {
    config::dir().join("thumbs").join(format!("{id}.png"))
}

fn with<T>(f: impl FnOnce(&mut Vec<Entry>) -> T) -> T {
    LIST.with(|l| {
        let mut l = l.borrow_mut();
        let list = l.get_or_insert_with(|| {
            let Ok(text) = std::fs::read_to_string(file()) else { return vec![] };
            serde_json::from_str(&text).unwrap_or_else(|e| {
                // Delete keys live in here, so never throw the old file away.
                crate::log(&format!("history.json is not valid, starting a new one: {e}"));
                let _ = std::fs::copy(file(), file().with_extension("bad.json"));
                vec![]
            })
        });
        f(list)
    })
}
fn save(l: &[Entry]) {
    let json = serde_json::to_string(l).unwrap_or_default();
    if let Err(e) = config::write_atomic(&file(), json.as_bytes()) {
        crate::log(&format!("could not save history: {e}"));
    }
}

/// Newest first.
pub fn list() -> Vec<Entry> {
    with(|l| l.clone())
}

/// Add an upload. The oldest ones over the limit go.
pub fn add(e: Entry, image: &[u8], max: usize, thumb: bool) {
    if thumb && let Ok(png) = gfx::decode(image, 256).and_then(|(p, _)| gfx::encode_png(&p)) {
        let p = thumb_path(e.id);
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, png);
    }
    let dropped = with(|l| {
        l.insert(0, e);
        // Entries still waiting to be auto-deleted stay, or their delete key would be lost.
        let mut n = 0;
        let mut out = vec![];
        l.retain(|e| {
            n += 1;
            let keep = n <= max || (e.until.is_some() && !e.delete.is_empty());
            if !keep {
                out.push(e.id);
            }
            keep
        });
        save(l);
        out
    });
    for id in dropped {
        let _ = std::fs::remove_file(thumb_path(id));
    }
}
pub fn remove(id: u64) {
    with(|l| {
        l.retain(|e| e.id != id);
        save(l);
    });
    let _ = std::fs::remove_file(thumb_path(id));
}
/// Empty the list, except for uploads Hookshot still has to delete online.
pub fn clear() {
    let waiting = |e: &Entry| e.until.is_some() && !e.delete.is_empty();
    for e in list().iter().filter(|e| !waiting(e)) {
        let _ = std::fs::remove_file(thumb_path(e.id));
    }
    with(|l| {
        l.retain(waiting);
        save(l);
    });
}
pub fn same_image(print: u64, s: Service) -> Option<Entry> {
    // Leave a margin so nobody gets a link that dies a minute later.
    let soon = now() + 600;
    with(|l| l.iter().find(|e| e.print == print && e.service == s && e.until.is_none_or(|u| u > soon)).cloned())
}
/// Change when an upload goes away.
pub fn set_until(id: u64, until: Option<u64>) {
    with(|l| {
        if let Some(e) = l.iter_mut().find(|e| e.id == id) {
            e.until = until;
            save(l);
        }
    });
}
/// Seconds until something has to be deleted.
pub fn next_due() -> Option<u64> {
    let t = now();
    with(|l| l.iter().filter_map(|e| e.until).filter(|u| *u > t).map(|u| u - t).min())
}
/// Uploads whose time is up.
pub fn due() -> Vec<Entry> {
    let t = now();
    with(|l| l.iter().filter(|e| e.until.is_some_and(|u| u <= t)).cloned().collect())
}

pub fn ago(when: u64) -> String {
    let s = now().saturating_sub(when);
    let n = |v: u64, w: &str| if v == 1 { format!("1 {w} ago") } else { format!("{v} {w}s ago") };
    match s {
        0..60 => "Just now".into(),
        60..3600 => n(s / 60, "minute"),
        3600..86_400 => n(s / 3600, "hour"),
        _ => n(s / 86_400, "day"),
    }
}
pub fn left(until: u64) -> String {
    let s = until.saturating_sub(now());
    match s {
        0 => "expired".into(),
        1..3600 => format!("{} min left", s.div_ceil(60)),
        3600..172_800 => format!("{} h left", s.div_ceil(3600)),
        _ => format!("{} days left", s / 86_400),
    }
}
pub fn bytes(n: u64) -> String {
    match n {
        0..1_000_000 => format!("{} KB", n.div_ceil(1024)),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}
