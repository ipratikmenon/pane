//! Pane's window on Linux: GTK 4 around it, WebKitGTK for the pages, `press` for those to read.

mod frame;
mod menu;
mod once;
mod reader;
mod rules;
mod web;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::os::fd::IntoRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use webkit6::prelude::*;

use crate::core::{Core, Do, Kind, TabId};
use crate::keys::{self, to_url, Cmd};
use crate::shields::{self, site, Shields};
use crate::tabs::Pick;
use crate::Options;
use frame::Frame;
use reader::{Ask, Reader};
use web::{Engine, Web};

/// The desktop finds the name and icon of the window by this: see `pane.desktop`.
const ID: &str = "pane.browser";

enum View {
    Web(Rc<Web>),
    Press(Rc<Reader>),
}

pub struct App {
    pub core: RefCell<Core>,
    pub ui: Frame,
    pub tab_menu: menu::TabMenu,
    pub dark: Cell<bool>,
    pub downloads: Cell<u32>,
    app: gtk::Application,
    data: PathBuf,
    private: bool,
    views: RefCell<HashMap<TabId, View>>,
    /// Since when a tab with a view is out of sight.
    hidden: RefCell<HashMap<TabId, Instant>>,
    engine: OnceCell<Rc<Engine>>,
    guard: OnceCell<Sender<Ask>>,
    /// The view that a page has just opened with a script, for the tab about to be made.
    given: RefCell<Option<Rc<Web>>>,
    icons: RefCell<HashMap<String, Option<gdk::Texture>>>,
    todo: RefCell<VecDeque<Do>>,
    acting: Cell<bool>,
    stale: Cell<bool>,
    asking: Cell<bool>,
    done: Cell<bool>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// The browser, for all that GTK and the pages call. Does nothing once it has ended.
fn with(f: impl FnOnce(&App)) {
    if let Some(a) = APP.with_borrow(Clone::clone) {
        f(&a);
    }
}

pub fn run(o: Options) {
    if let Some(dir) = std::env::var_os(rules::HELPER) {
        std::process::exit(i32::from(rules::make(Path::new(&dir)).is_err()));
    }
    if !o.private {
        // What is in it is nobody else's business.
        let _ = std::fs::set_permissions(&o.data, std::fs::Permissions::from_mode(0o700));
    }
    let _lock = if o.private { None } else {
        match once::first(&o.data, o.open.as_deref()) {
            once::Start::First(l) => Some(l),
            once::Start::Told => return,
        }
    };
    glib::set_prgname(Some("pane"));
    glib::set_application_name("Pane");
    // One window for each program. Which program has which folder is settled above.
    let app = gtk::Application::builder().application_id(ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let o = RefCell::new(Some(o));
    app.connect_activate(move |app| {
        if let Some(o) = o.take() {
            open(app, o);
        }
    });
    app.run_with_args::<&str>(&[]);
    APP.take();
}

fn open(app: &gtk::Application, o: Options) {
    gtk::Window::set_default_icon_name("pane");
    let core = Core::new(o.data.clone(), o.private);
    let a = Rc::new(App {
        core: RefCell::new(core), ui: Frame::new(app, o.private), tab_menu: menu::TabMenu::new(), dark: Cell::new(false), downloads: Cell::new(0), app: app.clone(), data: o.data.clone(), private: o.private,
        views: RefCell::default(), hidden: RefCell::default(), engine: OnceCell::new(), guard: OnceCell::new(), given: RefCell::default(), icons: RefCell::default(), todo: RefCell::default(), acting: Cell::new(false),
        stale: Cell::new(false), asking: Cell::new(false), done: Cell::new(false),
    });
    APP.set(Some(a.clone()));
    a.follow_light();
    a.ui.listen();
    menu::actions(&a);

    let keys = gtk::EventControllerKey::new();
    // Before the page gets them.
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(|_, k, code, m| {
        let mut used = false;
        with(|a| used = a.key(k, code, m));
        if std::env::var_os("PANE_DEBUG").is_some() { eprintln!("DEBUG key {k:?} {code} {m:?} {used}"); }
        if used { glib::Propagation::Stop } else { glib::Propagation::Proceed }
    });
    a.ui.window.add_controller(keys);
    a.ui.window.connect_close_request(|_| {
        with(|a| a.end());
        glib::Propagation::Proceed
    });
    a.ui.window.connect_fullscreened_notify(|w| {
        let on = w.is_fullscreen();
        with(|a| a.ui.fill(on));
    });
    on_signal();


    let v = a.core.borrow_mut().start(o.open.as_deref());
    a.ui.window.present();
    a.act(v);
    if a.core.borrow().tab().url.is_empty() {
        a.act(vec![Do::Field]);
    }

    glib::timeout_add_local(Duration::from_secs(30), || {
        with(|a| {
            a.core.borrow_mut().save();
            a.rest();
        });
        glib::ControlFlow::Continue
    });
    if !a.private {
        glib::timeout_add_local_once(Duration::from_secs(1), || with(|a| a.update_lists()));
    }
}

static PIPE: AtomicI32 = AtomicI32::new(-1);

/// The system wants the program to end, at the end of the session for one: save first. All that is allowed in
/// a handler is to write to a pipe; a thread hears it at the other end.
fn on_signal() {
    extern "C" fn told(_: libc::c_int) {
        // SAFETY: `write` may be called here, and the number is that of the pipe or of nothing.
        unsafe { libc::write(PIPE.load(Relaxed), [1u8].as_ptr().cast(), 1) };
    }
    let Ok((mut there, here)) = std::io::pipe() else { return };
    PIPE.store(here.into_raw_fd(), Relaxed);
    for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler does only what one may.
        unsafe { libc::signal(s, told as *const () as libc::sighandler_t) };
    }
    std::thread::spawn(move || {
        let _ = there.read_exact(&mut [0]);
        glib::MainContext::default().invoke(|| with(|a| a.act(vec![Do::Quit])));
    });
}

impl App {
    /// Lets the core decide, and does what it says.
    pub fn tell(&self, f: impl FnOnce(&mut Core) -> Vec<Do>) {
        let v = f(&mut self.core.borrow_mut());
        self.act(v);
    }

