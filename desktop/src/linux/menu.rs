//! The tab menu, the main menu and the menus of the right button.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};

use super::frame::{icon, icon_button, label, path, tile};
use super::{with, App};
use crate::core::{Core, TabId};
use crate::keys::{self, Cmd};
use crate::shields::site;
use crate::tabs::{Icon, Line, Look, Pick};

// ---- The tab menu ----

/// Drawn from `Core::menu`, line by line. The search field stays the same widget while the lines around it
/// change, so that typing goes on.
pub struct TabMenu {
    pop: gtk::Popover,
    above: gtk::Box,
    search: gtk::Box,
    text: gtk::Text,
    below: gtk::Box,
    scroll: gtk::ScrolledWindow,
    /// The buttons of the lines that can be chosen, in order.
    rows: RefCell<Vec<(gtk::Button, Pick)>>,
    /// The one that Enter takes.
    at: Cell<Option<usize>>,
}

impl TabMenu {
    pub fn new() -> Self {
        let column = || gtk::Box::new(gtk::Orientation::Vertical, 0);
        let (above, below, all) = (column(), column(), column());
        let search = gtk::Box::builder().spacing(8).css_classes(["search"]).build();
        let text = gtk::Text::builder().placeholder_text("Search tabs").hexpand(true).build();
        text.update_property(&[gtk::accessible::Property::Label("Search tabs")]);
        let glass = icon(path::FIND, 16);
        glass.add_css_class("muted");
        search.append(&glass);
        search.append(&text);
        search.append(&label("Ctrl+Shift+A", "hint"));
        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(&below).build();
        all.append(&above);
        all.append(&search);
        all.append(&scroll);
        all.set_size_request(348, -1);
        let pop = gtk::Popover::builder().child(&all).has_arrow(false).halign(gtk::Align::Start).position(gtk::PositionType::Bottom).css_classes(["pop"]).build();
        pop.update_property(&[gtk::accessible::Property::Label("Tab menu")]);
        pop.connect_closed(|p| with(|a| {
            if let Some(b) = p.parent() {
                b.remove_css_class("open");
            }
            a.changed();
            if !a.ui.editing.get() {
                a.focus_page();
            }
        }));
        text.connect_changed(|t| {
            let q = t.text().to_string();
            with(|a| {
                a.core.borrow_mut().look.query = q;
                a.tab_menu.fill(a);
            });
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(|_, k, _, _| {
            let mut used = false;
            with(|a| used = a.tab_menu.key(a, k));
            if used { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        pop.add_controller(keys);
        TabMenu { pop, above, search, text, below, scroll, rows: RefCell::default(), at: Cell::new(None) }
    }

    pub fn is_open(&self) -> bool {
        self.pop.parent().is_some() && self.pop.is_visible()
    }

    pub fn toggle(&self, a: &App) {
        if self.is_open() {
            return self.pop.popdown();
        }
        {
            let mut c = a.core.borrow_mut();
            // What was folded stays so.
            c.look = Look { open: c.look.open, closed_folded: c.look.closed_folded, ..Look::default() };
        }
        self.text.set_text("");
        self.fill(a);
        let b = a.ui.tab_button();
        if self.pop.parent().is_some() {
            self.pop.unparent();
        }
        self.pop.set_parent(&b);
        b.add_css_class("open");
        // Everything but the list keeps its height; the list may go down to the end of the window and a bit more.
        self.scroll.set_max_content_height((a.ui.window.height() - 260).clamp(180, 640));
        self.pop.popup();
        if self.search.is_visible() {
            self.text.grab_focus();
        }
    }

    pub fn fill(&self, a: &App) {
        let lines = a.core.borrow().menu();
        let query = a.core.borrow().look.query.clone();
        let y = self.scroll.vadjustment().value();
        for b in [&self.above, &self.below] {
            while let Some(w) = b.first_child() {
                b.remove(&w);
            }
        }
        let has_search = lines.contains(&Line::Search);
        let turned = self.search.is_visible() != has_search;
        self.search.set_visible(has_search);
        // An empty list would still take some room.
        self.scroll.set_visible(has_search);
        let mut rows = Vec::new();
        let mut to = &self.above;
        for l in &lines {
            if *l == Line::Search {
                to = &self.below;
                continue;
            }
            let w = self.line(a, l, &mut rows);
            to.append(&w);
        }
        // While something is typed, Enter goes to the first page found.
        let first = lines.iter().filter(|l| l.pick().is_some()).position(|l| matches!(l, Line::Page { .. }));
        let at = if query.trim().is_empty() { self.at.get().filter(|i| *i < rows.len() && self.is_open() && !turned) } else { first };
        self.rows.replace(rows);
        self.light(at);
        let v = self.scroll.vadjustment();
        glib::idle_add_local_once(move || v.set_value(y));
        if !self.is_open() {
            return;
        }
        if !has_search {
            // The keyboard has to stay in the menu.
            if let Some(r) = self.rows.borrow().first() {
                r.0.grab_focus();
            }
        } else if !self.text.has_focus() {
            self.text.grab_focus_without_selecting();
        }
    }

    fn line(&self, a: &App, l: &Line, rows: &mut Vec<(gtk::Button, Pick)>) -> gtk::Widget {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let button = |class: &[&str], row: &gtk::Box| {
            let b = gtk::Button::builder().child(row).css_classes([&["line"], class].concat()).focus_on_click(false).build();
            b.update_property(&[gtk::accessible::Property::Label(&l.words())]);
            b
        };
        let mut keep = |b: &gtk::Button, p: Pick| {
            b.connect_clicked(move |_| with(|a| a.pick(p)));
            rows.push((b.clone(), p));
        };
        match l {
            Line::Do { icon: i, text, pick, on } => {
                let p = match i {
                    Icon::Vertical => path::VERTICAL,
                    Icon::Organize => path::ORGANIZE,
                    Icon::Spaces => path::SPACES,
                    Icon::Back => path::BACK,
                    Icon::Plus => path::PLUS,
                    Icon::Pen => path::PEN,
                    Icon::Bin => path::BIN,
                    Icon::None => "",
                };
                row.append(&icon(p, 18));
                row.append(&label(text, "words"));
                let b = button(&[], &row);
                b.set_sensitive(*on);
                if *on {
                    keep(&b, *pick);
                }
                b.upcast()
            }
            Line::Rule => gtk::Separator::new(gtk::Orientation::Horizontal).upcast(),
            Line::Search => gtk::Box::new(gtk::Orientation::Vertical, 0).upcast(),
            Line::Head { text, open, pick } => {
                let t = label(text, "words");
                t.set_hexpand(true);
                row.append(&t);
                row.append(&icon(if *open { path::UP } else { path::DOWN }, 16));
                let b = button(&["head"], &row);
                b.update_state(&[gtk::accessible::State::Expanded(Some(*open))]);
                keep(&b, *pick);
                b.upcast()
            }
            Line::Page { title, site, below, pick, extra, chosen } => {
                row.append(&tile(a, site));
                let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
                words.append(&label(title, "words"));
                words.append(&label(below, "below"));
                row.append(&words);
                let b = button(if *chosen { &["page", "chosen"] } else { &["page"] }, &row);
                b.set_tooltip_text(Some(title));
                keep(&b, *pick);
                let over = gtk::Overlay::builder().child(&b).build();
                if let Some(e) = *extra {
                    let (x, _) = icon_button(path::CROSS, 14, if matches!(e, Pick::CloseTab(_)) { "Close tab" } else { "Close this workspace" });
                    x.add_css_class("x");
                    (x.set_halign(gtk::Align::End), x.set_margin_end(8));
                    x.connect_clicked(move |_| with(|a| a.pick(e)));
                    over.add_overlay(&x);
                }
                over.upcast()
            }
            Line::Note(t) => label(t, "note").upcast(),
        }
    }

    fn light(&self, at: Option<usize>) {
        self.at.set(at);
        for (i, (b, _)) in self.rows.borrow().iter().enumerate() {
            if Some(i) != at {
                b.remove_css_class("at");
                continue;
            }
            b.add_css_class("at");
            // Tells a screen reader which line is meant, while the text keeps the keyboard.
            self.text.update_relation(&[gtk::accessible::Relation::ActiveDescendant(b.upcast_ref())]);
            if let Some(r) = b.compute_bounds(&self.below) {
                self.scroll.vadjustment().clamp_page(r.y().into(), (r.y() + r.height()).into());
            }
        }
    }

    fn key(&self, a: &App, k: gdk::Key) -> bool {
        let n = self.rows.borrow().len();
        match k {
            gdk::Key::Down | gdk::Key::Up if n > 0 => {
                self.light(Some(match (self.at.get(), k == gdk::Key::Down) {
                    // The commands above the field are reached by going up.
                    (None, true) => self.rows.borrow().iter().position(|r| matches!(r.1, Pick::FoldOpen)).unwrap_or(0),
                    (None, false) => n - 1,
                    (Some(i), true) => (i + 1) % n,
                    (Some(i), false) => (i + n - 1) % n,
                }));
            }
            gdk::Key::Return | gdk::Key::KP_Enter => {
                let Some(p) = self.at.get().and_then(|i| self.rows.borrow().get(i).map(|r| r.1)) else { return false };
                a.pick(p);
            }
            _ => return false,
        }
        true
    }

    pub fn close(&self) {
        self.pop.popdown();
    }

    /// Before the window goes.
    pub fn leave(&self) {
        if self.pop.parent().is_some() {
            self.pop.unparent();
        }
    }
}

// ---- Menus of commands ----

/// The commands that menus name, by a word each.
const WORDS: [(&str, Cmd); 18] = [
    ("new-tab", Cmd::NewTab), ("private", Cmd::NewPrivate), ("reopen", Cmd::Reopen), ("bookmark", Cmd::Bookmark), ("find", Cmd::Find), ("print", Cmd::Print), ("inspect", Cmd::DevTools),
    ("zoom-in", Cmd::ZoomIn), ("zoom-out", Cmd::ZoomOut), ("zoom-reset", Cmd::ZoomReset), ("full", Cmd::Full), ("back", Cmd::Back), ("forward", Cmd::Forward), ("reload", Cmd::Reload),
    ("vertical", Cmd::VerticalTabs), ("expand", Cmd::Expand), ("tabs", Cmd::Tabs), ("address", Cmd::Address),
];

/// Everything menus can do.
pub fn actions(a: &App) {
    let w = &a.ui.window;
    let text = |name: &str, f: fn(&App, &str)| {
        let x = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
        x.connect_activate(move |_, v| {
            let s = v.and_then(|v| v.get::<String>()).unwrap_or_default();
            with(|a| f(a, &s));
        });
        w.add_action(&x);
    };
    for (word, c) in WORDS {
        let x = gio::SimpleAction::new(word, None);
        x.connect_activate(move |_, _| with(|a| a.run(c)));
        w.add_action(&x);
    }
    text("open", |a, u| a.tell(|c| c.open(u)));
    text("open-behind", |a, u| a.tell(|c| { let id = c.tab().id; c.open_behind(id, u) }));
    text("copy", |a, t| a.ui.window.clipboard().set_text(t));
    text("search", |a, name| {
        keys::choose_search(name);
        a.core.borrow_mut().save();
    });
    let plain = |name: &str, f: fn(&App)| {
        let x = gio::SimpleAction::new(name, None);
        x.connect_activate(move |_, _| with(|a| f(a)));
        w.add_action(&x);
    };
    plain("clear", |a| a.ask("Clear cookies and all that sites have stored?", "You will be signed out everywhere. Bookmarks, history and tabs stay.", "Cancel", "Clear", |a, yes| {
        if yes == Some(true) {
            a.clear();
        }
    }));
    plain("about", |a| {
        gtk::AboutDialog::builder().program_name("Pane").version(env!("CARGO_PKG_VERSION")).logo_icon_name("pane").comments("A small, private web browser.\nPages to read are shown by its own reading engine, all others by WebKitGTK.").license_type(gtk::License::MitX11).transient_for(&a.ui.window).modal(true).build().present();
    });
    let switch = |name: &str, f: fn(&App, bool)| {
        let x = gio::SimpleAction::new_stateful(name, None, &false.to_variant());
        x.connect_activate(move |x, _| {
            let on = !x.state().and_then(|s| s.get::<bool>()).unwrap_or(false);
            x.set_state(&on.to_variant());
            with(|a| f(a, on));
        });
        w.add_action(&x);
    };
    switch("sidebar", |a, _| a.run(Cmd::VerticalTabs));
    switch("reading", |a, on| {
        let mut c = a.core.borrow_mut();
        c.reading = on;
        c.save();
        drop(c);
        a.changed();
    });
    switch("block", |a, on| {
        a.shields().on.set(on);
        a.guard_again();
        a.run(Cmd::Reload);
    });
    switch("block-here", |a, on| {
        let here = site(&a.core.borrow().tab().url).to_string();
        if here.is_empty() {
            return;
        }
        a.core.borrow_mut().store.sites.entry(here.clone()).or_default().unshielded = !on;
        let s = a.shields();
        if on { s.allow.borrow_mut().remove(&here); } else { s.allow.borrow_mut().insert(here); }
        a.guard_again();
        a.run(Cmd::Reload);
    });
    let x = gio::SimpleAction::new_stateful("search-with", Some(glib::VariantTy::STRING), &keys::search_name().to_variant());
    x.connect_activate(|x, v| {
        let Some(v) = v else { return };
        x.set_state(v);
        keys::choose_search(&v.get::<String>().unwrap_or_default());
        with(|a| a.core.borrow_mut().save());
    });
    w.add_action(&x);
}

fn item(text: &str, action: &str, key: &str) -> gio::MenuItem {
    // An underline would mark a letter to press.
    let i = gio::MenuItem::new(Some(&text.replace('_', "__")), Some(&format!("win.{action}")));
    if !key.is_empty() {
        i.set_attribute_value("accel", Some(&key.to_variant()));
    }
    i
}

fn item_for(text: &str, action: &str, what: &str) -> gio::MenuItem {
    let i = gio::MenuItem::new(Some(&text.replace('_', "__")), None);
    i.set_action_and_target_value(Some(&format!("win.{action}")), Some(&what.to_variant()));
    i
}

fn short(t: &str, n: usize) -> String {
    let one = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n { one } else { one.chars().take(n - 1).chain(['\u{2026}']).collect() }
}

fn section(m: &gio::Menu, items: &[gio::MenuItem]) {
    let s = gio::Menu::new();
    items.iter().for_each(|i| s.append_item(i));
    m.append_section(None, &s);
}

fn main_model(a: &App, c: &Core) -> gio::Menu {
    let url = c.tab().url.clone();
    let on = |name: &str, v: glib::Variant| {
        if let Some(x) = a.ui.window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            x.set_state(&v);
        }
    };
    let can = |name: &str, yes: bool| {
        if let Some(x) = a.ui.window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            x.set_enabled(yes);
        }
    };
    let has = !url.is_empty();
    let web = url.starts_with("http");
    on("sidebar", c.vertical.to_variant());
    on("reading", c.reading.to_variant());
    on("block", c.shields.on.get().to_variant());
    on("block-here", (web && !c.shields.allow.borrow().contains(site(&url))).to_variant());
    on("search-with", keys::search_name().to_variant());
    can("block-here", web && c.shields.on.get());
    can("reopen", !c.store.closed.is_empty());
    can("bookmark", has);
    can("find", has);
    can("print", has);
    can("inspect", has);
    can("full", web && c.reading);

    let m = gio::Menu::new();
    section(&m, &[item("New tab", "new-tab", "<Ctrl>t"), item("New private window", "private", "<Ctrl><Shift>n"), item("Reopen closed tab", "reopen", "<Ctrl><Shift>t")]);

    let s = gio::Menu::new();
    s.append_item(&item("Vertical tabs", "sidebar", "<Ctrl><Shift>e"));
    let kept = c.store.bookmarks.iter().any(|b| b.url == url);
    s.append_item(&item(if kept { "Remove this bookmark" } else { "Bookmark this page" }, "bookmark", "<Ctrl>d"));
    let list = |name: &str, none: &str, v: Vec<&crate::store::Page>| {
        let l = gio::Menu::new();
        if v.is_empty() {
            // No such action: the line is there to be read only.
            l.append(Some(none), Some("win.nothing"));
        }
        for p in v {
            l.append_item(&item_for(&short(if p.title.is_empty() { &p.url } else { &p.title }, 48), "open", &p.url));
        }
        s.append_submenu(Some(name), &l);
    };
    list("Bookmarks", "No bookmarks yet", c.store.bookmarks.iter().rev().take(20).collect());
    list("History", "Nothing visited yet", c.store.history.iter().rev().take(20).collect());
    m.append_section(None, &s);

    let s = gio::Menu::new();
    s.append_item(&item("Find in page", "find", "<Ctrl>f"));
    let z = gio::Menu::new();
    for (t, x, k) in [("Larger", "zoom-in", "<Ctrl>plus"), ("Smaller", "zoom-out", "<Ctrl>minus"), ("As it was", "zoom-reset", "<Ctrl>0")] {
        z.append_item(&item(t, x, k));
    }
    s.append_submenu(Some(&format!("Zoom ({}%)", (c.tab().zoom * 100.0).round())), &z);
    s.append_item(&item("Full screen", "expand", "F11"));
    s.append_item(&item("Print", "print", "<Ctrl>p"));
    m.append_section(None, &s);

    let s = gio::Menu::new();
    let reads = c.tab().kind == crate::core::Kind::Press && c.tab().live;
    s.append_item(&item(if reads { "Open this site with WebKit" } else { "Open this site with the reading engine" }, "full", "F8"));
    s.append_item(&item("Low-memory reading engine", "reading", ""));
    s.append_item(&item("Block ads and trackers", "block", ""));
    s.append_item(&item(&if web { format!("Block them on {}", short(site(&url), 30)) } else { "Block them on this site".into() }, "block-here", ""));
    let e = gio::Menu::new();
    for (n, _) in keys::SEARCHES {
        e.append_item(&item_for(n, "search-with", n));
    }
    s.append_submenu(Some("Search with"), &e);
    m.append_section(None, &s);

    section(&m, &[item("Clear cookies and data\u{2026}", "clear", ""), item("Developer tools", "inspect", "F12"), item("About Pane", "about", "")]);
    m
}

/// Shows a menu that is made anew each time, and goes when it is closed. `on` needs a layout of its own, which
/// keeps the menu at its size.
fn popup(m: &gio::Menu, on: &impl IsA<gtk::Widget>, at: Option<(f64, f64)>) {
    let p = gtk::PopoverMenu::from_model_full(m, gtk::PopoverMenuFlags::NESTED);
    p.set_has_arrow(false);
    p.set_parent(on);
    on.add_css_class("open");
    match at {
        Some((x, y)) => {
            p.set_halign(gtk::Align::Start);
            p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        }
        None => p.set_halign(gtk::Align::End),
    }
    p.connect_closed(|p| {
        if std::env::var_os("PANE_DEBUG").is_some() { eprintln!("DEBUG menu closed"); }
        let p = p.clone();
        if let Some(b) = p.parent() {
            b.remove_css_class("open");
        }
        // The line that was pressed runs after this.
        glib::idle_add_local_once(move || p.unparent());
    });
    p.popup();
    if std::env::var_os("PANE_DEBUG").is_some() { eprintln!("DEBUG menu {} {}", p.is_visible(), p.is_mapped()); }
}

pub fn main_menu(a: &App) {
    let m = main_model(a, &a.core.borrow());
    popup(&m, &a.ui.more, None);
}

/// The right button on a page of the reading engine.
pub fn page_menu(on: &gtk::Box, x: f64, y: f64, link: Option<String>, chosen: Option<String>, url: &str) {
    let m = gio::Menu::new();
    if let Some(u) = &link {
        section(&m, &[item_for("Open link in new tab", "open-behind", u), item_for("Copy link", "copy", u)]);
    }
    if let Some(t) = &chosen {
        let one = short(t, 500);
        section(&m, &[item_for("Copy", "copy", t), item_for(&format!("Search for \u{201c}{}\u{201d}", short(t, 30)), "open", &keys::search(&one))]);
    }
    if link.is_none() && chosen.is_none() {
        section(&m, &[item("Back", "back", "<Alt>Left"), item("Forward", "forward", "<Alt>Right"), item("Reload", "reload", "<Ctrl>r")]);
    }
    section(&m, &[item_for("Copy address of this page", "copy", url), item("Open this site with WebKit", "full", "F8")]);
    with(|a| {
        for (n, yes) in [("full", true), ("reload", true)] {
            if let Some(x) = a.ui.window.lookup_action(n).and_downcast::<gio::SimpleAction>() {
                x.set_enabled(yes);
            }
        }
    });
    popup(&m, on, Some((x, y)));
}

/// The right button on a tab.
pub fn tab_menu(on: &gtk::Widget, x: f64, y: f64, id: TabId) {
    let m = gio::Menu::new();
    section(&m, &[item("New tab", "new-tab", "<Ctrl>t"), item("Reopen closed tab", "reopen", "<Ctrl><Shift>t"), item("Search tabs", "tabs", "<Ctrl><Shift>a")]);
    let mine = |name: &str, f: fn(&App, TabId)| {
        with(|a| {
            // Made again for each tab, so that it is about the one that was pressed.
            let x = gio::SimpleAction::new(name, None);
            x.connect_activate(move |_, _| with(|a| f(a, id)));
            a.ui.window.add_action(&x);
        });
    };
    mine("close-this", |a, id| a.tell(|c| c.close(id)));
    mine("close-others", |a, id| {
        let ids: Vec<TabId> = a.core.borrow().tabs.iter().map(|t| t.id).filter(|t| *t != id).collect();
        for t in ids {
            a.tell(|c| c.close(t));
        }
    });
    mine("twice", |a, id| {
        let url = a.core.borrow().tabs.iter().find(|t| t.id == id).map(|t| t.url.clone()).unwrap_or_default();
        if !url.is_empty() {
            a.tell(|c| c.open_behind(id, &url));
        }
    });
    section(&m, &[item("Duplicate tab", "twice", ""), item("Close tab", "close-this", "<Ctrl>w"), item("Close other tabs", "close-others", "")]);
    popup(&m, on, Some((x, y)));
}

/// Asks for the name of a workspace.
pub fn ask_name(a: &App, now: &str) {
    let e = gtk::Entry::builder().text(now).width_chars(30).activates_default(true).build();
    e.update_property(&[gtk::accessible::Property::Label("Name of the workspace")]);
    let field = e.clone();
    question(a, "What is this workspace for?", "", Some(&field), "Cancel", "Save", move |a, yes| {
        if yes == Some(true) {
            a.tell(|c| c.name_space(&e.text()));
        }
    });
}

/// A small window with a question. The answer is nothing when it is closed.
pub fn question(a: &App, what: &str, more: &str, field: Option<&gtk::Entry>, no: &str, yes: &str, then: impl FnOnce(&App, Option<bool>) + 'static) {
    let w = gtk::Window::builder().title(what).transient_for(&a.ui.window).modal(true).resizable(false).css_classes(["ask"]).accessible_role(gtk::AccessibleRole::AlertDialog).build();
    // No bar with a title: the question says it all.
    w.set_titlebar(Some(&gtk::Box::builder().visible(false).build()));
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).width_request(340).margin_top(20).margin_bottom(16).margin_start(20).margin_end(20).build();
    let text = |t: &str, class: &str| gtk::Label::builder().label(t).xalign(0.0).wrap(true).wrap_mode(pango::WrapMode::WordChar).max_width_chars(48).css_classes([class]).build();
    all.append(&text(what, "question"));
    if !more.is_empty() {
        all.append(&text(more, "muted"));
    }
    if let Some(f) = field {
        all.append(f);
    }
    let row = gtk::Box::builder().spacing(8).halign(gtk::Align::End).margin_top(6).build();
    let then = Rc::new(RefCell::new(Some(then)));
    let answer = move |v: Option<bool>| {
        // Taken out first: closing the window comes here once more.
        let t = then.borrow_mut().take();
        if let Some(t) = t {
            with(|a| t(a, v));
        }
    };
    for (t, v) in [(no, false), (yes, true)] {
        let b = gtk::Button::with_label(t);
        // What is typed is confirmed with Enter; what a page asks for is not.
        let main = v == field.is_some();
        if v {
            b.add_css_class("suggested-action");
        }
        let (w1, answer) = (w.downgrade(), answer.clone());
        b.connect_clicked(move |_| {
            answer(Some(v));
            if let Some(w) = w1.upgrade() {
                w.close();
            }
        });
        row.append(&b);
        if main {
            w.set_default_widget(Some(&b));
            if field.is_none() {
                gtk::prelude::GtkWindowExt::set_focus(&w, Some(&b));
            }
        }
    }
    all.append(&row);
    w.set_child(Some(&all));
    w.connect_close_request(move |_| {
        answer(None);
        glib::Propagation::Proceed
    });
    let k = gtk::EventControllerKey::new();
    let w1 = w.downgrade();
    k.connect_key_pressed(move |_, k, _, _| {
        if let (gdk::Key::Escape, Some(w)) = (k, w1.upgrade()) {
            w.close();
        }
        glib::Propagation::Proceed
    });
    w.add_controller(k);
    w.present();
}
