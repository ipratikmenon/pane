//! The tab menu: searching open and closed tabs, putting tabs in order, workspaces. Only what it
//! shows and decides, so that it is the same on every system. Each window draws it in its own way.

use serde::{Deserialize, Serialize};

use crate::shields::{family, site};
use crate::store::{Group, SavedTab};

/// A tab that was closed, to open again.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Closed {
    pub url: String,
    pub title: String,
    /// Unix time.
    pub at: u64,
}

/// Closed tabs kept, the newest ones.
pub const CLOSED_MAX: usize = 50;
/// Closed tabs shown without a search.
const SHOWN: usize = 8;

/// A set of tabs with a name, put away while another one is open.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Workspace {
    pub name: String,
    pub tabs: Vec<SavedTab>,
    pub groups: Vec<Group>,
    pub active: usize,
}

/// The name of the first workspace until the user gives it another.
pub const FIRST: &str = "Main";

/// What a line of the menu does. Numbers are positions in the lists given to [`lines`], but for tabs their id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    Vertical,
    Organize,
    /// Turns to the workspaces, and back.
    Spaces,
    FoldOpen,
    FoldClosed,
    Tab(u32),
    CloseTab(u32),
    Reopen(usize),
    ForgetClosed,
    Space(usize),
    /// Closes a workspace that is put away. Asks for a second press.
    DropSpace(usize),
    NewSpace,
    NameSpace,
}

impl Pick {
    /// Whether the menu stays open after it.
    pub fn stays(self) -> bool {
        matches!(self, Pick::Spaces | Pick::FoldOpen | Pick::FoldClosed | Pick::CloseTab(_) | Pick::ForgetClosed | Pick::DropSpace(_))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Vertical,
    Organize,
    Spaces,
    Back,
    Plus,
    Pen,
    Bin,
    #[allow(dead_code)]
    None,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Line {
    /// A command.
    Do { icon: Icon, text: String, pick: Pick, on: bool },
    Rule,
    /// Where the search field goes.
    Search,
    /// A heading that folds what is under it.
    Head { text: &'static str, open: bool, pick: Pick },
    /// A page: title, its site for the picture, a line below. `extra` is what the button at the end does.
    Page { title: String, site: String, below: String, pick: Pick, extra: Option<Pick>, chosen: bool },
    Note(String),
}

impl Line {
    pub fn pick(&self) -> Option<Pick> {
        match self {
            Line::Do { pick, on: true, .. } | Line::Head { pick, .. } | Line::Page { pick, .. } => Some(*pick),
            _ => None,
        }
    }

    /// Height in units of 1/96 inch.
    pub fn height(&self) -> f32 {
        match self {
            Line::Do { .. } => 32.0,
            Line::Rule => 17.0,
            Line::Search => 40.0,
            Line::Head { .. } => 38.0,
            Line::Page { .. } => 40.0,
            Line::Note(_) => 30.0,
        }
    }

    /// The line as it would be read out.
    pub fn words(&self) -> String {
        match self {
            Line::Do { text, .. } | Line::Note(text) => text.clone(),
            Line::Rule => String::new(),
            Line::Search => "Search tabs".into(),
            Line::Head { text, open, .. } => format!("{text}, {}", if *open { "open" } else { "folded" }),
            Line::Page { title, below, .. } => format!("{title}, {below}"),
        }
    }
}

/// How the menu is open right now.
#[derive(Clone, Default, Debug)]
pub struct Look {
    pub query: String,
    /// The list of open tabs is unfolded.
    pub open: bool,
    /// The list of closed tabs is folded.
    pub closed_folded: bool,
    pub spaces: bool,
    /// Waits for a second press.
    pub armed: Option<Pick>,
}

/// An open tab, for the menu.
pub struct Open<'a> {
    pub id: u32,
    pub title: &'a str,
    pub url: &'a str,
}

/// What the menu is made from.
pub struct Facts<'a> {
    pub tabs: &'a [Open<'a>],
    pub active: u32,
    pub closed: &'a [Closed],
    pub vertical: bool,
    /// The open workspace.
    pub space: &'a str,
    /// Those put away: name and how many tabs.
    pub spaces: &'a [(String, usize)],
    /// Unix time.
    pub now: u64,
    /// Nothing is kept in a private window, so it has no workspaces.
    pub private: bool,
}

