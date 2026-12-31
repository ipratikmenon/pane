//! The menu bar, the menu under the button with the dots, and those of the right button.

use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;

use super::draw::GROUP_NAMES;
use super::{app, App};
use crate::core::{Kind, TabId};
use crate::keys::{self, Cmd};
use crate::shields::site;
use crate::store::{Choice, Page};

const HOME: &str = "https://github.com/ipratikmenon/pane";

/// What an entry does.
#[derive(Clone, Debug)]
pub enum Act {
    Cmd(Cmd),
    Open(String),
    OpenBeside(TabId, String),
    Search(String),
    Copy(String),
    Reading,
    Shields,
    ShieldSite,
    Engine(&'static str),
    Permission(String, String, Option<Choice>),
    ClearData,
    ClearHistory,
    ForgetClosed,
    MakeDefault,
    Duplicate(TabId),
    CloseTab(TabId),
    CloseOthers(TabId),
    NewGroup(TabId),
    Join(TabId, Option<u32>),
    Fold(u32),
    RenameGroup(u32),
    Colour(u32, u8),
    Ungroup(u32),
    CloseGroup(u32),
}

define_class!(
    /// Carries an [`Act`] in a menu entry.
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneToken"]
    #[ivars = Act]
    pub struct Token;
);

struct Maker<'a> {
    m: Retained<NSMenu>,
    a: &'a App,
}

const CMD: NSEventModifierFlags = NSEventModifierFlags::Command;
fn shift() -> NSEventModifierFlags {
    CMD | NSEventModifierFlags::Shift
}

fn token(mtm: MainThreadMarker, act: Act) -> Retained<Token> {
    // SAFETY: the plain initialiser of NSObject.
    unsafe { msg_send![super(Token::alloc(mtm).set_ivars(act)), init] }
}

fn short(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() > 60 { s.chars().take(59).chain(['\u{2026}']).collect() } else { s.into() }
}

impl<'a> Maker<'a> {
    fn new(a: &'a App, title: &str) -> Self {
        let m = NSMenu::initWithTitle(NSMenu::alloc(a.mtm), &NSString::from_str(title));
        m.setAutoenablesItems(false);
        Self { m, a }
    }

    fn on(a: &'a App, m: &NSMenu) -> Self {
        m.removeAllItems();
        m.setAutoenablesItems(false);
        Self { m: m.retain(), a }
    }

    fn put(&self, text: &str, key: &str, mods: NSEventModifierFlags, act: Act, on: bool) -> Retained<NSMenuItem> {
        let i = NSMenuItem::new(self.a.mtm);
        i.setTitle(&NSString::from_str(text));
        i.setKeyEquivalent(&NSString::from_str(key));
        i.setKeyEquivalentModifierMask(mods);
        i.setEnabled(on);
        // SAFETY: `Boss` has this method, and lives as long as the program.
        unsafe {
            i.setTarget(Some(&self.a.boss));
            i.setAction(Some(sel!(paneAct:)));
            i.setRepresentedObject(Some(&token(self.a.mtm, act)));
        }
        self.m.addItem(&i);
        i
    }

    fn act(&self, text: &str, act: Act, on: bool) {
        self.put(text, "", CMD, act, on);
    }

    fn cmd(&self, text: &str, key: &str, mods: NSEventModifierFlags, c: Cmd, on: bool) {
        self.put(text, key, mods, Act::Cmd(c), on);
    }

    fn tick(&self, text: &str, act: Act, set: bool, on: bool) {
        self.put(text, "", CMD, act, on).setState(if set { NSControlStateValueOn } else { NSControlStateValueOff });
    }

    fn line(&self) {
        self.m.addItem(&NSMenuItem::separatorItem(self.a.mtm));
    }

    fn info(&self, text: &str) {
        let i = NSMenuItem::new(self.a.mtm);
        i.setTitle(&NSString::from_str(text));
        i.setEnabled(false);
        self.m.addItem(&i);
    }

