//! What the browser remembers: bookmarks, history, site settings and the open tabs with their
//! groups. One small JSON file each, replaced whole, so a crash never leaves half a file.
//!
//! A private window gets a store without a folder: it reads nothing and can write nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const HISTORY_MAX: usize = 5000;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Page {
    pub url: String,
    pub title: String,
    /// Seconds since 1970.
    pub at: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Allow,
    Block,
}

/// Settings for one site, keyed by [`crate::shields::site`].
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Site {
    /// Ad and tracker blocking switched off here.
    pub unshielded: bool,
    /// Opens in Servo.
    pub servo: bool,
    /// Always in WebView2 (true) or first in the reading engine (false), whatever else is known.
    /// Set to true where the user signs in, because only WebView2 keeps cookies.
    pub full: Option<bool>,
    /// Permission name to the user's answer. A missing name means "ask".
    pub permissions: BTreeMap<String, Choice>,
    /// Parts of the page the user has hidden, as CSS selectors.
    pub hidden: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Group {
    pub id: u32,
    pub name: String,
    /// Index into the palette of group colours.
    pub color: u8,
    pub collapsed: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub group: Option<u32>,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SavedTab>,
    pub groups: Vec<Group>,
    pub active: usize,
    pub vertical: bool,
    /// Less memory for more processor work: see `edge::LIGHT`.
    pub saver: bool,
    /// AI agents may use the browser.
    pub agents: bool,
    /// The side panel is open.
    pub panel: bool,
    /// Name of the search engine, from `keys::SEARCHES`. Empty for the default.
    pub search: String,
    /// The reading engine is switched off.
    pub no_reading: bool,
}

/// Where a tab goes when its group changes, so every group stays in one piece. `rest` holds the
/// groups of the other tabs, `at` is where the tab was among them.
pub fn slot(rest: &[Option<u32>], at: usize, old: Option<u32>, new: Option<u32>) -> usize {
    let beside = new.or(old);
    if beside.is_none() {
        return at;
    }
    rest.iter().rposition(|g| *g == beside).map_or(at, |p| p + 1)
}

#[derive(Default)]
pub struct Store {
    dir: Option<PathBuf>,
    pub bookmarks: Vec<Page>,
    /// Oldest first.
    pub history: Vec<Page>,
    pub sites: BTreeMap<String, Site>,
    pub session: Session,
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        Self {
            bookmarks: read(dir, "bookmarks"),
            history: read(dir, "history"),
            sites: read(dir, "sites"),
            session: read(dir, "session"),
            dir: Some(dir.into()),
        }
    }

    pub fn private() -> Self {
        Self::default()
    }

    pub fn is_private(&self) -> bool {
        self.dir.is_none()
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(dir) = &self.dir else { return Ok(()) };
        fs::create_dir_all(dir)?;
        write(dir, "bookmarks", &self.bookmarks)?;
        write(dir, "history", &self.history)?;
        write(dir, "sites", &self.sites)?;
        write(dir, "session", &self.session)
    }

    pub fn visit(&mut self, url: &str, title: &str, at: u64) {
        if self.is_private() || !url.starts_with("http") {
            return;
        }
        // Each page once, at its latest visit.
        self.history.retain(|p| p.url != url);
        self.history.push(Page { url: url.into(), title: title.into(), at });
        if self.history.len() > HISTORY_MAX {
            self.history.drain(..self.history.len() - HISTORY_MAX);
        }
    }

    /// Adds or removes the bookmark; true when the page is bookmarked now.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str, at: u64) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|p| p.url != url);
        if self.bookmarks.len() < before {
            return false;
        }
        self.bookmarks.push(Page { url: url.into(), title: title.into(), at });
        true
    }

    /// Suggestions for the address field: bookmarks, then recent pages.
    pub fn suggest(&self, typed: &str, max: usize) -> Vec<&Page> {
        let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<&Page> = Vec::new();
        for p in self.bookmarks.iter().chain(self.history.iter().rev()) {
            let text = format!("{} {}", p.url, p.title).to_lowercase();
            if words.iter().all(|w| text.contains(w)) && !out.iter().any(|o| o.url == p.url) {
                out.push(p);
                if out.len() == max {
                    break;
                }
            }
        }
        out
    }
}

/// A missing file is an empty list. A damaged one is kept aside, never overwritten.
fn read<T: DeserializeOwned + Default>(dir: &Path, name: &str) -> T {
    let path = dir.join(format!("{name}.json"));
    let Ok(data) = fs::read(&path) else { return T::default() };
    serde_json::from_slice(&data).unwrap_or_else(|_| {
        let _ = fs::rename(&path, dir.join(format!("{name}.damaged.json")));
        T::default()
    })
}

fn write<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, serde_json::to_vec(value)?)?;
    fs::rename(&tmp, dir.join(format!("{name}.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_stay_together() {
        let g = Some(1);
        assert_eq!(slot(&[None, g, None, None], 3, None, g), 2);
        assert_eq!(slot(&[None, g, g, None], 1, g, None), 3);
        assert_eq!(slot(&[None, None], 1, g, None), 1);
        assert_eq!(slot(&[None, None], 1, None, g), 1);
    }

    #[test]
    fn private_store_records_nothing() {
        let mut s = Store::private();
        s.visit("https://a.com/", "A", 1);
        assert!(s.history.is_empty() && s.is_private());
        s.save().unwrap();
    }

    #[test]
    fn saves_loads_and_sets_damage_aside() {
        let dir = std::env::temp_dir().join(format!("pane-store-{}", std::process::id()));
        let mut s = Store::open(&dir);
        s.visit("https://a.com/", "Alpha", 1);
        s.visit("https://b.com/", "Beta", 2);
        s.visit("https://a.com/", "Alpha", 3);
        assert!(s.toggle_bookmark("https://b.com/", "Beta", 4));
        s.sites.entry("a.com".into()).or_default().permissions.insert("camera".into(), Choice::Block);
        s.save().unwrap();
        fs::write(dir.join("bookmarks.json"), "{oops").unwrap();
        let r = Store::open(&dir);
        assert_eq!(r.history.iter().map(|p| p.at).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(r.sites["a.com"].permissions["camera"], Choice::Block);
        assert!(r.bookmarks.is_empty() && dir.join("bookmarks.damaged.json").exists());
        assert_eq!(r.suggest("alp", 5).len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
