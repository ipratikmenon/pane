//! A page in the reading engine (`press`), drawn into a widget. See `src/reading.rs` for the same on Windows.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use gtk::prelude::*;
use gtk::{cairo, gdk, glib};
use press::net::{self, What};
use press::tape::Link;
use press::view::{Event, Options, View};

use super::{with, App};
use crate::core::TabId;
use crate::keys::Cmd;
use crate::shields::{strip_tracking, Shields};

// ---- The ad filter, which only one thread may use ----

pub enum Ask {
    Blocks(String, String, String, Sender<bool>),
    Sheet(String, Vec<String>, Vec<String>, Sender<String>),
    /// Blocking is on; the sites where it is off; what the user has hidden, by site.
    Set(bool, Vec<String>, Vec<(String, Vec<String>)>),
    Load,
}

pub fn guard(filters: PathBuf) -> Sender<Ask> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let s = Shields::new();
        s.load(&filters);
        for a in rx {
            match a {
                Ask::Blocks(url, page, kind, to) => {
                    let _ = to.send(s.active_for(&page) && s.blocks(&url, &page, &kind));
                }
                Ask::Sheet(url, classes, ids, to) => {
                    let _ = to.send(s.sheet(&url, classes, ids));
                }
                Ask::Set(on, allow, hidden) => {
                    s.on.set(on);
                    *s.allow.borrow_mut() = allow.into_iter().collect();
                    *s.hidden.borrow_mut() = hidden.into_iter().collect();
                }
                Ask::Load => {
                    s.load(&filters);
                }
            }
        }
    });
    tx
}

// ---- Pages ----

struct State {
    v: View,
    goal: f32,
    pos: f32,
    down: Option<(i32, i32)>,
    dragged: bool,
    icon: String,
    title: String,
}

pub struct Reader {
    id: TabId,
    pub root: gtk::Box,
    pub area: gtk::DrawingArea,
    bar: gtk::Adjustment,
    /// The bar is being set to where the page is, not moved by the user.
    quiet: Cell<bool>,
    moving: Cell<bool>,
    s: RefCell<State>,
}