    /// An entry that AppKit or the one with the focus answers.
    fn system(&self, text: &str, key: &str, mods: NSEventModifierFlags, s: Sel) {
        let i = NSMenuItem::new(self.a.mtm);
        i.setTitle(&NSString::from_str(text));
        i.setKeyEquivalent(&NSString::from_str(key));
        i.setKeyEquivalentModifierMask(mods);
        // SAFETY: a method that takes the sender.
        unsafe { i.setAction(Some(s)) };
        self.m.addItem(&i);
    }

    fn sub(&self, text: &str, of: &Maker) {
        let i = NSMenuItem::new(self.a.mtm);
        i.setTitle(&NSString::from_str(text));
        i.setSubmenu(Some(&of.m));
        self.m.addItem(&i);
    }

    fn pages<'b>(&self, list: impl Iterator<Item = &'b Page>, none: &str) {
        let before = self.m.numberOfItems();
        for p in list.take(20) {
            let i = self.put(&short(if p.title.trim().is_empty() { &p.url } else { &p.title }), "", CMD, Act::Open(p.url.clone()), true);
            i.setToolTip(Some(&NSString::from_str(&p.url)));
            if let Some(icon) = self.a.icons.borrow().get(site(&p.url)) {
                i.setImage(Some(icon));
            }
        }
        if self.m.numberOfItems() == before {
            self.info(none);
        }
    }

    // ---- parts that stand in two menus ----

    fn tabs(&self) {
        let c = self.a.core.borrow();
        self.cmd("New Tab", "t", CMD, Cmd::NewTab, true);
        self.cmd("New Private Window", "n", shift(), Cmd::NewPrivate, true);
        self.cmd("Reopen Closed Tab", "t", shift(), Cmd::Reopen, !c.store.closed.is_empty());
    }

    fn zoom(&self) {
        let live = self.a.core.borrow().tab().live;
        self.cmd("Zoom In", "+", CMD, Cmd::ZoomIn, live);
        self.cmd("Zoom Out", "-", CMD, Cmd::ZoomOut, live);
        self.cmd("Actual Size", "0", CMD, Cmd::ZoomReset, live);
    }

    fn engines(&self) {
        let c = self.a.core.borrow();
        let t = c.tab();
        let key = NSString::from_str("\u{F70B}");
        let text = if t.kind == Kind::Press { "Open This Site with WebKit" } else { "Open This Site with the Reading Engine" };
        self.put(text, &key.to_string(), NSEventModifierFlags::empty(), Act::Cmd(Cmd::Full), t.live && c.reading && t.url.starts_with("http"));
        self.tick("Low-Memory Engine for Pages to Read", Act::Reading, c.reading, true);
    }

    fn shields(&self) {
        let c = self.a.core.borrow();
        let here = site(&c.tab().url).to_string();
        self.tick("Block Ads and Trackers", Act::Shields, c.shields.on.get(), true);
        let text = if here.is_empty() { "Block Ads on This Site".into() } else { format!("Block Ads on {here}") };
        self.tick(&text, Act::ShieldSite, c.shields.on.get() && !c.shields.allow.borrow().contains(&here), c.shields.on.get() && !here.is_empty());
    }

    fn permissions(&self) {
        let c = self.a.core.borrow();
        let here = site(&c.tab().url).to_string();
        let m = Maker::new(self.a, "Permissions");
        let known = c.store.sites.get(&here).map(|s| s.permissions.clone()).unwrap_or_default();
        for (name, text) in [("camera", "Camera"), ("microphone", "Microphone")] {
            let k = Maker::new(self.a, text);
            for (t, to) in [("Ask", None), ("Allow", Some(Choice::Allow)), ("Don\u{2019}t Allow", Some(Choice::Block))] {
                k.tick(t, Act::Permission(here.clone(), name.into(), to), known.get(name).copied() == to, !here.is_empty());
            }
            m.sub(text, &k);
        }
        self.sub(&if here.is_empty() { "Permissions".into() } else { format!("Permissions of {here}") }, &m);
    }

    fn searches(&self) {
        let m = Maker::new(self.a, "Search Engine");
        for s in keys::SEARCHES {
            m.tick(s.0, Act::Engine(s.0), s.0 == keys::search_name(), true);
        }
        self.sub("Search Engine", &m);
    }

    fn mark(&self) {
        let c = self.a.core.borrow();
        let url = &c.tab().url;
        self.cmd(if c.store.bookmarks.iter().any(|b| b.url == *url) { "Remove Bookmark" } else { "Bookmark This Page" }, "d", CMD, Cmd::Bookmark, !url.is_empty());
    }

    fn vertical(&self) {
        self.cmd(if self.a.core.borrow().vertical { "Turn Off Vertical Tabs" } else { "Turn On Vertical Tabs" }, "e", shift(), Cmd::VerticalTabs, true);
    }
}