    pub fn run(&self, c: Cmd) {
        match c {
            Cmd::Menu => menu::main_menu(self),
            c => self.tell(|core| core.run(c)),
        }
    }

    /// A line of the tab menu.
    pub fn pick(&self, p: Pick) {
        if !Core::stays(p) {
            self.tab_menu.close();
        }
        self.tell(|c| c.pick(p));
    }

    /// In order, also when one of them makes a page or a widget call again.
    pub fn act(&self, v: Vec<Do>) {
        self.todo.borrow_mut().extend(v);
        if self.acting.replace(true) {
            return;
        }
        loop {
            let Some(d) = self.todo.borrow_mut().pop_front() else { break };
            self.carry_out(d);
        }
        self.acting.set(false);
    }

    fn carry_out(&self, d: Do) {
        match d {
            Do::Load { tab, kind: Kind::Web, url } => {
                if let Some(w) = self.given.take() {
                    // Its page is on the way already.
                    self.put(tab, &w.view);
                    self.views.borrow_mut().insert(tab, View::Web(w));
                    return;
                }
                let w = match self.web(tab) {
                    Some(w) => w,
                    None => {
                        self.take_away(tab);
                        let w = Web::new(self, self.engine(), tab, None);
                        self.put(tab, &w.view);
                        self.views.borrow_mut().insert(tab, View::Web(w.clone()));
                        w
                    }
                };
                w.go(self, self.engine(), &url);
            }
            Do::Load { tab, kind: Kind::Press, url } => {
                let r = match self.reader(tab) {
                    Some(r) => r,
                    None => {
                        self.take_away(tab);
                        let r = Reader::new(self, tab);
                        self.put(tab, &r.root);
                        self.views.borrow_mut().insert(tab, View::Press(r.clone()));
                        r
                    }
                };
                r.go(self, &url);
            }
            Do::Show(tab) => self.show(tab),
            Do::End(tab) => self.take_away(tab),
            Do::Back(tab) => self.on(tab, |w| w.view.go_back(), |r| r.back(self)),
            Do::Forward(tab) => self.on(tab, |w| w.view.go_forward(), |r| r.forward(self)),
            Do::Reload(tab) => {
                let url = self.core.borrow().tabs.iter().find(|t| t.id == tab).map(|t| t.url.clone()).unwrap_or_default();
                self.on(tab, |w| w.reload(&url), |r| r.reload(self));
            }
            Do::Stop(tab) => self.on(tab, |w| w.view.stop_loading(), |r| r.stop(self)),
            Do::Zoom(tab, z) => self.on(tab, |w| w.view.set_zoom_level(z), |r| r.zoom(z)),
            Do::Field => {
                self.ui.address.grab_focus();
            }
            Do::Find => self.ui.find_open(),
            Do::TabMenu => self.tab_menu.toggle(self),
            Do::NameSpace(now) => menu::ask_name(self, &now),
            Do::Changed => self.changed(),
            Do::Private => {
                let Ok(me) = std::env::current_exe() else { return };
                let r = std::process::Command::new(me).args(["--private", "--search", keys::search_name(), "--data"]).arg(&self.data).spawn();
                match r {
                    // Somebody has to hear that it ended.
                    Ok(mut c) => drop(std::thread::spawn(move || c.wait())),
                    Err(e) => self.ui.notice(&format!("The private window did not open: {e}"), None),
                }
            }
            Do::FullScreen => if self.ui.window.is_fullscreen() { self.ui.window.unfullscreen() } else { self.ui.window.fullscreen() },
            Do::Print => {
                let id = self.core.borrow().tab().id;
                self.on(id, |w| {
                    webkit6::PrintOperation::new(&w.view).run_dialog(Some(&self.ui.window));
                }, |_| self.ui.notice("The reading engine cannot print. Press F8 to open the page with WebKit first", None));
            }
            Do::Inspect => {
                let id = self.core.borrow().tab().id;
                self.on(id, |w| if let Some(i) = w.view.inspector() { i.show() }, |_| self.ui.notice("Developer tools are part of WebKit. Press F8 to open the page with it first", None));
            }
            Do::Quit => self.ui.window.close(),
        }
    }