impl Reader {
    pub fn new(app: &App, id: TabId) -> Rc<Self> {
        let told = Arc::new(AtomicBool::new(false));
        let (g, g2) = (app.guard(), app.guard());
        let v = View::new(Options {
            wake: Arc::new(move || {
                // One call is enough for all that has come until it runs.
                if !told.swap(true, Ordering::AcqRel) {
                    let told = told.clone();
                    glib::MainContext::default().invoke(move || {
                        told.store(false, Ordering::Release);
                        with(|a| {
                            if let Some(r) = a.reader(id) {
                                r.news(a);
                            }
                        });
                    });
                }
            }),
            block: Some(Arc::new(move |url, page, kind| {
                let (tx, rx) = channel();
                let _ = g.send(Ask::Blocks(url.into(), page.into(), kind.into(), tx));
                rx.recv().unwrap_or(false)
            })),
            hide: Some(Arc::new(move |url, classes, ids| {
                let (tx, rx) = channel();
                let _ = g2.send(Ask::Sheet(url.into(), classes, ids, tx));
                rx.recv().unwrap_or_default()
            })),
            force: false,
            lcd: false,
            dark: app.dark.get(),
        });
        let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).focusable(true).accessible_role(gtk::AccessibleRole::Document).build();
        let bar = gtk::Adjustment::default();
        let root = gtk::Box::builder().css_classes(["reader"]).build();
        root.append(&area);
        root.append(&gtk::Scrollbar::new(gtk::Orientation::Vertical, Some(&bar)));
        let s = State { v, goal: 0.0, pos: 0.0, down: None, dragged: false, icon: String::new(), title: String::new() };
        let r = Rc::new(Reader { id, root, area, bar, quiet: Cell::new(false), moving: Cell::new(false), s: RefCell::new(s) });
        r.listen();
        r
    }

    fn scale(&self) -> f64 {
        self.area.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale())
    }

    fn listen(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.area.set_draw_func(move |_, cr, _, _| {
            if let Some(r) = me.upgrade() {
                r.draw(cr);
            }
        });
        let me = Rc::downgrade(self);
        self.area.connect_resize(move |_, _, _| {
            if let Some(r) = me.upgrade() {
                r.fit();
            }
        });
        let me = Rc::downgrade(self);
        self.bar.connect_value_changed(move |b| {
            let Some(r) = me.upgrade().filter(|r| !r.quiet.get()) else { return };
            r.moving.set(false);
            r.s.borrow_mut().v.scroll_to(b.value() as i32);
            r.area.queue_draw();
        });

        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::KINETIC);
        let me = Rc::downgrade(self);
        wheel.connect_scroll(move |c, _, dy| {
            let Some(r) = me.upgrade() else { return glib::Propagation::Proceed };
            if c.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                with(|a| a.run(if dy < 0.0 { Cmd::ZoomIn } else { Cmd::ZoomOut }));
            } else if c.unit() == gdk::ScrollUnit::Wheel {
                r.by(dy as f32 * 110.0);
            } else {
                let top = r.s.borrow().v.top() as f32;
                r.jump(top + (dy * r.scale()) as f32);
            }
            glib::Propagation::Stop
        });
        self.area.add_controller(wheel);

        let keys = gtk::EventControllerKey::new();
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, k, _, m| {
            let Some(r) = me.upgrade() else { return glib::Propagation::Proceed };
            if r.key(k, m.contains(gdk::ModifierType::CONTROL_MASK), m.contains(gdk::ModifierType::SHIFT_MASK)) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.area.add_controller(keys);

        let press = gtk::GestureClick::builder().button(0).build();
        let me = Rc::downgrade(self);
        press.connect_pressed(move |g, _, x, y| {
            let Some(r) = me.upgrade() else { return };
            r.area.grab_focus();
            if g.current_button() == 1 {
                let at = r.at(x, y);
                let mut s = r.s.borrow_mut();
                (s.down, s.dragged) = (Some(at), false);
            }
        });
        let me = Rc::downgrade(self);
        press.connect_released(move |g, _, x, y| {
            let Some(r) = me.upgrade() else { return };
            let ctrl = g.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
            match g.current_button() {
                1 => {
                    let mut s = r.s.borrow_mut();
                    let click = s.down.take().is_some() && !s.dragged;
                    if click {
                        s.v.select((0, 0), (0, 0));
                    }
                    drop(s);
                    if click {
                        r.click(r.at(x, y), ctrl);
                    }
                    r.area.queue_draw();
                }
                2 => r.click(r.at(x, y), true),
                3 => r.menu(x, y),
                _ => {}
            }
        });
        self.area.add_controller(press);

        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            let Some(r) = me.upgrade() else { return };
            let to = r.at(x, y);
            let mut s = r.s.borrow_mut();
            if let Some(d) = s.down {
                if s.dragged || (d.0 - to.0).abs() + (d.1 - to.1).abs() > 4 {
                    s.dragged = true;
                    s.v.select(d, to);
                    r.area.queue_draw();
                }
            }
            let (name, link) = match s.v.link_at(to.0, to.1) {
                Some(Link::Go(u)) => ("pointer", u.clone()),
                Some(Link::Toggle(_)) => ("pointer", String::new()),
                _ => ("default", String::new()),
            };
            drop(s);
            r.area.set_cursor_from_name(Some(name));
            with(|a| a.ui.hint(&link));
        });
        motion.connect_leave(|_| with(|a| a.ui.hint("")));
        self.area.add_controller(motion);
    }

    /// A point of the widget, in the pixels of the picture.
    fn at(&self, x: f64, y: f64) -> (i32, i32) {
        let k = self.scale();
        ((x * k) as i32, (y * k) as i32)
    }

    fn fit(&self) {
        if self.area.width() < 2 {
            return;
        }
        let k = self.scale();
        let px = |v: i32| (f64::from(v.max(1)) * k).round() as usize;
        self.s.borrow_mut().v.resize(px(self.area.width()), px(self.area.height()), k as f32);
        // GTK is placing its widgets now: the bar has to wait.
        let id = self.id;
        glib::idle_add_local_once(move || with(|a| {
            if let Some(r) = a.reader(id) {
                r.show_bar();
            }
        }));
    }

    fn draw(&self, cr: &cairo::Context) {
        let k = self.scale();
        let mut s = self.s.borrow_mut();
        let p = s.v.print();
        if p.w == 0 || p.h == 0 || p.px.len() < p.w * p.h {
            return;
        }
        // SAFETY: the picture outlives the surface, which is let go of at the end of this function; cairo
        // copies what it still needs then. It only reads.
        let made = unsafe { cairo::ImageSurface::create_for_data_unsafe(p.px.as_ptr() as *mut u8, cairo::Format::Rgb24, p.w as i32, p.h as i32, p.w as i32 * 4) };
        let Ok(surface) = made else { return };
        cr.scale(1.0 / k, 1.0 / k);
        if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
            cr.source().set_filter(cairo::Filter::Nearest);
            let _ = cr.paint();
        }
        let _ = cr.set_source_rgb(0.0, 0.0, 0.0);
        surface.finish();
    }

    fn show_bar(&self) {
        let (top, max) = { let s = self.s.borrow(); (f64::from(s.v.top()), f64::from(s.v.max_top())) };
        let h = f64::from(self.area.height().max(1)) * self.scale();
        self.quiet.set(true);
        self.bar.configure(top, 0.0, max + h, 60.0, h * 0.9, h);
        self.quiet.set(false);
    }

    fn redraw(&self) {
        self.area.queue_draw();
        self.show_bar();
    }

    // ---- moving ----

    fn jump(&self, y: f32) {
        self.moving.set(false);
        self.s.borrow_mut().v.scroll_to(y.round() as i32);
        self.redraw();
    }

    /// Goes on smoothly by so many units.
    fn by(self: &Rc<Self>, d: f32) {
        let s = self.s.borrow();
        let from = if self.moving.get() { s.goal } else { s.v.top() as f32 };
        drop(s);
        self.to(from + d * self.scale() as f32);
    }

    fn to(self: &Rc<Self>, y: f32) {
        let mut s = self.s.borrow_mut();
        s.goal = y.clamp(0.0, s.v.max_top() as f32);
        if self.moving.get() {
            return;
        }
        s.pos = s.v.top() as f32;
        self.moving.set(true);
        drop(s);
        let me = Rc::downgrade(self);
        let last = Cell::new(0);
        self.area.add_tick_callback(move |_, clock| {
            let Some(r) = me.upgrade().filter(|r| r.moving.get()) else { return glib::ControlFlow::Break };
            // As fast on a screen of 144 pictures a second as on one of 60.
            let now = clock.frame_time();
            let frames = if last.get() == 0 { 1.0 } else { (now - last.get()) as f32 / 16_667.0 };
            last.set(now);
            let mut s = r.s.borrow_mut();
            let d = s.goal - s.pos;
            s.pos += d * (1.0 - 0.72f32.powf(frames.min(4.0)));
            if d.abs() < 1.0 {
                s.pos = s.goal;
                r.moving.set(false);
            }
            let to = s.pos.round() as i32;
            s.v.scroll_to(to);
            drop(s);
            r.redraw();
            if r.moving.get() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    fn key(self: &Rc<Self>, k: gdk::Key, ctrl: bool, shift: bool) -> bool {
        let page = self.area.height() as f32 * 0.9;
        match k {
            gdk::Key::Down | gdk::Key::KP_Down => self.by(60.0),
            gdk::Key::Up | gdk::Key::KP_Up => self.by(-60.0),
            gdk::Key::space if shift => self.by(-page),
            gdk::Key::Page_Down | gdk::Key::KP_Page_Down | gdk::Key::space => self.by(page),
            gdk::Key::Page_Up | gdk::Key::KP_Page_Up => self.by(-page),
            gdk::Key::Home | gdk::Key::KP_Home => self.to(0.0),
            gdk::Key::End | gdk::Key::KP_End => self.to(1e9),
            gdk::Key::c | gdk::Key::C if ctrl => {
                if let Some(t) = self.selected() {
                    self.area.clipboard().set_text(&t);
                }
            }
            gdk::Key::a | gdk::Key::A if ctrl => {
                let (w, h) = self.at(f64::from(self.area.width()), f64::from(self.area.height()));
                let mut s = self.s.borrow_mut();
                let (top, end) = (s.v.top(), s.v.max_top() + h);
                s.v.select((0, -top), (w, end - top));
                self.area.queue_draw();
            }
            _ => return false,
        }
        true
    }

    fn selected(&self) -> Option<String> {
        self.s.borrow().v.selected().map(|t| t.replace('\r', "")).filter(|t| !t.trim().is_empty())
    }

    // ---- orders ----

    pub fn go(&self, a: &App, url: &str) {
        let url = press::url::plain(&strip_tracking(url).unwrap_or_else(|| url.into()));
        if !url.starts_with("http://") && !url.starts_with("https://") {
            let id = self.id;
            return a.tell(|c| c.on_hand_over(id, &url, "it is not a web page", false));
        }
        self.moving.set(false);
        if self.area.width() == 0 {
            // GTK has not placed it yet. A page laid out for no width at all looks broken to the engine.
            let (w, h) = a.ui.room();
            let k = self.scale();
            self.s.borrow_mut().v.resize((f64::from(w) * k) as usize, (f64::from(h) * k) as usize, k as f32);
        }
        self.s.borrow_mut().v.go(&url);
        self.state(a);
    }

    pub fn back(&self, a: &App) {
        self.order(a, View::back);
    }

    pub fn forward(&self, a: &App) {
        self.order(a, View::forward);
    }

    pub fn reload(&self, a: &App) {
        self.order(a, View::reload);
    }

    pub fn stop(&self, a: &App) {
        self.order(a, View::stop);
    }

    fn order(&self, a: &App, f: fn(&mut View)) {
        self.moving.set(false);
        f(&mut self.s.borrow_mut().v);
        self.state(a);
        self.redraw();
    }

    pub fn zoom(&self, by: f64) {
        self.s.borrow_mut().v.zoom(by as f32);
        self.redraw();
    }

    pub fn dark(&self, on: bool) {
        self.s.borrow_mut().v.dark(on);
        self.area.queue_draw();
    }

    /// Gives how many places there are.
    pub fn find(&self, what: &str) -> usize {
        let n = if what.is_empty() { self.s.borrow_mut().v.unfind(); 0 } else { self.s.borrow_mut().v.find(what) };
        self.redraw();
        n
    }

    pub fn find_next(&self) {
        self.s.borrow_mut().v.find_next();
        self.redraw();
    }

    /// Lets go of what can be made again, once the page has been out of sight for a while.
    pub fn sleep(&self) {
        let mut s = self.s.borrow_mut();
        if !s.v.busy() {
            s.v.sleep();
            press::mem::tidy();
        }
    }

    pub fn wake(&self) {
        self.s.borrow_mut().v.wake();
        self.area.queue_draw();
    }

    // ---- what the page tells ----

    /// Tells where the tab is and what it is doing.
    fn state(&self, a: &App) {
        let (url, behind, (back, forward), loading) = {
            let s = self.s.borrow();
            (s.v.url().to_string(), s.v.behind(), s.v.history(), s.v.loading)
        };
        let id = self.id;
        a.tell(|c| c.on_url(id, &url));
        a.tell(|c| c.on_history(id, back, forward, behind));
        a.tell(|c| c.on_loading(id, loading));
    }

    fn news(&self, a: &App) {
        let ev = self.s.borrow_mut().v.pump();
        let gone = ev.iter().any(|e| matches!(e, Event::HandOver { .. } | Event::Failed(_)));
        let id = self.id;
        for e in ev {
            match e {
                Event::Url(u) => a.tell(|c| c.on_url(id, &u)),
                Event::Title(t) => {
                    if !gone && t != self.s.borrow().title {
                        self.area.update_property(&[gtk::accessible::Property::Label(&t)]);
                        a.tell(|c| c.on_title(id, &t));
                        self.s.borrow_mut().title = t;
                    }
                }
                // The other engine is about to load it: it has not finished.
                Event::Loading(_) if gone => {}
                Event::Loading(on) => {
                    a.tell(|c| c.on_loading(id, on));
                    if !on {
                        self.find_icon();
                    }
                }
                Event::History { back, forward } => {
                    let behind = self.s.borrow().v.behind();
                    a.tell(|c| c.on_history(id, back, forward, behind));
                }
                Event::Redraw => self.redraw(),
                Event::HandOver { url, why } => self.hand_over(a, url, &why),
                Event::Outside(u) => a.outside(&u),
                Event::Failed(why) => {
                    let url = self.s.borrow().v.url().to_string();
                    a.tell(|c| c.on_hand_over(id, &url, &why, true));
                }
            }
        }
        if !self.s.borrow().v.busy() {
            press::mem::tidy();
        }
    }

    fn hand_over(&self, a: &App, mut url: String, why: &str) {
        // Where a redirect led has lost the part of the page that was asked for.
        if let Some((_, mark)) = self.s.borrow().v.url().split_once('#').filter(|_| !url.contains('#')) {
            url = format!("{url}#{mark}");
        }
        let id = self.id;
        a.tell(|c| c.on_hand_over(id, &url, why, false));
    }

    fn find_icon(&self) {
        let (page, icon) = {
            let s = self.s.borrow();
            let page = s.v.url().to_string();
            let icon = s.v.tape().and_then(|t| t.icon.clone()).unwrap_or_else(|| format!("{}/favicon.ico", press::url::origin(&page)));
            (page, icon)
        };
        if std::mem::replace(&mut self.s.borrow_mut().icon, icon.clone()) == icon {
            return;
        }
        net::spawn(false, move || {
            let Some(b) = net::get(&icon, What::Image, &page, &AtomicBool::new(false)).ok().and_then(|x| press::image::decode(&x.1, 32, 32)) else { return };
            glib::MainContext::default().invoke(move || {
                let px: Vec<u8> = b.px.iter().flat_map(|p| p.to_ne_bytes()).collect();
                // One 32-bit number for each pixel, alpha at the top.
                let how = if cfg!(target_endian = "little") { gdk::MemoryFormat::B8g8r8a8Premultiplied } else { gdk::MemoryFormat::A8r8g8b8Premultiplied };
                let t = gdk::MemoryTexture::new(b.w as i32, b.h as i32, how, &glib::Bytes::from_owned(px), b.w * 4);
                with(|a| a.set_icon(&page, t.upcast()));
            });
        });
    }

    // ---- links ----

    fn click(self: &Rc<Self>, at: (i32, i32), new: bool) {
        let link = self.s.borrow().v.link_at(at.0, at.1).cloned();
        let id = self.id;
        match link {
            Some(Link::Go(u)) if u.starts_with("http") => {
                let page = |u: &str| u.split('#').next().unwrap_or("").to_string();
                let here = page(self.s.borrow().v.url());
                if new {
                    with(|a| a.tell(|c| c.open_behind(id, &u)));
                } else if u.contains('#') && page(&u) == here {
                    self.s.borrow_mut().v.go(&u);
                    self.redraw();
                } else {
                    // The core decides which engine it belongs to.
                    with(|a| a.tell(|c| c.on_link(id, &u)));
                }
            }
            Some(Link::Go(u)) => with(|a| a.outside(&u)),
            Some(_) => {
                let e = self.s.borrow_mut().v.click(at.0, at.1);
                self.redraw();
                if let Some(Event::HandOver { url, why }) = e {
                    with(|a| self.hand_over(a, url, &why));
                }
            }
            None => {}
        }
    }

    /// The right button.
    fn menu(&self, x: f64, y: f64) {
        let at = self.at(x, y);
        let link = match self.s.borrow().v.link_at(at.0, at.1) {
            Some(Link::Go(u)) if u.starts_with("http") => Some(u.clone()),
            _ => None,
        };
        let url = self.s.borrow().v.url().to_string();
        super::menu::page_menu(&self.area, x, y, link, self.selected(), &url);
    }
}