pub fn lines(look: &Look, f: &Facts) -> Vec<Line> {
    let mut v = Vec::new();
    let act = |icon, text: &str, pick, on| Line::Do { icon, text: text.into(), pick, on };
    if look.spaces && !f.private {
        v.push(act(Icon::Back, "Back to tabs", Pick::Spaces, true));
        v.push(Line::Rule);
        let count = |n: usize| if n == 1 { "1 tab".to_string() } else { format!("{n} tabs") };
        v.push(Line::Page { title: f.space.into(), site: f.space.into(), below: format!("Open now, {}", count(f.tabs.len())), pick: Pick::Spaces, extra: None, chosen: true });
        for (i, (name, n)) in f.spaces.iter().enumerate() {
            let below = if look.armed == Some(Pick::DropSpace(i)) { "Press again to close it and its tabs".into() } else { count(*n) };
            v.push(Line::Page { title: name.clone(), site: name.clone(), below, pick: Pick::Space(i), extra: Some(Pick::DropSpace(i)), chosen: false });
        }
        v.push(Line::Rule);
        v.push(act(Icon::Plus, "New workspace", Pick::NewSpace, true));
        v.push(act(Icon::Pen, "Rename this workspace", Pick::NameSpace, true));
        return v;
    }
    let asked = !look.query.trim().is_empty();
    v.push(act(Icon::Vertical, if f.vertical { "Turn off vertical tabs" } else { "Turn on vertical tabs" }, Pick::Vertical, true));
    let urls: Vec<&str> = f.tabs.iter().map(|t| t.url).collect();
    v.push(act(Icon::Organize, "Organize tabs", Pick::Organize, alike(&urls)));
    if !f.private {
        v.push(act(Icon::Spaces, "Manage workspaces", Pick::Spaces, true));
    }
    v.extend([Line::Rule, Line::Search]);
    let open = asked || look.open;
    let tabs: Vec<&Open> = f.tabs.iter().filter(|t| found(&look.query, t.title, t.url)).collect();
    v.push(Line::Head { text: "Open Tabs", open, pick: Pick::FoldOpen });
    if open {
        if tabs.is_empty() {
            v.push(Line::Note("No open tab has these words".into()));
        }
        v.extend(tabs.iter().map(|t| Line::Page {
            title: name(t.title, t.url), site: site(t.url).into(), below: place(t.url), pick: Pick::Tab(t.id), extra: Some(Pick::CloseTab(t.id)), chosen: t.id == f.active,
        }));
    }
    let open = asked || !look.closed_folded;
    v.push(Line::Head { text: "Recently Closed", open, pick: Pick::FoldClosed });
    if open {
        let some: Vec<Line> = f.closed.iter().enumerate().rev().filter(|(_, c)| found(&look.query, &c.title, &c.url)).take(if asked { CLOSED_MAX } else { SHOWN })
            .map(|(i, c)| Line::Page {
                title: name(&c.title, &c.url), site: site(&c.url).into(), below: format!("{} | {}", place(&c.url), ago(f.now.saturating_sub(c.at))), pick: Pick::Reopen(i), extra: None, chosen: false,
            }).collect();
        if some.is_empty() {
            v.push(Line::Note(if asked { "No closed tab has these words" } else { "Nothing closed yet" }.into()));
        }
        v.extend(some);
        if !asked && !f.closed.is_empty() {
            v.push(act(Icon::Bin, if look.armed == Some(Pick::ForgetClosed) { "Press again to clear this list" } else { "Clear this list" }, Pick::ForgetClosed, true));
        }
    }
    v
}

fn name(title: &str, url: &str) -> String {
    if !title.is_empty() { title.into() } else if url.is_empty() { "New tab".into() } else { url.into() }
}

/// The site of a page, or the whole address of a file.
fn place(url: &str) -> String {
    match site(url) {
        "" => url.into(),
        s => s.into(),
    }
}

/// Whether all words typed are in the title or the address.
pub fn found(query: &str, title: &str, url: &str) -> bool {
    let text = format!("{title} {url}").to_lowercase();
    query.split_whitespace().all(|w| text.contains(&w.to_lowercase()))
}

pub fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// Adds a closed tab. The same address stands in the list once, at its latest time.
pub fn remember(list: &mut Vec<Closed>, url: &str, title: &str, at: u64) {
    if url.is_empty() || url == "about:blank" {
        return;
    }
    list.retain(|c| c.url != url);
    list.push(Closed { url: url.into(), title: title.into(), at });
    if list.len() > CLOSED_MAX {
        list.drain(..list.len() - CLOSED_MAX);
    }
}

fn kin(url: &str) -> Option<&str> {
    url.starts_with("http").then(|| family(site(url))).filter(|s| !s.is_empty())
}

/// Whether any two pages are of one site, so that there is something to put in order.
fn alike(urls: &[&str]) -> bool {
    let mut all: Vec<&str> = urls.iter().filter_map(|u| kin(u)).collect();
    all.sort_unstable();
    all.windows(2).any(|w| w[0] == w[1])
}