/// The menu under the button with the dots.
pub fn more(a: &App) -> Retained<NSMenu> {
    let m = Maker::new(a, "Menu");
    let live = a.core.borrow().tab().live;
    m.tabs();
    m.vertical();
    m.line();
    m.mark();
    let b = Maker::new(a, "Bookmarks");
    b.pages(a.core.borrow().store.bookmarks.iter().rev(), "No bookmarks yet");
    m.sub("Bookmarks", &b);
    let h = Maker::new(a, "History");
    h.pages(a.core.borrow().store.history.iter().rev(), "Nothing here yet");
    m.sub("History", &h);
    m.line();
    m.cmd("Find in Page\u{2026}", "f", CMD, Cmd::Find, live);
    m.zoom();
    m.line();
    m.engines();
    m.line();
    m.shields();
    m.permissions();
    m.act("Clear Cookies and Site Data\u{2026}", Act::ClearData, true);
    m.searches();
    m.line();
    m.cmd("Print\u{2026}", "p", CMD, Cmd::Print, live);
    m.cmd("Web Inspector", "i", CMD | NSEventModifierFlags::Option, Cmd::DevTools, live);
    m.line();
    m.system(concat!("About Pane ", env!("CARGO_PKG_VERSION")), "", CMD, sel!(orderFrontStandardAboutPanel:));
    m.m.clone()
}

/// The menu bar. Its menus are filled when they open: see `update`.
pub fn install(a: &App) {
    let bar = Maker::new(a, "");
    let n = NSApplication::sharedApplication(a.mtm);
    for name in ["Pane", "File", "Edit", "View", "History", "Bookmarks", "Window", "Help"] {
        let m = Maker::new(a, name);
        match name {
            "Edit" => {
                m.m.setAutoenablesItems(true);
                m.system("Undo", "z", CMD, sel!(undo:));
                m.system("Redo", "z", shift(), sel!(redo:));
                m.line();
                m.system("Cut", "x", CMD, sel!(cut:));
                m.system("Copy", "c", CMD, sel!(copy:));
                m.system("Paste", "v", CMD, sel!(paste:));
                m.system("Paste and Match Style", "v", shift() | NSEventModifierFlags::Option, sel!(pasteAsPlainText:));
                m.system("Delete", "", CMD, sel!(delete:));
                m.system("Select All", "a", CMD, sel!(selectAll:));
                m.line();
                m.cmd("Find in Page\u{2026}", "f", CMD, Cmd::Find, true);
                m.system("Find Next", "g", CMD, sel!(findNext:));
                m.system("Find Previous", "g", shift(), sel!(findPrevious:));
            }
            "Window" => {
                m.m.setAutoenablesItems(true);
                m.system("Minimize", "m", CMD, sel!(performMiniaturize:));
                m.system("Zoom", "", CMD, sel!(performZoom:));
                m.line();
                m.put("Show Next Tab", "\t", NSEventModifierFlags::Control, Act::Cmd(Cmd::NextTab), true);
                m.put("Show Previous Tab", "\u{19}", NSEventModifierFlags::Control | NSEventModifierFlags::Shift, Act::Cmd(Cmd::PrevTab), true);
                m.cmd("Search Tabs\u{2026}", "a", shift(), Cmd::Tabs, true);
                m.line();
                m.system("Bring All to Front", "", CMD, sel!(arrangeInFront:));
                n.setWindowsMenu(Some(&m.m));
            }
            "Help" => {
                m.act("Pane on GitHub", Act::Open(HOME.into()), true);
                n.setHelpMenu(Some(&m.m));
            }
            _ => {
                m.m.setDelegate(Some(ProtocolObject::from_ref(&*a.boss)));
                update(a, &m.m);
            }
        }
        bar.sub(name, &m);
    }
    n.setMainMenu(Some(&bar.m));
}