    fn end(&self) {
        if !self.done.replace(true) {
            self.core.borrow_mut().save();
            self.tab_menu.leave();
            self.app.quit();
        }
    }

    // ---- Views ----

    pub fn web(&self, id: TabId) -> Option<Rc<Web>> {
        if let Some(View::Web(w)) = self.views.borrow().get(&id) { Some(w.clone()) } else { None }
    }

    pub fn reader(&self, id: TabId) -> Option<Rc<Reader>> {
        if let Some(View::Press(r)) = self.views.borrow().get(&id) { Some(r.clone()) } else { None }
    }

    fn on(&self, id: TabId, web: impl FnOnce(&Web), press: impl FnOnce(&Reader)) {
        if let Some(w) = self.web(id) {
            web(&w);
        } else if let Some(r) = self.reader(id) {
            press(&r);
        }
    }

    fn put(&self, id: TabId, w: &impl IsA<gtk::Widget>) {
        self.ui.pages.add_named(w, Some(&id.to_string()));
    }

    fn take_away(&self, id: TabId) {
        self.hidden.borrow_mut().remove(&id);
        let v = self.views.borrow_mut().remove(&id);
        let w = match &v {
            Some(View::Web(w)) => w.view.clone().upcast::<gtk::Widget>(),
            Some(View::Press(r)) => {
                r.stop(self);
                r.root.clone().upcast()
            }
            None => return,
        };
        self.ui.pages.remove(&w);
        press::mem::tidy();
    }

    fn show(&self, id: TabId) {
        let now = Instant::now();
        {
            let mut h = self.hidden.borrow_mut();
            for v in self.views.borrow().keys() {
                h.entry(*v).or_insert(now);
            }
            h.remove(&id);
        }
        if self.ui.finding() {
            self.find_end();
        }
        self.ui.hint("");
        let there = self.views.borrow().contains_key(&id);
        self.ui.pages.set_visible_child_name(&if there { id.to_string() } else { "empty".into() });
        if let Some(r) = self.reader(id) {
            r.wake();
        }
        // Not away from what the user is typing.
        if !self.ui.editing.get() && !self.tab_menu.is_open() {
            self.focus_page();
        }
    }

    pub fn focus_page(&self) {
        let id = self.core.borrow().tab().id;
        if !self.views.borrow().contains_key(&id) {
            return gtk::prelude::GtkWindowExt::set_focus(&self.ui.window, None::<&gtk::Widget>);
        }
        self.on(id, |w| { w.view.grab_focus(); }, |r| { r.area.grab_focus(); });
    }

    /// A script opens a window. It gets a tab, and stays in touch with the page: signing in needs that.
    pub fn open_from(&self, from: &webkit6::WebView) -> Option<gtk::Widget> {
        // The number is known only when the tab is there, and the tab needs the view.
        let id = { let c = self.core.borrow(); if c.tab().url.is_empty() { c.tab().id } else { c.next_id() } };
        let w = Web::new(self, self.engine(), id, Some(from));
        self.given.replace(Some(w.clone()));
        self.tell(|c| c.open("about:blank"));
        self.given.take();
        Some(w.view.clone().upcast())
    }

