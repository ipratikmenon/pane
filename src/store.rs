//! What the browser remembers: bookmarks, history, site settings and the open tabs with their
//! groups. One small JSON file each, replaced whole, so a crash never leaves half a file.
//!
//! A private window gets a store without a folder: it reads nothing and can write nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::de::DeserializeOwned;

use crate::tabs::{Closed, Workspace};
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

/// The longest list of pages known to need the full engine.
const UNFIT_MAX: usize = 1000;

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

/// Why a page or a site is not for the reading engine, and until when that is taken as true (Unix time).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Unfit {
    pub why: String,
    pub until: u64,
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
    /// Name of the open workspace. Empty for the first.
    pub workspace: String,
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
    /// What the reading engine handed over, by address without `#` or by site.
    pub unfit: BTreeMap<String, Unfit>,
    /// Tabs that were closed, oldest first.
    pub closed: Vec<Closed>,
    /// Those put away: the open one is the session.
    pub workspaces: Vec<Workspace>,
    pub session: Session,
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        Self {
            bookmarks: read(dir, "bookmarks"),
            history: read(dir, "history"),
            sites: read(dir, "sites"),
            unfit: read(dir, "unfit"),
            closed: read(dir, "closed"),
            workspaces: read(dir, "workspaces"),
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
        write(dir, "unfit", &self.unfit)?;
        write(dir, "closed", &self.closed)?;
        write(dir, "workspaces", &self.workspaces)?;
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

    /// Remembers that a page (for a month) or a whole site (for a week) needs the full engine. A site that
    /// only refused may let us in tomorrow.
    pub fn mark_unfit(&mut self, key: &str, why: &str, now: u64) {
        const DAY: u64 = 24 * 3600;
        if self.is_private() || key.is_empty() {
            return;
        }
        let days = if why.starts_with("the site refused") { 1 } else if key.contains("://") { 30 } else { 7 };
        self.unfit.insert(key.into(), Unfit { why: why.into(), until: now + days * DAY });
        self.unfit.retain(|_, u| u.until > now);
        while self.unfit.len() > UNFIT_MAX {
            let Some(k) = self.unfit.iter().min_by_key(|x| x.1.until).map(|x| x.0.clone()) else { break };
            self.unfit.remove(&k);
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
    fn what_needs_the_full_engine_is_kept_for_a_while() {
        let dir = std::env::temp_dir().join(format!("pane-unfit-{}", std::process::id()));
        let day = 24 * 3600;
        let mut s = Store::open(&dir);
        s.mark_unfit("https://a.com/", "it is an application", 1);
        s.mark_unfit("https://b.com/", "the site refused or checks for a full browser", 1);
        s.save().unwrap();
        let mut r = Store::open(&dir);
        assert_eq!(r.unfit.len(), 2);
        r.mark_unfit("https://c.com/", "it is a video page", 2 * day);
        assert_eq!(r.unfit.keys().collect::<Vec<_>>(), ["https://a.com/", "https://c.com/"]);
        r.mark_unfit("e.com", "it is an application", 2 * day);
        assert_eq!(r.unfit["e.com"].until, 9 * day);
        for i in 0..UNFIT_MAX as u64 + 5 {
            r.mark_unfit(&format!("https://d.com/{i}"), "x", 3 * day + i);
        }
        assert!(r.unfit.len() == UNFIT_MAX && !r.unfit.contains_key("https://a.com/"));
        let mut p = Store::private();
        p.mark_unfit("https://a.com/", "x", 1);
        assert!(p.unfit.is_empty());
        fs::remove_dir_all(&dir).unwrap();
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