/// Fills a menu of the menu bar when it is about to open, or when a key looks for its entry.
pub fn update(a: &App, menu: &NSMenu) {
    let name = menu.title().to_string();
    let m = Maker::on(a, menu);
    let (live, private, page) = {
        let c = a.core.borrow();
        (c.tab().live, a.private, !c.tab().url.is_empty())
    };
    match name.as_str() {
        "Pane" => {
            m.system("About Pane", "", CMD, sel!(orderFrontStandardAboutPanel:));
            m.line();
            m.searches();
            m.shields();
            m.permissions();
            m.act("Clear Cookies and Site Data\u{2026}", Act::ClearData, true);
            m.act("Make Pane the Default Browser\u{2026}", Act::MakeDefault, !private);
            m.line();
            let services = NSMenu::initWithTitle(NSMenu::alloc(a.mtm), &NSString::from_str("Services"));
            let i = NSMenuItem::new(a.mtm);
            i.setTitle(&NSString::from_str("Services"));
            i.setSubmenu(Some(&services));
            m.m.addItem(&i);
            NSApplication::sharedApplication(a.mtm).setServicesMenu(Some(&services));
            m.line();
            m.system("Hide Pane", "h", CMD, sel!(hide:));
            m.system("Hide Others", "h", CMD | NSEventModifierFlags::Option, sel!(hideOtherApplications:));
            m.system("Show All", "", CMD, sel!(unhideAllApplications:));
            m.line();
            m.system("Quit Pane", "q", CMD, sel!(terminate:));
        }
        "File" => {
            m.tabs();
            m.cmd("Open Address\u{2026}", "l", CMD, Cmd::Address, true);
            m.line();
            m.cmd("Close Tab", "w", CMD, Cmd::CloseTab, true);
            m.system("Close Window", "w", shift(), sel!(performClose:));
            m.line();
            m.cmd("Print\u{2026}", "p", CMD, Cmd::Print, live);
        }
        "View" => {
            m.cmd("Reload This Page", "r", CMD, Cmd::Reload, page);
            m.line();
            m.zoom();
            m.line();
            m.vertical();
            m.cmd("Tab Menu", "a", shift(), Cmd::Tabs, true);
            m.line();
            m.engines();
            m.line();
            m.cmd("Web Inspector", "i", CMD | NSEventModifierFlags::Option, Cmd::DevTools, live);
            m.put("Enter Full Screen", "f", CMD | NSEventModifierFlags::Control, Act::Cmd(Cmd::Expand), true);
        }
        "History" => {
            m.cmd("Back", "[", CMD, Cmd::Back, a.core.borrow().can_go_back());
            m.cmd("Forward", "]", CMD, Cmd::Forward, a.core.borrow().tab().forward);
            // As in Safari, where the page has no use for these keys.
            for (k, c) in [("\u{F702}", Cmd::Back), ("\u{F703}", Cmd::Forward)] {
                let i = m.put("", k, CMD, Act::Cmd(c), true);
                i.setHidden(true);
                i.setAllowsKeyEquivalentWhenHidden(true);
            }
            m.cmd("Reopen Closed Tab", "t", shift(), Cmd::Reopen, !a.core.borrow().store.closed.is_empty());
            m.line();
            m.pages(a.core.borrow().store.history.iter().rev(), if private { "A private window keeps no history" } else { "Nothing here yet" });
            m.line();
            m.act("Clear History\u{2026}", Act::ClearHistory, !private);
        }
        "Bookmarks" => {
            m.mark();
            m.line();
            m.pages(a.core.borrow().store.bookmarks.iter().rev(), "No bookmarks yet");
        }
        _ => {}
    }
}

