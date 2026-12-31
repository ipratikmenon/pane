//! The browser without its window: tabs, groups, workspaces, which engine shows a page, what is kept.
//!
//! The window tells it what the user and the pages do, and carries out the list of [`Do`] it gets back,
//! in order. It never waits and never draws, so all of it can be tested without a screen.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::keys::{self, to_url, Cmd};
use crate::shields::{self, family, site, Shields};
use crate::store::{Group, SavedTab, Session, Store};
use crate::tabs::{self, Line, Look, Pick, Workspace};

pub type TabId = u32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The system's WebKit: every site, and all that needs scripts, cookies or typing.
    Web,
    /// `press`: pages to read, in very little memory.
    Press,
}

/// What the window has to do.
#[derive(Clone, PartialEq, Debug)]
pub enum Do {
    /// Load the address in this engine. The tab's view in the other engine, if any, ends.
    Load { tab: TabId, kind: Kind, url: String },
    /// Show this tab's view and hide all others. A tab without a view shows an empty page.
    Show(TabId),
    /// The tab is gone: end its views.
    End(TabId),
    Back(TabId),
    Forward(TabId),
    Reload(TabId),
    Stop(TabId),
    Zoom(TabId, f64),
    /// Put the text cursor into the address field and select what is there.
    Field,
    /// Open the search in the page.
    Find,
    /// Open the tab menu, or close it.
    TabMenu,
    /// Ask for a name for the open workspace; the answer goes to `name_space`.
    NameSpace(String),
    /// Tabs, titles, buttons or the tab menu look different now.
    Changed,
    /// Start this program again with `--private`.
    Private,
    FullScreen,
    Print,
    Inspect,
    /// Save is done. Close the window.
    Quit,
}

pub struct Tab {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub kind: Kind,
    /// It has a view. Tabs from the last time have none until they are opened.
    pub live: bool,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    pub group: Option<u32>,
    pub zoom: f64,
    /// Why the reading engine did not show this page.
    pub why: String,
    /// Pages left behind in the other engine, for the Back button.
    past: Vec<String>,
    /// The addresses before this one in the reading engine.
    behind: Vec<String>,
}

/// Tabs put away, with their pages still there.
struct Space {
    name: String,
    tabs: Vec<Tab>,
    groups: Vec<Group>,
    active: usize,
}

pub struct Core {
    pub store: Store,
    pub shields: Rc<Shields>,
    pub tabs: Vec<Tab>,
    pub groups: Vec<Group>,
    pub active: usize,
    pub vertical: bool,
    /// Pages to read go to the reading engine first.
    pub reading: bool,
    /// How the tab menu is open.
    pub look: Look,
    space: String,
    spaces: Vec<Space>,
    /// Pages and sites the reading engine handed over, and why.
    heavy: HashMap<String, String>,
    strikes: HashSet<String>,
    next: TabId,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn page(url: &str) -> &str {
    url.split('#').next().unwrap_or("")
}

/// Whether a link leads from the results of a search to a site, which may then open in the reading engine.
pub fn leaves_search(from: &str, to: &str) -> bool {
    keys::is_search(from) && to.starts_with("http") && family(site(from)) != family(site(to))
}

impl Core {
    /// Opens the profile in `data`, or an empty one that is never saved. Call `start` next.
    pub fn new(data: PathBuf, private: bool) -> Self {
        let store = if private { Store::private() } else { Store::open(&data) };
        let shields = Rc::new(Shields::new());
        shields.load(&data.join("filters"));
        shields.allow.borrow_mut().extend(store.sites.iter().filter(|s| s.1.unshielded).map(|s| s.0.clone()));
        let session = store.session.clone();
        keys::choose_search(&session.search);
        let now = now();
        let heavy = store.unfit.iter().filter(|x| x.1.until > now).map(|(k, u)| (k.clone(), u.why.clone())).collect();
        let mut c = Core {
            shields, tabs: Vec::new(), groups: session.groups, active: 0, vertical: session.vertical, reading: !session.no_reading,
            look: Look::default(), space: if session.workspace.is_empty() { tabs::FIRST.into() } else { session.workspace }, spaces: Vec::new(),
            heavy, strikes: HashSet::new(), next: 1, store,
        };
        for w in std::mem::take(&mut c.store.workspaces) {
            let tabs = w.tabs.iter().map(|t| c.made(&t.url, &t.title, t.group)).collect();
            c.spaces.push(Space { name: w.name, tabs, groups: w.groups, active: w.active });
        }
        for t in &session.tabs {
            let t = c.made(&t.url, &t.title, t.group);
            c.tabs.push(t);
        }
        c.active = session.active.min(c.tabs.len().saturating_sub(1));
        c
    }