    /// Lets go of pages that nobody has looked at for long.
    fn rest(&self) {
        let secs = |name: &str, or: u64| Duration::from_secs(std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or));
        let long = secs("PANE_REST_AFTER", 20 * 60);
        let old: Vec<(TabId, Duration)> = self.hidden.borrow().iter().map(|(id, t)| (*id, t.elapsed())).collect();
        for (id, for_) in old {
            if let Some(r) = self.reader(id) {
                if for_ > long { self.let_go(id) } else if for_ > Duration::from_secs(60) { r.sleep() }
            } else if let (Some(w), true, 0) = (self.web(id), for_ > long, self.downloads.get()) {
                w.idle(move |idle| with(|a| {
                    // The user may have come back while the page was asked.
                    if idle && a.hidden.borrow().contains_key(&id) {
                        a.let_go(id);
                    }
                }));
            }
        }
    }

    fn let_go(&self, id: TabId) {
        self.core.borrow_mut().unload(id);
        self.take_away(id);
        self.changed();
    }

    // ---- What all pages share ----

    pub fn engine(&self) -> &Rc<Engine> {
        self.engine.get_or_init(|| Engine::new(&self.data, self.private))
    }

    pub fn engine_ready(&self, f: Option<webkit6::UserContentFilter>) {
        if let Some(e) = self.engine.get() {
            e.ready(self, f);
        }
    }

    pub fn shields(&self) -> Rc<Shields> {
        self.core.borrow().shields.clone()
    }

    /// The thread that answers for the reading engine.
    pub fn guard(&self) -> Sender<Ask> {
        let g = self.guard.get_or_init(|| reader::guard(self.data.join("filters")));
        self.guard_again();
        g.clone()
    }

    /// Tells it what the user has set.
    pub fn guard_again(&self) {
        let Some(g) = self.guard.get() else { return };
        let s = self.shields();
        let hidden = s.hidden.borrow().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let allow = s.allow.borrow().iter().cloned().collect();
        let _ = g.send(Ask::Set(s.on.get(), allow, hidden));
    }

    /// Fetches new lists when those here are old, in a process of its own, and turns to them.
    fn update_lists(&self) {
        let filters = self.data.join("filters");
        let old = shields::is_stale(&filters);
        if !old && !rules::missing(&filters) {
            return;
        }
        let Ok(me) = std::env::current_exe() else { return };
        std::thread::spawn(move || {
            let ran = |c: &mut std::process::Command| c.status().is_ok_and(|s| s.success());
            if old && !ran(std::process::Command::new(&me).arg("--update-filters").arg(&filters)) {
                return;
            }
            let load = || glib::MainContext::default().invoke(|| with(|a| {
                let filters = a.data.join("filters");
                a.shields().load(&filters);
                if let Some(g) = a.guard.get() {
                    let _ = g.send(Ask::Load);
                }
                if let Some(e) = a.engine.get() {
                    e.load_filter(&a.data, a.private);
                }
            }));
            load();
            if ran(std::process::Command::new(&me).env(rules::HELPER, &filters)) {
                load();
            }
        });
    }

    pub fn clear(&self) {
        {
            let mut c = self.core.borrow_mut();
            c.forget_unfit();
            c.save();
        }
        self.icons.borrow_mut().clear();
        if !self.private {
            let _ = std::fs::remove_dir_all(self.data.join("icons"));
        }
        self.engine().clear(|| {
            glib::MainContext::default().invoke(|| with(|a| a.ui.notice("Cookies and data of all sites are gone", None)));
        });
    }

    // ---- Pictures of sites ----

    /// Only names that are safe as a file name.
    fn icon_file(&self, of: &str) -> Option<PathBuf> {
        let ok = !self.private && !of.is_empty() && of.len() < 200 && !of.starts_with('.') && of.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        ok.then(|| self.data.join("icons").join(format!("{of}.png")))
    }

    pub fn icon(&self, of: &str) -> Option<gdk::Texture> {
        if let Some(t) = self.icons.borrow().get(of) {
            return t.clone();
        }
        let t = self.icon_file(of).and_then(|f| gdk::Texture::from_filename(f).ok());
        self.icons.borrow_mut().insert(of.into(), t.clone());
        t
    }