/// The right button on a tab.
pub fn for_tab(a: &App, i: usize) -> Option<Retained<NSMenu>> {
    let c = a.core.borrow();
    let t = c.tabs.get(i)?;
    let m = Maker::new(a, "Tab");
    m.act("Add to New Group\u{2026}", Act::NewGroup(t.id), true);
    let g = Maker::new(a, "Groups");
    for x in c.groups.iter().filter(|g| Some(g.id) != t.group) {
        g.act(&short(&x.name), Act::Join(t.id, Some(x.id)), true);
    }
    if g.m.numberOfItems() == 0 {
        g.info("No other groups");
    }
    m.sub("Add to Group", &g);
    m.act("Remove from Group", Act::Join(t.id, None), t.group.is_some());
    m.line();
    m.act("Duplicate", Act::Duplicate(t.id), !t.url.is_empty());
    m.line();
    m.act("Close", Act::CloseTab(t.id), true);
    m.act("Close Others", Act::CloseOthers(t.id), c.tabs.len() > 1);
    Some(m.m.clone())
}

/// The right button on the name of a group.
pub fn for_group(a: &App, i: usize) -> Option<Retained<NSMenu>> {
    let c = a.core.borrow();
    let g = c.groups.get(i)?;
    let m = Maker::new(a, "Group");
    m.act(if g.collapsed { "Unfold" } else { "Fold" }, Act::Fold(g.id), true);
    m.act("Rename\u{2026}", Act::RenameGroup(g.id), true);
    let k = Maker::new(a, "Colour");
    for (n, name) in GROUP_NAMES.iter().enumerate() {
        k.tick(name, Act::Colour(g.id, n as u8), usize::from(g.color) % 8 == n, true);
    }
    m.sub("Colour", &k);
    m.line();
    m.act("Ungroup", Act::Ungroup(g.id), true);
    m.act("Close Group", Act::CloseGroup(g.id), true);
    Some(m.m.clone())
}

/// The right button on a page in the reading engine.
pub fn for_reading(_: MainThreadMarker, id: TabId, link: Option<String>, sel: Option<String>, history: (bool, bool), url: &str) -> Retained<NSMenu> {
    let a = app().expect("a page has a window");
    let m = Maker::new(&a, "Page");
    if let Some(u) = &link {
        m.act("Open Link in New Tab", Act::OpenBeside(id, u.clone()), true);
        m.act("Copy Link", Act::Copy(u.clone()), true);
        m.line();
    }
    if let Some(s) = &sel {
        let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
        m.act("Copy", Act::Copy(s.replace("\r\n", "\n")), true);
        let few: String = one.chars().take(30).collect();
        m.act(&format!("Search for \u{201c}{few}{}\u{201d}", if few.len() < one.len() { "\u{2026}" } else { "" }), Act::Search(one.chars().take(500).collect()), true);
        m.line();
    }
    if link.is_none() && sel.is_none() {
        m.act("Back", Act::Cmd(Cmd::Back), history.0 || a.core.borrow().can_go_back());
        m.act("Forward", Act::Cmd(Cmd::Forward), history.1);
        m.act("Reload", Act::Cmd(Cmd::Reload), true);
        m.line();
        m.act("Copy Address", Act::Copy(url.into()), true);
        m.line();
    }
    m.engines();
    m.m.clone()
}