    fn made(&mut self, url: &str, title: &str, group: Option<u32>) -> Tab {
        self.next += 1;
        Tab {
            id: self.next - 1, url: url.into(), title: if title.is_empty() { "New tab".into() } else { title.into() }, kind: Kind::Web, live: false, loading: false,
            back: false, forward: false, group, zoom: 1.0, why: String::new(), past: Vec::new(), behind: Vec::new(),
        }
    }

    /// The first thing to do once the window is there.
    pub fn start(&mut self, open: Option<&str>) -> Vec<Do> {
        match open {
            Some(u) => self.open(&to_url(u)),
            None if self.tabs.is_empty() => self.new_tab(),
            None => self.select(self.active),
        }
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    /// The number of the next tab that is made, for a window that has to make its view first.
    pub fn next_id(&self) -> TabId {
        self.next
    }

    /// The window has let go of a page that was out of sight for long, also in a workspace that is put away.
    pub fn unload(&mut self, id: TabId) {
        if let Some(t) = self.find(id) {
            (t.live, t.loading, t.back, t.forward) = (false, false, false, false);
        }
    }

    fn index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Any tab, also one in a workspace that is put away.
    fn find(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().chain(self.spaces.iter_mut().flat_map(|s| &mut s.tabs)).find(|t| t.id == id)
    }

    // ---- which engine ----

    pub fn choose(&self, url: &str) -> Kind {
        let here = site(url);
        if let (true, Some(full)) = (self.reading && url.starts_with("http"), self.store.sites.get(here).and_then(|s| s.full)) {
            return if full || shields::delicate(url) || self.is_heavy(url) { Kind::Web } else { Kind::Press };
        }
        let known = |s: &str| self.store.sites.iter().any(|(k, v)| v.full == Some(true) && family(k) == family(s));
        if !self.reading || !url.starts_with("http") || shields::delicate(url) || shields::is_app(url) || self.is_heavy(url) || known(here) { Kind::Web } else { Kind::Press }
    }

    fn is_heavy(&self, url: &str) -> bool {
        self.heavy.contains_key(page(url)) || self.heavy.contains_key(site(url))
    }

    fn load(&mut self, i: usize, url: &str, kind: Kind) -> Vec<Do> {
        let why = self.heavy.get(page(url)).or_else(|| self.heavy.get(site(url))).cloned().unwrap_or_default();
        let t = &mut self.tabs[i];
        if t.live && t.kind != kind {
            let from = std::mem::take(&mut t.behind);
            t.past.extend(from);
            if t.url.starts_with("http") && t.url != url {
                t.past.push(t.url.clone());
            }
            (t.back, t.forward) = (false, false);
        }
        (t.kind, t.why, t.live, t.loading) = (kind, why, true, true);
        t.url = url.into();
        let mut v = vec![Do::Load { tab: t.id, kind, url: url.into() }];
        if i == self.active {
            v.push(Do::Show(self.tabs[i].id));
        }
        v.push(Do::Changed);
        v
    }

    /// Goes to an address in the open tab.
    pub fn go(&mut self, url: &str) -> Vec<Do> {
        let kind = self.choose(url);
        self.load(self.active, url, kind)
    }

    /// What was typed in the address field.
    pub fn typed(&mut self, text: &str) -> Vec<Do> {
        if text.trim().is_empty() { Vec::new() } else { self.go(&to_url(text)) }
    }

    /// Opens an address in a new tab, or in this one when it is empty.
    pub fn open(&mut self, url: &str) -> Vec<Do> {
        if self.tabs.is_empty() || !self.tab().url.is_empty() {
            let t = self.made("", "", None);
            self.tabs.push(t);
            self.active = self.tabs.len() - 1;
        }
        self.go(url)
    }

    /// A link that opens behind the page it is on.
    pub fn open_behind(&mut self, from: TabId, url: &str) -> Vec<Do> {
        let Some(i) = self.index(from) else { return Vec::new() };
        let group = self.tabs[i].group;
        let t = self.made("", "", group);
        self.tabs.insert(i + 1, t);
        if i < self.active {
            self.active += 1;
        }
        let kind = self.choose(url);
        self.load(i + 1, url, kind)
    }

    pub fn new_tab(&mut self) -> Vec<Do> {
        let t = self.made("", "", None);
        self.tabs.push(t);
        let mut v = self.select(self.tabs.len() - 1);
        v.push(Do::Field);
        v
    }

    pub fn select(&mut self, i: usize) -> Vec<Do> {
        self.active = i.min(self.tabs.len().saturating_sub(1));
        let t = &self.tabs[self.active];
        if !t.live && !t.url.is_empty() {
            let url = t.url.clone();
            return self.go(&url);
        }
        vec![Do::Show(t.id), Do::Changed]
    }

    pub fn select_id(&mut self, id: TabId) -> Vec<Do> {
        self.index(id).map_or_else(Vec::new, |i| self.select(i))
    }

    pub fn close(&mut self, id: TabId) -> Vec<Do> {
        let Some(i) = self.index(id) else { return Vec::new() };
        let t = self.tabs.remove(i);
        if !self.store.is_private() {
            tabs::remember(&mut self.store.closed, &t.url, &t.title, now());
        }
        self.tidy_groups();
        let mut v = vec![Do::End(id)];
        if self.tabs.is_empty() {
            self.save();
            v.push(Do::Quit);
            return v;
        }
        if i < self.active {
            self.active -= 1;
            v.push(Do::Changed);
        } else if i == self.active {
            v.extend(self.select(i.min(self.tabs.len() - 1)));
        } else {
            v.push(Do::Changed);
        }
        v
    }

    fn tidy_groups(&mut self) {
        let tabs = &self.tabs;
        self.groups.retain(|g| tabs.iter().any(|t| t.group == Some(g.id)));
    }

    // ---- what pages tell ----

    pub fn on_url(&mut self, id: TabId, url: &str) -> Vec<Do> {
        let Some(t) = self.find(id) else { return Vec::new() };
        if url == "about:blank" && !t.url.is_empty() {
            return Vec::new();
        }
        t.url = url.into();
        // Only WebKit keeps cookies, so a site the user signs in to stays there.
        if t.kind == Kind::Web && url.starts_with("http") && shields::signs_in(url) {
            self.store.sites.entry(site(url).into()).or_default().full = Some(true);
        }
        vec![Do::Changed]
    }

    pub fn on_title(&mut self, id: TabId, title: &str) -> Vec<Do> {
        let Some(t) = self.find(id) else { return Vec::new() };
        t.title = if title.is_empty() { t.url.clone() } else { title.into() };
        let (u, s) = (t.url.clone(), t.title.clone());
        self.store.visit(&u, &s, now());
        vec![Do::Changed]
    }

    pub fn on_loading(&mut self, id: TabId, on: bool) -> Vec<Do> {
        let Some(t) = self.find(id) else { return Vec::new() };
        t.loading = on;
        let mut v = vec![Do::Changed];
        if !on && t.zoom != 1.0 {
            v.push(Do::Zoom(id, t.zoom));
        }
        v
    }

    /// `behind` is for the reading engine: the addresses before this one.
    pub fn on_history(&mut self, id: TabId, back: bool, forward: bool, behind: Vec<String>) -> Vec<Do> {
        let Some(t) = self.find(id) else { return Vec::new() };
        (t.back, t.forward, t.behind) = (back, forward, behind);
        vec![Do::Changed]
    }

    /// A link was pressed in the reading engine, or on a page of search results: see `leaves_search`.
    pub fn on_link(&mut self, id: TabId, url: &str) -> Vec<Do> {
        let kind = self.choose(url);
        self.index(id).map_or_else(Vec::new, |i| self.load(i, url, kind))
    }

    /// The reading engine does not show this page. `failed` when it could not even be fetched.
    pub fn on_hand_over(&mut self, id: TabId, url: &str, why: &str, failed: bool) -> Vec<Do> {
        let Some(i) = self.index(id) else { return Vec::new() };
        let asked = self.tabs[i].url.clone();
        if !failed {
            let here = site(&asked).to_string();
            for k in [page(&asked), page(url)] {
                self.heavy.insert(k.into(), why.into());
                self.store.mark_unfit(k, why, now());
            }
            // Two such pages, and the whole site goes. A site to read may have a video too.
            if !why.contains("video") && !why.contains("player") {
                self.strikes.insert(page(&asked).into());
                if self.strikes.iter().any(|k| k != page(&asked) && site(k) == here) {
                    self.heavy.insert(here.clone(), why.into());
                    self.store.mark_unfit(&here, why, now());
                }
            }
        }
        self.load(i, url, Kind::Web)
    }

    /// Whether the Back button has somewhere to go, in this engine or the other.
    pub fn can_go_back(&self) -> bool {
        self.tab().back || !self.tab().past.is_empty()
    }

    /// Forgets which pages the reading engine handed over: where the user has been, in a way.
    pub fn forget_unfit(&mut self) {
        self.heavy.clear();
        self.strikes.clear();
        self.store.unfit.clear();
    }
    // ---- what the user does ----

    pub fn run(&mut self, c: Cmd) -> Vec<Do> {
        let (n, id) = (self.tabs.len(), self.tab().id);
        let (live, url) = (self.tab().live, self.tab().url.clone());
        match c {
            Cmd::NewTab => self.new_tab(),
            Cmd::NewPrivate => vec![Do::Private],
            Cmd::CloseTab => self.close(id),
            Cmd::Reopen => self.reopen(self.store.closed.len().wrapping_sub(1)),
            Cmd::NextTab => self.select((self.active + 1) % n),
            Cmd::PrevTab => self.select((self.active + n - 1) % n),
            Cmd::TabNumber(9) => self.select(n - 1),
            Cmd::TabNumber(k) if usize::from(k) <= n => self.select(usize::from(k) - 1),
            Cmd::Address => vec![Do::Field],
            Cmd::Find if live => vec![Do::Find],
            Cmd::Tabs => vec![Do::TabMenu],
            Cmd::Back if live && self.tab().back => vec![Do::Back(id)],
            Cmd::Back => {
                let Some(u) = self.tabs[self.active].past.pop() else { return Vec::new() };
                let kind = self.choose(&u);
                // Going back must not leave a step behind for the next time.
                self.tabs[self.active].url = u.clone();
                self.load(self.active, &u, kind)
            }
            Cmd::Forward if live && self.tab().forward => vec![Do::Forward(id)],
            Cmd::Reload if live && self.tab().loading => vec![Do::Stop(id)],
            Cmd::Reload if live => vec![Do::Reload(id)],
            Cmd::Reload if !url.is_empty() => self.go(&url),
            Cmd::Bookmark if !url.is_empty() => {
                let title = self.tab().title.clone();
                self.store.toggle_bookmark(&url, &title, now());
                self.save();
                vec![Do::Changed]
            }
            Cmd::Expand => vec![Do::FullScreen],
            Cmd::VerticalTabs => {
                self.vertical = !self.vertical;
                self.save();
                vec![Do::Changed]
            }
            Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset => {
                let t = &mut self.tabs[self.active];
                t.zoom = match c {
                    Cmd::ZoomIn => (t.zoom * 1.1).min(5.0),
                    Cmd::ZoomOut => (t.zoom / 1.1).max(0.25),
                    _ => 1.0,
                };
                vec![Do::Zoom(id, t.zoom)]
            }
            Cmd::Full if url.starts_with("http") && self.reading => {
                let full = self.tab().kind == Kind::Press;
                let here = site(&url).to_string();
                self.store.sites.entry(here.clone()).or_default().full = Some(full);
                self.heavy.retain(|k, _| *k != here && site(k) != here);
                self.strikes.retain(|k| site(k) != here);
                self.store.unfit.retain(|k, _| *k != here && site(k) != here);
                self.save();
                self.load(self.active, &url, if full { Kind::Web } else { Kind::Press })
            }
            Cmd::Print if live => vec![Do::Print],
            Cmd::DevTools if live => vec![Do::Inspect],
            _ => Vec::new(),
        }
    }

    fn reopen(&mut self, n: usize) -> Vec<Do> {
        if n >= self.store.closed.len() {
            return Vec::new();
        }
        let c = self.store.closed.remove(n);
        let t = self.made(&c.url, &c.title, None);
        self.tabs.push(t);
        self.select(self.tabs.len() - 1)
    }

    /// The lines of the tab menu, to be drawn as they are.
    pub fn menu(&self) -> Vec<Line> {
        let open: Vec<tabs::Open> = self.tabs.iter().map(|t| tabs::Open { id: t.id, title: &t.title, url: &t.url }).collect();
        let spaces: Vec<(String, usize)> = self.spaces.iter().map(|s| (s.name.clone(), s.tabs.len())).collect();
        tabs::lines(&self.look, &tabs::Facts {
            tabs: &open, active: self.tab().id, closed: &self.store.closed, vertical: self.vertical, space: &self.space, spaces: &spaces, now: now(), private: self.store.is_private(),
        })
    }

    /// Whether the tab menu stays open after this choice.
    pub fn stays(p: Pick) -> bool {
        matches!(p, Pick::Spaces | Pick::FoldOpen | Pick::FoldClosed | Pick::CloseTab(_) | Pick::ForgetClosed | Pick::DropSpace(_))
    }

    /// A line of the tab menu was pressed, or the button at its end.
    pub fn pick(&mut self, p: Pick) -> Vec<Do> {
        let armed = self.look.armed.take();
        let v = match p {
            Pick::Vertical => return self.run(Cmd::VerticalTabs),
            Pick::Organize => {
                let list: Vec<(&str, Option<u32>)> = self.tabs.iter().map(|t| (t.url.as_str(), t.group)).collect();
                let order = tabs::organize(&list, &mut self.groups);
                let id = self.tab().id;
                let mut old: Vec<Option<Tab>> = self.tabs.drain(..).map(Some).collect();
                for (i, g) in order {
                    if let Some(mut t) = old[i].take() {
                        t.group = g;
                        self.tabs.push(t);
                    }
                }
                self.active = self.index(id).unwrap_or(0);
                Vec::new()
            }
            Pick::Spaces => {
                self.look.spaces = !self.look.spaces;
                Vec::new()
            }
            Pick::FoldOpen => {
                self.look.open = !self.look.open;
                Vec::new()
            }
            Pick::FoldClosed => {
                self.look.closed_folded = !self.look.closed_folded;
                Vec::new()
            }
            Pick::Tab(id) => return self.select_id(id),
            Pick::CloseTab(id) => return self.close(id),
            Pick::Reopen(n) => return self.reopen(n),
            Pick::ForgetClosed | Pick::DropSpace(_) if armed != Some(p) => {
                self.look.armed = Some(p);
                Vec::new()
            }
            Pick::ForgetClosed => {
                self.store.closed.clear();
                Vec::new()
            }
            Pick::DropSpace(n) if n < self.spaces.len() => self.spaces.remove(n).tabs.iter().map(|t| Do::End(t.id)).collect(),
            Pick::DropSpace(_) => Vec::new(),
            Pick::Space(n) if n < self.spaces.len() => {
                let to = self.spaces.remove(n);
                return self.turn_to(to);
            }
            Pick::Space(_) => Vec::new(),
            Pick::NewSpace => {
                let name = tabs::new_name(self.spaces.iter().map(|s| s.name.as_str()).chain([self.space.as_str()]));
                let first = self.made("", "", None);
                let mut v = self.turn_to(Space { name: name.clone(), tabs: vec![first], groups: Vec::new(), active: 0 });
                v.push(Do::NameSpace(name));
                return v;
            }
            Pick::NameSpace => vec![Do::NameSpace(self.space.clone())],
        };
        self.save();
        let mut v = v;
        v.push(Do::Changed);
        v
    }

    /// Opens a workspace and puts the present one away.
    fn turn_to(&mut self, to: Space) -> Vec<Do> {
        let was = Space {
            name: std::mem::replace(&mut self.space, to.name), tabs: std::mem::replace(&mut self.tabs, to.tabs),
            groups: std::mem::replace(&mut self.groups, to.groups), active: std::mem::replace(&mut self.active, to.active),
        };
        self.spaces.push(was);
        self.look = Look::default();
        if self.tabs.is_empty() {
            let t = self.made("", "", None);
            self.tabs.push(t);
        }
        self.save();
        self.select(self.active)
    }

    pub fn name_space(&mut self, name: &str) -> Vec<Do> {
        let name = name.trim();
        if !name.is_empty() && !self.spaces.iter().any(|s| s.name == name) {
            self.space = name.chars().take(60).collect();
            self.save();
        }
        vec![Do::Changed]
    }

    // ---- keeping ----

    /// Writes everything down. Call it now and then, and before the window closes. A private window writes nothing.
    pub fn save(&mut self) {
        fn kept(tabs: &[Tab], groups: &[Group], active: usize) -> (Vec<SavedTab>, Vec<Group>, usize) {
            let id = tabs.get(active).map(|t| t.id);
            let keep: Vec<&Tab> = tabs.iter().filter(|t| t.url.starts_with("http")).collect();
            (keep.iter().map(|t| SavedTab { url: t.url.clone(), title: t.title.clone(), group: t.group }).collect(), groups.to_vec(), keep.iter().position(|t| Some(t.id) == id).unwrap_or(0))
        }
        let (tabs, groups, active) = kept(&self.tabs, &self.groups, self.active);
        self.store.session = Session {
            tabs, groups, active, vertical: self.vertical, workspace: self.space.clone(), search: keys::search_name().into(), no_reading: !self.reading, ..self.store.session.clone()
        };
        self.store.workspaces = self.spaces.iter().map(|s| {
            let (tabs, groups, active) = kept(&s.tabs, &s.groups, s.active);
            Workspace { name: s.name.clone(), tabs, groups, active }
        }).collect();
        let _ = self.store.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core(name: &str) -> (Core, PathBuf) {
        let d = std::env::temp_dir().join(format!("pane-core-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        (Core::new(d.clone(), false), d)
    }

    fn loads(v: &[Do]) -> Vec<(Kind, &str)> {
        v.iter().filter_map(|d| if let Do::Load { kind, url, .. } = d { Some((*kind, url.as_str())) } else { None }).collect()
    }

    #[test]
    fn pages_find_their_engine() {
        let (mut c, d) = core("engine");
        assert!(c.start(None).contains(&Do::Field));
        assert_eq!(loads(&c.typed("example.com")), [(Kind::Press, "https://example.com")]);
        let id = c.tab().id;
        assert_eq!(loads(&c.on_hand_over(id, "https://example.com", "it is a form to fill in", false)), [(Kind::Web, "https://example.com")]);
        assert_eq!(loads(&c.go("https://example.com")), [(Kind::Web, "https://example.com")]);
        assert_eq!(c.choose("https://example.com/other"), Kind::Press);
        assert_eq!(c.choose("https://www.youtube.com/"), Kind::Web);
        c.on_url(id, "https://accounts.example.org/login");
        assert_eq!(c.choose("https://www.example.org/"), Kind::Web, "a sign-in keeps the site");
        assert!(leaves_search("https://duckduckgo.com/?q=a", "https://a.com/") && !leaves_search("https://a.com/", "https://b.com/"));
        // What was handed over is known the next time.
        c.save();
        assert_eq!(Core::new(d.clone(), false).choose("https://example.com"), Kind::Web);
        c.forget_unfit();
        assert!(c.choose("https://example.com") == Kind::Press && c.store.unfit.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn back_goes_across_engines() {
        let (mut c, d) = core("back");
        c.start(None);
        c.typed("https://a.com/");
        c.typed("https://www.youtube.com/");
        assert!(c.can_go_back());
        assert_eq!(loads(&c.run(Cmd::Back)), [(Kind::Press, "https://a.com/")]);
        assert!(!c.can_go_back());
        assert!(loads(&c.run(Cmd::Back)).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn closed_tabs_and_workspaces_come_back() {
        let (mut c, d) = core("spaces");
        c.start(None);
        c.typed("https://a.com/");
        c.open("https://b.com/");
        let id = c.tab().id;
        assert!(c.close(id).contains(&Do::End(id)));
        assert_eq!(c.store.closed[0].url, "https://b.com/");
        assert_eq!(loads(&c.pick(Pick::Reopen(0))).len(), 1);
        assert!(c.store.closed.is_empty() && c.tabs.len() == 2);

        let v = c.pick(Pick::NewSpace);
        assert!(v.contains(&Do::NameSpace("Workspace 2".into())) && c.tabs.len() == 1);
        c.name_space("Work");
        c.typed("https://c.com/");
        c.save();
        let mut c = Core::new(d.clone(), false);
        assert_eq!((c.space.as_str(), c.tabs.len(), c.spaces[0].tabs.len()), ("Work", 1, 2));
        c.start(None);
        let v = c.pick(Pick::Space(0));
        assert_eq!((c.tabs.len(), loads(&v)), (2, vec![(Kind::Press, "https://b.com/")]));
        assert!(c.pick(Pick::DropSpace(0)) == [Do::Changed] && c.spaces.len() == 1);
        c.pick(Pick::DropSpace(0));
        assert!(c.spaces.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_page_let_go_of_comes_back() {
        let (mut c, d) = core("unload");
        c.start(None);
        c.typed("https://a.com/");
        let id = c.next_id();
        c.new_tab();
        assert_eq!(c.tab().id, id);
        let first = c.tabs[0].id;
        assert!(loads(&c.select(0)).is_empty(), "it is still there");
        c.select(1);
        c.unload(first);
        assert_eq!(loads(&c.select(0)), [(Kind::Press, "https://a.com/")]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_private_window_keeps_nothing() {
        let d = std::env::temp_dir().join(format!("pane-core-private-{}", std::process::id()));
        let mut c = Core::new(d.clone(), true);
        c.start(None);
        c.typed("https://a.com/");
        c.new_tab();
        let id = c.tabs[0].id;
        c.close(id);
        c.save();
        assert!(c.store.closed.is_empty() && !d.exists());
        let id = c.tab().id;
        assert!(c.close(id).contains(&Do::Quit));
    }
}