    pub fn set_icon(&self, url: &str, t: gdk::Texture) {
        let of = site(url).to_string();
        if let Some(f) = self.icon_file(&of) {
            let _ = std::fs::create_dir_all(self.data.join("icons"));
            let _ = t.save_to_png(f);
        }
        self.icons.borrow_mut().insert(of, Some(t));
        self.changed();
    }

    // ---- The window ----

    /// Shows how things are now, once for all that changes in one go.
    pub fn changed(&self) {
        if self.stale.replace(true) {
            return;
        }
        glib::idle_add_local_once(|| with(|a| {
            a.stale.set(false);
            if a.done.get() {
                return;
            }
            a.ui.refresh(a);
            if a.tab_menu.is_open() {
                a.tab_menu.fill(a);
            }
        }));
    }

    fn key(&self, k: gdk::Key, code: u32, m: gdk::ModifierType) -> bool {
        if k == gdk::Key::Escape {
            if self.ui.finding() {
                self.find_end();
                return true;
            }
            // A page that fills the screen gets it back by itself.
            let own = !self.tab_menu.is_open() && self.ui.window.is_fullscreen() && self.reader(self.core.borrow().tab().id).is_some();
            if own {
                self.ui.window.unfullscreen();
            }
            return own;
        }
        let (ctrl, shift, alt) = (m.contains(gdk::ModifierType::CONTROL_MASK), m.contains(gdk::ModifierType::SHIFT_MASK), m.contains(gdk::ModifierType::ALT_MASK));
        let Some(c) = vk(k, code, ctrl).and_then(|v| keys::command(v, ctrl, shift, alt)) else { return false };
        if self.tab_menu.is_open() && c != Cmd::Tabs {
            self.tab_menu.close();
        }
        self.run(c);
        true
    }