/// Puts tabs of one site into a group, where at least two are in none yet, or where a group of that
/// name is there. Groups that the user made stay as they are. Takes the address and group of each tab,
/// and gives the new order as old positions, each with its group.
pub fn organize(tabs: &[(&str, Option<u32>)], groups: &mut Vec<Group>) -> Vec<(usize, Option<u32>)> {
    let mut to: Vec<Option<u32>> = tabs.iter().map(|t| t.1).collect();
    for i in 0..tabs.len() {
        let Some(s) = kin(tabs[i].0).filter(|_| to[i].is_none()) else { continue };
        let same: Vec<usize> = (i..tabs.len()).filter(|j| to[*j].is_none() && kin(tabs[*j].0) == Some(s)).collect();
        let known = groups.iter().find(|g| g.name == s).map(|g| g.id);
        if same.len() < 2 && known.is_none() {
            continue;
        }
        let id = known.unwrap_or_else(|| {
            let id = groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
            groups.push(Group { id, name: s.into(), color: (id % 8) as u8, collapsed: false });
            id
        });
        same.into_iter().for_each(|j| to[j] = Some(id));
    }
    let mut order = Vec::with_capacity(tabs.len());
    for i in 0..tabs.len() {
        match to[i] {
            None => order.push((i, None)),
            // The whole group stands where its first tab was.
            g if to[..i].contains(&g) => {}
            g => order.extend((i..tabs.len()).filter(|j| to[*j] == g).map(|j| (j, g))),
        }
    }
    order
}

/// A name that no workspace has yet.
pub fn new_name<'a>(taken: impl Iterator<Item = &'a str>) -> String {
    let taken: Vec<&str> = taken.collect();
    (2..).map(|n| format!("Workspace {n}")).find(|n| !taken.contains(&n.as_str())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(n: usize) -> Vec<Closed> {
        (0..n).map(|i| Closed { url: format!("https://a.com/{i}"), title: format!("Page {i}"), at: i as u64 }).collect()
    }

    #[test]
    fn the_menu_shows_what_was_closed_last() {
        let tabs = [Open { id: 7, title: "News", url: "https://b.com/" }];
        let c = closed(20);
        let f = Facts { tabs: &tabs, active: 7, closed: &c, vertical: false, space: FIRST, spaces: &[], now: 3700, private: false };
        let v = lines(&Look::default(), &f);
        let picks: Vec<Pick> = v.iter().filter_map(Line::pick).collect();
        assert_eq!(&picks[..5], [Pick::Vertical, Pick::Spaces, Pick::FoldOpen, Pick::FoldClosed, Pick::Reopen(19)]);
        assert_eq!(v.iter().filter(|l| matches!(l, Line::Page { .. })).count(), SHOWN);
        assert!(v.contains(&Line::Search));

        let v = lines(&Look { query: "PAGE 3".into(), ..Look::default() }, &f);
        assert_eq!(v.iter().filter(|l| matches!(l, Line::Page { .. })).count(), 2, "3 and 13");
        let v = lines(&Look { query: "b.com".into(), ..Look::default() }, &f);
        assert!(v.iter().any(|l| l.pick() == Some(Pick::Tab(7))) && v.iter().any(|l| matches!(l, Line::Note(_))));
        let v = lines(&Look::default(), &Facts { private: true, ..f });
        assert!(!v.iter().any(|l| l.pick() == Some(Pick::Spaces)));
    }

    #[test]
    fn workspaces_are_listed() {
        let f = Facts { tabs: &[], active: 0, closed: &[], vertical: false, space: "Work", spaces: &[("Home".into(), 3)], now: 0, private: false };
        let v = lines(&Look { spaces: true, armed: Some(Pick::DropSpace(0)), ..Look::default() }, &f);
        assert!(v.iter().any(|l| matches!(l, Line::Page { title, below, pick: Pick::Space(0), .. } if title == "Home" && below.starts_with("Press again"))));
        assert_eq!(new_name(["Main", "Workspace 2"].into_iter()), "Workspace 3");
    }

    #[test]
    fn closed_tabs_stand_once_and_not_too_many() {
        let mut c = closed(CLOSED_MAX + 5);
        remember(&mut c, "https://a.com/54", "Again", 99);
        assert!(c.len() == CLOSED_MAX && c.last().unwrap().at == 99);
        remember(&mut c, "", "New tab", 100);
        assert_eq!(c.last().unwrap().at, 99);
        assert_eq!([ago(5), ago(61), ago(9 * 3600), ago(3 * 86_400)], ["just now", "1m ago", "9h ago", "3d ago"]);
    }

    #[test]
    fn tabs_of_one_site_come_together() {
        let mut g = vec![Group { id: 4, name: "Mine".into(), color: 1, collapsed: false }];
        let t = [("https://a.com/1", None), ("https://b.com/", None), ("https://c.com/", Some(4)), ("https://www.a.com/2", None), ("", None), ("https://a.com/3", Some(4))];
        let o = organize(&t, &mut g);
        assert_eq!(o, [(0, Some(5)), (3, Some(5)), (1, None), (2, Some(4)), (5, Some(4)), (4, None)]);
        assert_eq!(g[1].name, "a.com");
        // Later tabs join the group that is there.
        let t = [("https://a.com/1", Some(5)), ("https://b.com/", None), ("https://a.com/9", None)];
        assert_eq!(organize(&t, &mut g), [(0, Some(5)), (2, Some(5)), (1, None)]);
        assert_eq!(g.len(), 2);
    }
}