impl App {
    pub fn do_act(&self, act: Act) {
        match act {
            Act::Cmd(c) => self.run(c),
            Act::Open(u) => {
                let v = self.core.borrow_mut().open(&u);
                self.act(v);
                self.focus_page();
            }
            Act::OpenBeside(id, u) => self.open_beside(id, &u, false),
            Act::Search(s) => {
                let v = self.core.borrow_mut().open(&keys::search(&s));
                self.act(v);
            }
            Act::Copy(s) => super::copy(&s),
            Act::Reading => {
                {
                    let mut c = self.core.borrow_mut();
                    c.reading = !c.reading;
                    c.save();
                }
                self.changed();
            }
            Act::Shields => {
                {
                    let c = self.core.borrow();
                    c.shields.on.set(!c.shields.on.get());
                }
                self.reshield();
            }
            Act::ShieldSite => {
                {
                    let mut c = self.core.borrow_mut();
                    let here = site(&c.tab().url).to_string();
                    let s = c.store.sites.entry(here.clone()).or_default();
                    s.unshielded = !s.unshielded;
                    if s.unshielded {
                        c.shields.allow.borrow_mut().insert(here);
                    } else {
                        c.shields.allow.borrow_mut().remove(&here);
                    }
                    c.save();
                }
                self.reshield();
            }
            Act::Engine(name) => {
                keys::choose_search(name);
                self.core.borrow_mut().save();
            }
            Act::Permission(here, name, to) => {
                let mut c = self.core.borrow_mut();
                let p = &mut c.store.sites.entry(here).or_default().permissions;
                match to {
                    Some(k) => p.insert(name, k),
                    None => p.remove(&name),
                };
                c.save();
            }
            Act::ClearData => self.ask("Clear cookies and data of all sites?", "You will be signed out everywhere. Bookmarks, history and open tabs stay.", &["Cancel", "Clear"], |n| {
                if let Some(a) = app().filter(|_| n == 1) {
                    {
                        let mut c = a.core.borrow_mut();
                        c.forget_unfit();
                        c.save();
                    }
                    a.states.borrow_mut().clear();
                    a.clear_web_data();
                }
            }),
            Act::ClearHistory => self.ask("Clear the history?", "The list of closed tabs goes too. Bookmarks and open tabs stay.", &["Cancel", "Clear"], |n| {
                if let Some(a) = app().filter(|_| n == 1) {
                    {
                        let mut c = a.core.borrow_mut();
                        c.store.history.clear();
                        c.store.closed.clear();
                        c.save();
                    }
                    a.changed();
                }
            }),
            Act::ForgetClosed => self.core.borrow_mut().store.closed.clear(),
            Act::MakeDefault => {
                let me = NSBundle::mainBundle().bundleURL();
                for s in ["http", "https"] {
                    // The system asks the user itself.
                    NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(&me, &NSString::from_str(s), None);
                }
            }
            Act::Duplicate(id) => {
                let u = self.core.borrow().tabs.iter().find(|t| t.id == id).map(|t| t.url.clone());
                if let Some(u) = u {
                    self.open_beside(id, &u, true);
                }
            }
            Act::CloseTab(id) => self.close(&[id]),
            Act::CloseOthers(id) => {
                let v: Vec<TabId> = self.core.borrow().tabs.iter().map(|t| t.id).filter(|t| *t != id).collect();
                self.close(&v);
            }
            Act::NewGroup(id) => self.new_group(id),
            Act::Join(id, g) => self.to_group(id, g),
            Act::Fold(g) => {
                let i = self.core.borrow().groups.iter().position(|x| x.id == g);
                if let Some(i) = i {
                    self.fold(i);
                }
            }
            Act::RenameGroup(g) => {
                let name = self.core.borrow().groups.iter().find(|x| x.id == g).map(|x| x.name.clone()).unwrap_or_default();
                self.ask_text("Name of the group", "", &name, move |s| {
                    let (Some(a), Some(s)) = (app(), s.filter(|s| !s.trim().is_empty())) else { return };
                    if let Some(x) = a.core.borrow_mut().groups.iter_mut().find(|x| x.id == g) {
                        x.name = s.trim().chars().take(60).collect();
                    }
                    a.changed();
                });
            }
            Act::Colour(g, n) => {
                if let Some(x) = self.core.borrow_mut().groups.iter_mut().find(|x| x.id == g) {
                    x.color = n;
                }
                self.changed();
            }
            Act::Ungroup(g) => {
                {
                    let mut c = self.core.borrow_mut();
                    for t in c.tabs.iter_mut().filter(|t| t.group == Some(g)) {
                        t.group = None;
                    }
                    c.groups.retain(|x| x.id != g);
                }
                self.changed();
            }
            Act::CloseGroup(g) => {
                let v: Vec<TabId> = self.core.borrow().tabs.iter().filter(|t| t.group == Some(g)).map(|t| t.id).collect();
                self.close(&v);
            }
        }
    }

    fn close(&self, ids: &[TabId]) {
        for id in ids {
            let v = self.core.borrow_mut().close(*id);
            self.act(v);
        }
    }

    /// Blocking was switched: the open page loads again with it.
    fn reshield(&self) {
        self.tell_shields();
        let url = self.core.borrow().tab().url.clone();
        if let Some(w) = self.web(self.active()) {
            w.prepare(self, &url);
        }
        if self.core.borrow().tab().live {
            self.run(Cmd::Reload);
        }
        self.changed();
    }
}