    /// Light or dark, as the desktop is, now and later.
    fn follow_light(&self) {
        // The user may ask for a theme by name, as with all programs of GTK.
        let named = std::env::var("GTK_THEME").is_ok_and(|t| t.ends_with(":dark") || t.ends_with("-dark"));
        self.set_dark(named || gtk::Settings::default().is_some_and(|s| s.is_gtk_application_prefer_dark_theme() || s.gtk_theme_name().is_some_and(|n| n.to_lowercase().ends_with("-dark"))));
        if named {
            return;
        }
        glib::spawn_future_local(async {
            let to = "org.freedesktop.portal.Desktop";
            let Ok(p) = gio::DBusProxy::for_bus_future(gio::BusType::Session, gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES, None, to, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings").await else { return };
            let read = |v: &glib::Variant| {
                // The answer is in a box, or in two.
                let mut v = v.clone();
                while let Some(x) = v.as_variant() {
                    v = x;
                }
                v.get::<u32>()
            };
            let ask = ("org.freedesktop.appearance", "color-scheme").to_variant();
            if let Ok(v) = p.call_future("Read", Some(&ask), gio::DBusCallFlags::NONE, 3000).await {
                if let Some(n) = v.try_child_value(0).and_then(|v| read(&v)) {
                    with(|a| a.set_dark(n == 1));
                }
            }
            p.connect_local("g-signal::SettingChanged", false, move |v| {
                if let Some(v) = v.get(3).and_then(|v| v.get::<glib::Variant>().ok()) {
                    let is = |i: usize, s: &str| v.try_child_value(i).and_then(|x| x.get::<String>()).is_some_and(|x| x == s);
                    if is(0, "org.freedesktop.appearance") && is(1, "color-scheme") {
                        if let Some(n) = v.try_child_value(2).and_then(|v| read(&v)) {
                            with(|a| a.set_dark(n == 1));
                        }
                    }
                }
                None
            });
            // It has to live as long as the browser.
            std::mem::forget(p);
        });
    }

    fn set_dark(&self, on: bool) {
        self.dark.set(on);
        // WebKit tells pages the same.
        if let Some(s) = gtk::Settings::default() {
            s.set_gtk_application_prefer_dark_theme(on);
        }
        self.ui.style.load_from_string(&frame::css(on));
        for v in self.views.borrow().values() {
            if let View::Press(r) = v {
                r.dark(on);
            }
        }
    }

    // ---- Find in the page ----

    pub fn find(&self, what: &str) {
        let id = self.core.borrow().tab().id;
        self.on(id, |w| {
            w.find(what);
            if what.is_empty() {
                self.ui.found(0);
            }
        }, |r| self.ui.found(r.find(what)));
    }

    pub fn find_next(&self, back: bool) {
        let id = self.core.borrow().tab().id;
        self.on(id, |w| w.find_next(back), |r| r.find_next());
    }

    pub fn find_end(&self) {
        self.ui.find_close();
        let id = self.core.borrow().tab().id;
        self.on(id, |w| w.find(""), |r| { r.find(""); });
        self.focus_page();
    }

    // ---- Questions ----

    /// Asks one thing at a time: a second question meanwhile is answered with nothing, as is one that is closed.
    pub fn ask(&self, what: &str, more: &str, no: &str, yes: &str, then: impl FnOnce(&App, Option<bool>) + 'static) {
        if self.asking.replace(true) {
            return then(self, None);
        }
        menu::question(self, what, more, None, no, yes, move |a, yes| {
            a.asking.set(false);
            then(a, yes);
        });
    }

    /// An address for another program, such as `mailto:`.
    pub fn outside(&self, url: &str) {
        let url = url.to_string();
        let kind = url.split(':').next().unwrap_or("").to_string();
        let shown: String = url.chars().take(120).collect();
        self.ask(&format!("Open this {kind} link with another program?"), &shown, "Cancel", "Open", move |a, yes| {
            if yes == Some(true) {
                gtk::UriLauncher::new(&url).launch(Some(&a.ui.window), None::<&gio::Cancellable>, |r| {
                    if r.is_err() {
                        with(|a| a.ui.notice("No program opens such links", None));
                    }
                });
            }
        });
    }

    /// Another start of the program hands over its address.
    fn told(&self, open: &str, token: &str) {
        if !token.is_empty() {
            self.ui.window.set_startup_id(token);
        }
        self.tell(|c| if open.is_empty() { c.new_tab() } else { c.open(&to_url(open)) });
        self.ui.window.present();
    }
}

/// The number that Windows has for a key: the table of shortcuts is written in these.
fn vk(k: gdk::Key, code: u32, ctrl: bool) -> Option<u32> {
    use gdk::Key as K;
    Some(match k {
        K::Tab | K::ISO_Left_Tab | K::KP_Tab => 0x09,
        K::Page_Up | K::KP_Page_Up => 0x21,
        K::Page_Down | K::KP_Page_Down => 0x22,
        K::Left | K::KP_Left => 0x25,
        K::Right | K::KP_Right => 0x27,
        K::KP_0 | K::KP_Insert => 0x60,
        K::plus | K::equal | K::KP_Add => 0xbb,
        K::minus | K::underscore | K::KP_Subtract => 0xbd,
        K::F4 => 0x73,
        K::F5 => 0x74,
        K::F6 => 0x75,
        K::F8 => 0x77,
        K::F9 => 0x78,
        K::F10 => 0x79,
        K::F11 => 0x7a,
        K::F12 => 0x7b,
        _ => match k.to_unicode().map(|c| c.to_ascii_uppercase()) {
            Some(c) if c.is_ascii_alphanumeric() => c as u32,
            // Digits are typed with Shift on some keyboards, and Cyrillic or Greek ones have no Latin letters:
            // then the place of the key counts. These are the numbers of the keys of a PC, plus 8.
            Some(_) if ctrl => match code {
                10..=18 => 0x31 + code - 10,
                19 => 0x30,
                24..=33 => u32::from(b"QWERTYUIOP"[code as usize - 24]),
                38..=46 => u32::from(b"ASDFGHJKL"[code as usize - 38]),
                52..=58 => u32::from(b"ZXCVBNM"[code as usize - 52]),
                _ => return None,
            },
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_those_of_windows() {
        let c = |k, code, ctrl, shift, alt| vk(k, code, ctrl).and_then(|v| keys::command(v, ctrl, shift, alt));
        assert_eq!(c(gdk::Key::t, 28, true, false, false), Some(Cmd::NewTab));
        assert_eq!(c(gdk::Key::T, 28, true, true, false), Some(Cmd::Reopen));
        assert_eq!(c(gdk::Key::A, 38, true, true, false), Some(Cmd::Tabs));
        assert_eq!(c(gdk::Key::ISO_Left_Tab, 23, true, true, false), Some(Cmd::PrevTab));
        assert_eq!(c(gdk::Key::Cyrillic_ie, 28, true, false, false), Some(Cmd::NewTab));
        assert_eq!(c(gdk::Key::ampersand, 10, true, false, false), Some(Cmd::TabNumber(1)));
        assert_eq!(c(gdk::Key::a, 38, false, false, false), None);
        assert_eq!(c(gdk::Key::F8, 74, false, false, false), Some(Cmd::Full));
    }
}