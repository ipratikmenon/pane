//! A page someone looks at: loading, scrolling, links, pictures near the view. It owns no window;
//! whoever does gives it a size, asks it for a picture, and passes on what the reader does.

use std::collections::HashSet;
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::compile::{base_of, compile, sheets, Blob, Input, Report, Source, HIDE};
use crate::css::{imports, strip_comments, Env};
use crate::html::{a, Doc, Fx, Map, HTML};
use crate::image::{self, Bitmap};
use crate::judge::Verdict;
use crate::net::{self, What};
use crate::paint::{pic_place, Printer, Scene, Surface};
use crate::tape::{Kind, Link, Op, Pic, Src, Tape};
use crate::url;

pub enum Event {
    Url(String),
    Title(String),
    Loading(bool),
    History { back: bool, forward: bool },
    /// Something changed on screen: ask for a new picture.
    Redraw,
    /// The full engine should show this address, for this reason.
    HandOver { url: String, why: String },
    /// A link that is not for a browser, such as `mailto:`.
    Outside(String),
    Failed(String),
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;
/// Address, page, kind: whether an ad filter stops it.
pub type Block = Arc<dyn Fn(&str, &str, &str) -> bool + Send + Sync>;
/// Address, class names, ids: a style sheet that hides parts of the page.
pub type Hide = Arc<dyn Fn(&str, Vec<String>, Vec<String>) -> String + Send + Sync>;

#[derive(Clone)]
pub struct Options {
    /// Called from any thread when `pump` has something to do.
    pub wake: Wake,
    pub block: Option<Block>,
    pub hide: Option<Hide>,
    /// Show pages even when the full engine should have them.
    pub force: bool,
    pub lcd: bool,
    pub dark: bool,
}

#[derive(Default, Clone, Debug)]
pub struct Times {
    /// Milliseconds since `go`.
    pub first_byte: f32,
    pub html_done: f32,
    pub css_done: f32,
    pub first_tape: f32,
    pub first_print: f32,
    pub full_tape: f32,
    pub full_print: f32,
}

enum Msg {
    Byte,
    Html,
    Css,
    Tape { tape: Box<Tape>, report: Report, src: Option<Source>, again: bool },
    No { url: String, why: String, report: Report },
    Fail(String),
    Pic { key: u64, bytes: Option<Arc<Vec<u8>>>, nat: Option<(f32, f32)>, size: (u32, u32), bmp: Option<Bitmap> },
}

#[derive(Default)]
struct Picture {
    bytes: Option<Arc<Vec<u8>>>,
    nat: Option<(f32, f32)>,
    busy: bool,
    failed: bool,
    bmp: Vec<Bitmap>,
}

struct Entry {
    url: String,
    src: Option<Source>,
    top: f32,
}

pub struct View {
    o: Options,
    tx: Sender<(u64, Msg)>,
    rx: Receiver<(u64, Msg)>,
    /// Counts navigations, so that late answers of an old one are dropped.
    nav: u64,
    stop: Arc<AtomicBool>,
    began: Instant,
    pub times: Times,
    pub report: Report,
    pub loading: bool,

    tape: Option<Box<Tape>>,
    keys: Vec<u64>,
    src: Option<Source>,
    toggled: HashSet<u32>,
    sizes: Map<String, (f32, f32)>,
    /// Pictures whose size the layout did not know: made again once they are all here.
    late: bool,
    making: bool,
    stale: bool,
    want_mark: Option<String>,
    want_top: Option<f32>,

    past: Vec<Entry>,
    at: usize,

    w: usize,
    h: usize,
    scale: f32,
    zoom: f32,
    /// Height the page is told, when it is not that of the picture.
    pub fold: Option<f32>,

    top: i32,
    shown_top: i32,
    full: bool,
    dirty: Vec<(i32, i32)>,
    surface: Surface,
    printer: Printer,
    pics: Map<u64, Picture>,
    found: Vec<(u32, u32)>,
    found_at: usize,
    sel: Option<(u32, u32)>,
    /// Microseconds of each print.
    pub prints: Vec<f32>,
}

impl View {
    pub fn new(o: Options) -> Self {
        let (tx, rx) = channel();
        View {
            o,
            tx,
            rx,
            nav: 0,
            stop: Arc::new(AtomicBool::new(false)),
            began: Instant::now(),
            times: Times::default(),
            report: Report::default(),
            loading: false,
            tape: None,
            keys: Vec::new(),
            src: None,
            toggled: HashSet::new(),
            sizes: Map::default(),
            late: false,
            making: false,
            stale: false,
            want_mark: None,
            want_top: None,
            past: Vec::new(),
            at: 0,
            w: 0,
            h: 0,
            scale: 1.0,
            zoom: 1.0,
            fold: None,
            top: 0,
            shown_top: 0,
            full: true,
            dirty: Vec::new(),
            surface: Surface::default(),
            printer: Printer::default(),
            pics: Map::default(),
            found: Vec::new(),
            found_at: 0,
            sel: None,
            prints: Vec::new(),
        }
    }

    fn k(&self) -> f32 {
        self.scale * self.zoom
    }

    fn env(&self) -> Env {
        let k = self.k();
        Env { w: self.w as f32 / k, h: self.fold.unwrap_or(self.h as f32 / k), scale: k, dark: self.o.dark }
    }

    pub fn url(&self) -> &str {
        self.past.get(self.at).map_or("", |e| &e.url)
    }

    /// The addresses before this one, oldest first.
    pub fn behind(&self) -> Vec<String> {
        self.past.iter().take(self.at).map(|e| e.url.clone()).collect()
    }

    pub fn history(&self) -> (bool, bool) {
        (self.at > 0, self.at + 1 < self.past.len())
    }

    pub fn tape(&self) -> Option<&Tape> {
        self.tape.as_deref()
    }

    // ---- going places ----

    pub fn go(&mut self, u: &str) {
        let here = self.url().split('#').next().unwrap_or("").to_string();
        if let Some((page, mark)) = u.split_once('#') {
            if page == here && self.tape.is_some() {
                self.jump(mark);
                return;
            }
        }
        self.keep();
        if !self.past.is_empty() {
            self.past.truncate(self.at + 1);
            self.at += 1;
        }
        self.past.push(Entry { url: u.into(), src: None, top: 0.0 });
        self.load(u.into(), true);
    }

    /// Remembers the page on screen, packed, so that going back needs no network.
    fn keep(&mut self) {
        let top = self.top as f32 / self.k();
        let src = self.src.clone();
        if let Some(e) = self.past.get_mut(self.at) {
            e.top = top;
            e.src = src;
        }
        let n = self.past.len();
        for (i, e) in self.past.iter_mut().enumerate() {
            if i + 6 < n {
                e.src = None;
            }
        }
    }

    fn load(&mut self, u: String, fresh: bool) {
        self.stop();
        self.nav += 1;
        self.stop = Arc::new(AtomicBool::new(false));
        self.began = Instant::now();
        self.times = Times::default();
        self.loading = true;
        self.want_mark = u.split_once('#').map(|x| x.1.to_string());
        self.toggled.clear();
        // Sheets of pages seen before are likely wanted again.
        let mut css: Map<String, Arc<Blob>> = Map::default();
        if fresh {
            for e in &self.past {
                if let Some(s) = &e.src {
                    css.extend(s.css.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
            }
        }
        if self.nav == 1 {
            run(crate::text::warm);
        }
        let l = Loader { nav: self.nav, tx: self.tx.clone(), stop: self.stop.clone(), o: self.o.clone(), env: self.env(), css };
        run(move || l.load(u));
    }

    pub fn back(&mut self) {
        if self.at > 0 {
            self.step(self.at - 1);
        }
    }

    pub fn forward(&mut self) {
        if self.at + 1 < self.past.len() {
            self.step(self.at + 1);
        }
    }

    fn step(&mut self, to: usize) {
        self.keep();
        self.at = to;
        let e = &self.past[to];
        let (u, top, src) = (e.url.clone(), e.top, e.src.clone());
        match src {
            Some(s) => {
                self.stop();
                self.nav += 1;
                self.stop = Arc::new(AtomicBool::new(false));
                self.began = Instant::now();
                self.times = Times::default();
                self.toggled.clear();
                self.src = Some(s);
                self.making = false;
                self.remake();
            }
            None => self.load(u, true),
        }
        self.want_top = Some(top);
        self.want_mark = None;
    }

    pub fn reload(&mut self) {
        let u = self.url().to_string();
        self.want_top = Some(self.top as f32 / self.k());
        self.load(u, false);
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.loading = false;
        self.making = false;
    }

    pub fn jump(&mut self, mark: &str) {
        let Some(t) = &self.tape else { return };
        let y = t.marks.iter().find(|m| m.0 == mark).map(|m| m.1).or((mark.is_empty() || mark == "top").then_some(0.0));
        if let Some(y) = y {
            self.top = (y * self.k()) as i32;
            self.hold();
        }
    }

    // ---- size and look ----

    pub fn resize(&mut self, w: usize, h: usize, scale: f32) {
        if (w, h, scale) == (self.w, self.h, self.scale) {
            return;
        }
        let same = w == self.w && scale == self.scale;
        (self.w, self.h, self.scale) = (w, h, scale);
        self.full = true;
        self.hold();
        // Only the width changes where things go; a new height matters to few pages.
        if !same && w > 0 {
            self.remake();
        }
    }

    pub fn zoom(&mut self, z: f32) {
        self.zoom = z.clamp(0.3, 5.0);
        self.full = true;
        self.remake();
    }

    pub fn dark(&mut self, on: bool) {
        self.o.dark = on;
        self.remake();
    }

    /// Makes the tape again from the packed source.
    fn remake(&mut self) {
        let Some(src) = self.src.clone() else { return };
        if self.making {
            self.stale = true;
            return;
        }
        self.making = true;
        self.stale = false;
        let (tx, nav, wake) = (self.tx.clone(), self.nav, self.o.wake.clone());
        let (env, sizes, toggled) = (self.env(), self.sizes.clone(), self.toggled.clone());
        run(move || {
            let i = Input { url: &src.url, css: &src.css, env, sizes: &sizes, toggled: &toggled, status: src.status, partial: false };
            let (tape, report, _) = compile(&src.html.text(), &i);
            let _ = tx.send((nav, Msg::Tape { tape: Box::new(tape), report, src: None, again: true }));
            wake();
        });
    }

    /// Lets go of everything that can be made again. What stays is the packed source.
    pub fn sleep(&mut self) {
        self.want_top = Some(self.top as f32 / self.k());
        self.tape = None;
        self.keys = Vec::new();
        self.pics = Map::default();
        self.surface = Surface::default();
        self.printer = Printer::default();
    }

    pub fn wake(&mut self) {
        if self.tape.is_none() {
            self.remake();
        }
    }

    // ---- what the reader does ----

    pub fn max_top(&self) -> i32 {
        let page = self.tape.as_ref().map_or(0.0, |t| t.h * self.k()).ceil() as i32;
        (page - self.h as i32).max(0)
    }

    pub fn top(&self) -> i32 {
        self.top
    }

    fn hold(&mut self) {
        self.top = self.top.clamp(0, self.max_top());
    }

    pub fn scroll_to(&mut self, y: i32) {
        self.top = y;
        self.hold();
    }

    fn at_page(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.k(), (y + self.top) as f32 / self.k())
    }

    pub fn link_at(&self, x: i32, y: i32) -> Option<&Link> {
        let (px, py) = self.at_page(x, y);
        self.tape.as_ref()?.link_at(px, py)
    }

    pub fn click(&mut self, x: i32, y: i32) -> Option<Event> {
        match self.link_at(x, y)?.clone() {
            Link::Go(u) if u.starts_with("http") || u.starts_with("file:") => {
                self.go(&u);
                None
            }
            Link::Go(u) => Some(Event::Outside(u)),
            Link::Toggle(n) => {
                if !self.toggled.remove(&n) {
                    self.toggled.insert(n);
                }
                self.remake();
                None
            }
            Link::More(why) => Some(Event::HandOver { url: self.url().into(), why: why.into() }),
        }
    }

    /// Marks text between two points of the view.
    pub fn select(&mut self, from: (i32, i32), to: (i32, i32)) {
        let (a, b) = (self.at_page(from.0, from.1), self.at_page(to.0, to.1));
        let Some(t) = &self.tape else { return };
        self.sel = t.text_at(a.0, a.1).zip(t.text_at(b.0, b.1)).map(|(a, b)| (a.min(b), a.max(b))).filter(|s| s.0 < s.1);
        self.full = true;
    }

    pub fn selected(&self) -> Option<String> {
        let (a, b) = self.sel?;
        let t = &self.tape.as_ref()?.text;
        Some(t.get(a as usize..b as usize)?.replace('\u{1}', "").replace(" \n", "\r\n"))
    }

    /// Finds a text and goes to the first place at or below the view. Gives how many there are.
    pub fn find(&mut self, what: &str) -> usize {
        self.found = self.tape.as_ref().map_or(Vec::new(), |t| t.find(what));
        self.full = true;
        let k = self.k();
        let ys: Vec<f32> = self.found.iter().map(|f| self.y_of(f.0) * k).collect();
        self.found_at = ys.iter().position(|y| *y >= self.top as f32).unwrap_or(0);
        self.show_found();
        self.found.len()
    }

    pub fn find_next(&mut self) {
        if !self.found.is_empty() {
            self.found_at = (self.found_at + 1) % self.found.len();
            self.full = true;
            self.show_found();
        }
    }

    pub fn unfind(&mut self) {
        self.found.clear();
        self.full = true;
    }

    fn y_of(&self, at: u32) -> f32 {
        self.tape.as_ref().and_then(|t| t.ops.iter().find(|o| o.kind == Kind::Text && at >= o.a && at < o.a + o.b)).map_or(0.0, |o| o.y)
    }

    fn show_found(&mut self) {
        let Some(f) = self.found.get(self.found_at) else { return };
        let y = (self.y_of(f.0) * self.k()) as i32;
        if y < self.top + 40 || y > self.top + self.h as i32 - 40 {
            self.top = y - self.h as i32 / 3;
            self.hold();
        }
    }

    // ---- answers from the workers ----

    pub fn pump(&mut self) -> Vec<Event> {
        let mut ev = Vec::new();
        while let Ok((nav, m)) = self.rx.try_recv() {
            let now = self.began.elapsed().as_secs_f32() * 1000.0;
            if nav != self.nav {
                continue;
            }
            match m {
                Msg::Byte => self.times.first_byte = now,
                Msg::Html => self.times.html_done = now,
                Msg::Css => self.times.css_done = now,
                Msg::Fail(why) => {
                    self.loading = false;
                    ev.extend([Event::Loading(false), Event::Failed(why)]);
                }
                Msg::No { url, why, report } => {
                    self.loading = false;
                    self.report = report;
                    ev.extend([Event::Loading(false), Event::HandOver { url, why }]);
                }
                Msg::Tape { tape, report, src, again } => {
                    self.report = report;
                    if self.times.first_tape == 0.0 {
                        self.times.first_tape = now;
                    }
                    if let Some(s) = src {
                        self.times.full_tape = now;
                        self.loading = false;
                        if let Some(e) = self.past.get_mut(self.at) {
                            let mark = e.url.split_once('#').map(|m| format!("#{}", m.1)).unwrap_or_default();
                            e.url = s.url.split('#').next().unwrap_or("").to_string() + &mark;
                            ev.push(Event::Url(e.url.clone()));
                        }
                        self.src = Some(s);
                        ev.extend([Event::Loading(false), Event::History { back: self.at > 0, forward: self.at + 1 < self.past.len() }]);
                    }
                    if again {
                        self.making = false;
                        self.loading = false;
                    }
                    ev.push(Event::Title(tape.title.clone()));
                    self.take(tape, again);
                    if again && self.stale {
                        self.remake();
                    }
                    ev.push(Event::Redraw);
                }
                Msg::Pic { key, bytes, nat, size, bmp } => {
                    let e = self.pics.entry(key).or_default();
                    e.busy = false;
                    e.failed = bytes.is_none() && e.bytes.is_none();
                    e.bytes = bytes.or(e.bytes.take());
                    e.nat = nat.or(e.nat);
                    let nat = e.nat;
                    let ok = bmp.is_some();
                    if let Some(b) = bmp {
                        // One size is enough, unless the page shows it twice.
                        if e.bmp.len() > 2 {
                            e.bmp.clear();
                        }
                        e.bmp.push(b);
                    } else if size != (0, 0) {
                        e.failed = true;
                    }
                    self.sized(key, nat);
                    if ok {
                        self.touch(key);
                        ev.push(Event::Redraw);
                    }
                }
            }
        }
        if self.late && !self.making && !self.waiting_for_sizes() {
            self.late = false;
            self.remake();
        }
        ev
    }

    /// Whether pictures or a new layout are still on their way.
    pub fn busy(&self) -> bool {
        self.loading || self.making || self.late || self.pics.values().any(|p| p.busy)
    }

    fn waiting_for_sizes(&self) -> bool {
        let Some(t) = &self.tape else { return false };
        t.pics.iter().zip(&self.keys).any(|(p, k)| p.unsized_ && self.pics.get(k).is_some_and(|p| p.busy))
    }

    fn sized(&mut self, key: u64, nat: Option<(f32, f32)>) {
        let (Some(t), Some(n)) = (&self.tape, nat) else { return };
        let mut hit = false;
        for (p, k) in t.pics.iter().zip(&self.keys) {
            if *k == key {
                if let Src::Url(u) = &p.src {
                    self.sizes.insert(u.clone(), n);
                }
                hit |= p.unsized_;
            }
        }
        self.late |= hit;
    }

    /// Rows a picture is on have to be printed again.
    fn touch(&mut self, key: u64) {
        let Some(t) = &self.tape else { return };
        let k = self.k();
        let mut v = Vec::new();
        t.within(self.top as f32 / k, (self.top + self.h as i32) as f32 / k, &mut v);
        for i in v {
            let o = &t.ops[i as usize];
            if o.kind == Kind::Pic && self.keys[o.a as usize] == key {
                self.dirty.push(((o.y * k) as i32 - 1, ((o.y + o.h) * k) as i32 + 2));
            }
        }
    }

    fn take(&mut self, tape: Box<Tape>, again: bool) {
        // Keep the line at the top of the view where it is, whatever happened above it.
        let k = self.k();
        let anchor = self.tape.as_ref().filter(|_| again && self.top > 0 && self.want_top.is_none()).and_then(|t| {
            let y = self.top as f32 / k;
            let o = t.ops.iter().filter(|o| o.kind == Kind::Text && o.y >= y).min_by(|a, b| a.y.total_cmp(&b.y))?;
            Some((o.a, o.y - y))
        });
        self.keys = tape
            .pics
            .iter()
            .map(|p| {
                let mut h = Fx::default();
                match &p.src {
                    Src::Url(s) | Src::Svg(s) => h.write(s.as_bytes()),
                }
                h.finish()
            })
            .collect();
        self.tape = Some(tape);
        self.found.clear();
        self.sel = None;
        self.full = true;
        if let Some((a, dy)) = anchor {
            let y = self.y_of(a);
            if y > 0.0 {
                self.top = ((y - dy) * k) as i32;
            }
        }
        if let Some(t) = self.want_top {
            self.top = (t * k) as i32;
            if !self.loading {
                self.want_top = None;
            }
        } else if let Some(m) = self.want_mark.clone() {
            self.jump(&m);
            if !self.loading {
                self.want_mark = None;
            }
        } else if !again && self.times.first_print == 0.0 {
            self.top = 0;
        }
        self.hold();
        self.shown_top = self.top;
        // Whatever the new page does not use goes now.
        let used: HashSet<u64> = self.keys.iter().copied().collect();
        self.pics.retain(|k, _| used.contains(k));
        self.fetch_near();
    }

    // ---- pictures ----

    /// Fetches and unpacks what is near the view, and forgets what is far from it.
    fn fetch_near(&mut self) {
        let Some(t) = &self.tape else { return };
        let k = self.k();
        let (y, h) = (self.top as f32 / k, (self.h as f32 / k).max(1.0));
        let mut near = Vec::new();
        t.within(y - h * 0.5, y + h * 2.0, &mut near);
        let mut keep: HashSet<u64> = HashSet::new();
        let mut jobs: Vec<(usize, Op)> = Vec::new();
        for i in near {
            let o = t.ops[i as usize];
            if o.kind == Kind::Pic {
                keep.insert(self.keys[o.a as usize]);
                jobs.push((o.a as usize, o));
            }
        }
        // Their sizes shape the page, so these are wanted wherever they are.
        for o in t.ops.iter().filter(|o| o.kind == Kind::Pic && t.pics[o.a as usize].unsized_).take(80) {
            jobs.push((o.a as usize, *o));
        }
        for (key, p) in &mut self.pics {
            if !keep.contains(key) {
                p.bmp = Vec::new();
            }
        }
        let held: usize = self.pics.values().filter_map(|p| p.bytes.as_ref()).map(|b| b.len()).sum();
        if held > 8 << 20 {
            for (key, p) in &mut self.pics {
                if !keep.contains(key) {
                    p.bytes = None;
                }
            }
        }
        let page = self.src.as_ref().map_or(self.url(), |s| &s.url).to_string();
        for (n, o) in jobs {
            let key = self.keys[n];
            let e = self.pics.entry(key).or_default();
            if e.busy || e.failed {
                continue;
            }
            let pic: &Pic = &t.pics[n];
            let want = |nat| {
                let r = pic_place(&o, pic, nat, k);
                ((r.2.round() as u32).max(1), (r.3.round() as u32).max(1))
            };
            let close = keep.contains(&key);
            if e.bytes.is_some() && (!close || pic.unsized_ && e.nat.is_none() || e.bmp.iter().any(|b| (b.w as u32, b.h as u32) == clamp(want(e.nat)))) {
                continue;
            }
            e.busy = true;
            let (tx, wake, stop, nav) = (self.tx.clone(), self.o.wake.clone(), self.stop.clone(), self.nav);
            let (have, src, page) = (e.bytes.clone(), pic.src.clone(), page.clone());
            let block = self.o.block.clone();
            let pic = Pic { src: Src::Svg(String::new()), ..pic.clone() };
            net::spawn(false, move || {
                let bytes = have.or_else(|| match src {
                    Src::Svg(s) => Some(Arc::new(s.into_bytes())),
                    Src::Url(u) if block.as_ref().is_some_and(|b| b(&u, &page, What::Image.name())) => None,
                    Src::Url(u) => net::get(&u, What::Image, &page, &stop).ok().map(|x| Arc::new(x.1)),
                });
                let nat = bytes.as_ref().and_then(|b| image::size(b));
                let (mut size, mut bmp) = ((0, 0), None);
                if let (Some(b), true, true) = (&bytes, nat.is_some(), close && !pic.unsized_) {
                    let r = pic_place(&o, &pic, nat, k);
                    size = ((r.2.round() as u32).max(1), (r.3.round() as u32).max(1));
                    bmp = image::decode(b, size.0, size.1);
                }
                let bytes = bytes.filter(|_| nat.is_some());
                let _ = tx.send((nav, Msg::Pic { key, bytes, nat, size, bmp }));
                wake();
            });
        }
    }

    // ---- picture of the page ----

    /// Brings the picture up to date and returns it.
    pub fn print(&mut self) -> &Surface {
        self.surface.resize(self.w, self.h);
        let Some(t) = &self.tape else {
            let bg = if self.o.dark { 0xFF12_1212 } else { 0xFFFF_FFFF };
            self.surface.px.fill(bg);
            return &self.surface;
        };
        let began = Instant::now();
        let mut lit: Vec<(u32, u32, u32)> = self.found.iter().map(|f| (f.0, f.1, 0xFFFF_E066)).collect();
        if let Some(f) = lit.get_mut(self.found_at) {
            f.2 = 0xFFFF_9A3C;
        }
        lit.extend(self.sel.map(|s| (s.0, s.1, 0x6633_88FF)));
        let (pics, keys) = (&self.pics, &self.keys);
        let find = |i: u32, want: (u32, u32)| {
            let b = &pics.get(&keys[i as usize])?.bmp;
            b.iter().find(|b| (b.w as u32, b.h as u32) == clamp(want))
        };
        let nat = |i: u32| pics.get(&keys[i as usize]).and_then(|p| p.nat);
        let sc = Scene { tape: t, scale: self.scale * self.zoom, top: self.top, lit: &lit, lcd: self.o.lcd, pics: &find, nat: &nat };
        let h = self.h as i32;
        let d = self.top - self.shown_top;
        if self.full || d.abs() >= h {
            self.printer.print(&mut self.surface, &sc, 0, h);
        } else {
            if d != 0 {
                self.surface.scroll(d as isize);
                let (a, b) = if d > 0 { (h - d, h) } else { (0, -d) };
                self.printer.print(&mut self.surface, &sc, a, b);
            }
            self.dirty.sort_unstable();
            let mut done = i32::MIN;
            for (a, b) in &self.dirty {
                let (a, b) = ((a - self.top).max(0).max(done), (b - self.top).min(h));
                if a < b {
                    self.printer.print(&mut self.surface, &sc, a, b);
                    done = b;
                }
            }
        }
        self.dirty.clear();
        self.full = false;
        let moved = d != 0;
        self.shown_top = self.top;
        self.prints.push(began.elapsed().as_secs_f32() * 1e6);
        let now = self.began.elapsed().as_secs_f32() * 1000.0;
        if self.times.first_print == 0.0 {
            self.times.first_print = now;
        }
        if self.times.full_print == 0.0 && !self.loading {
            self.times.full_print = now;
        }
        if moved {
            self.fetch_near();
        }
        &self.surface
    }

    /// Bytes held, by what for: tape, packed source, picture files, pictures, glyphs, screen.
    pub fn held(&self) -> [(&'static str, usize); 6] {
        [
            ("tape", self.tape.as_ref().map_or(0, |t| t.size())),
            ("packed source", self.src.as_ref().map_or(0, |s| s.size())),
            ("picture files", self.pics.values().filter_map(|p| p.bytes.as_ref()).map(|b| b.len()).sum()),
            ("pictures", self.pics.values().flat_map(|p| &p.bmp).map(|b| b.px.len() * 4).sum()),
            ("glyphs", self.printer.glyphs.size()),
            ("screen", self.surface.px.len() * 4),
        ]
    }
}

fn clamp(s: (u32, u32)) -> (u32, u32) {
    (s.0.clamp(1, 6000), s.1.clamp(1, 6000))
}

pub const STACK: usize = 16 << 20;

/// A page is made on a thread of its own that ends with the work, stack and all.
fn run(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().stack_size(STACK).spawn(f);
}

struct Loader {
    nav: u64,
    tx: Sender<(u64, Msg)>,
    stop: Arc<AtomicBool>,
    o: Options,
    env: Env,
    css: Map<String, Arc<Blob>>,
}

type Sheets = Receiver<(String, Option<Blob>)>;

impl Loader {
    fn tell(&self, m: Msg) {
        let _ = self.tx.send((self.nav, m));
        (self.o.wake)();
    }

    fn input<'a>(&self, url: &'a str, css: &'a Map<String, Arc<Blob>>, sizes: &'a Map<String, (f32, f32)>, none: &'a HashSet<u32>, status: u32, partial: bool) -> Input<'a> {
        Input { url, css, env: self.env, sizes, toggled: none, status, partial }
    }

    fn load(self, u: String) {
        let mut raw: Vec<u8> = Vec::new();
        // Unpacked as it arrives, so that the top of a long page shows before its end is here.
        let mut out = flate2::write::GzDecoder::new(Vec::new());
        let mut asked: HashSet<String> = HashSet::new();
        let (ctx, crx) = channel();
        let mut open = 0;
        let mut css: Map<String, Arc<Blob>> = Map::default();
        let mut early = false;
        let mut looked = 0;
        let mut kind = String::new();
        let (no_sizes, none) = (Map::default(), HashSet::new());
        let me = &self;
        let mut old = self.css.clone();
        let r = net::fetch(&u, What::Page, "", &me.stop, &mut |h, b| {
            use std::io::Write;
            if raw.is_empty() {
                me.tell(Msg::Byte);
                kind = h.ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                if !is_page(&kind) {
                    return false;
                }
            }
            raw.extend_from_slice(b);
            if h.gz {
                let _ = out.write_all(b);
                let _ = out.flush();
            }
            let text = if h.gz { out.get_ref() } else { &raw };
            if kind == "text/plain" || early {
                return true;
            }
            // Ask for style sheets as soon as their names are here.
            if text.len() >= looked + 4096 || looked == 0 {
                looked = text.len();
                let s = String::from_utf8_lossy(text);
                let doc = Doc::parse(&s);
                let base = base_of(&doc, &h.url);
                for u in sheets(&doc, &base, &me.env) {
                    if asked.insert(u.clone()) {
                        open += me.ask(u, &h.url, &mut css, &mut old, &ctx);
                    }
                }
                while let Ok(x) = crx.try_recv() {
                    open -= 1;
                    open += me.got(x, &h.url, &mut css, &mut old, &mut asked, &ctx);
                }
                // The first screens, once enough of the page is here to fill them.
                if open == 0 && text.len() > 60_000 {
                    let s = whole(&s);
                    let (tape, report, v) = compile(s, &me.input(&h.url, &css, &no_sizes, &none, h.status, true));
                    if (v == Verdict::Yes && report.facts.shown > 1200) || me.o.force {
                        early = true;
                        me.tell(Msg::Tape { tape: Box::new(tape), report, src: None, again: false });
                    }
                }
            }
            true
        });
        let h = match r {
            Ok(h) => h,
            Err(e) => return if self.stop.load(Ordering::Relaxed) { } else { self.tell(Msg::Fail(e)) },
        };
        self.tell(Msg::Html);
        if !is_page(&kind) {
            return self.tell(Msg::No { url: h.url, why: format!("it is not a page but a file ({kind})"), report: Report::default() });
        }
        drop(out);
        let blob = if kind == "text/plain" {
            let t = Blob::new(raw, h.gz, &h.ctype).text().replace('&', "&amp;").replace('<', "&lt;");
            Blob::new(format!("<meta charset=utf-8><pre>{t}</pre>").into_bytes(), false, "")
        } else {
            Blob::new(raw, h.gz, &h.ctype)
        };
        let text = blob.text();
        {
            let doc = Doc::parse(&text);
            let base = base_of(&doc, &h.url);
            for u in sheets(&doc, &base, &self.env) {
                if asked.insert(u.clone()) {
                    open += self.ask(u, &h.url, &mut css, &mut old, &ctx);
                }
            }
            if let Some(hide) = &self.o.hide {
                let (mut classes, mut ids) = (HashSet::new(), HashSet::new());
                for n in doc.below(HTML) {
                    classes.extend(doc.classes(n));
                    ids.extend(doc.attr(n, a::ID));
                }
                let sheet = hide(&h.url, classes.into_iter().map(|c| doc.name(c).to_string()).collect(), ids.into_iter().map(str::to_string).collect());
                if !sheet.is_empty() {
                    css.insert(HIDE.into(), Arc::new(Blob::new(sheet.into_bytes(), false, "text/css; charset=utf-8")));
                }
            }
        }
        self.finish_css(&crx, open, &h.url, &mut css, &mut old, &mut asked, &ctx);
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        self.tell(Msg::Css);
        let (tape, report, v) = compile(&text, &self.input(&h.url, &css, &no_sizes, &none, h.status, false));
        if let (Verdict::No(why), false) = (&v, self.o.force) {
            return self.tell(Msg::No { url: h.url, why: why.clone(), report });
        }
        let src = Source { url: h.url, html: Arc::new(blob), css, status: h.status };
        self.tell(Msg::Tape { tape: Box::new(tape), report, src: Some(src), again: false });
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_css(&self, rx: &Sheets, mut open: i32, page: &str, css: &mut Map<String, Arc<Blob>>, old: &mut Map<String, Arc<Blob>>, asked: &mut HashSet<String>, tx: &Sender<(String, Option<Blob>)>) {
        // A sheet that never comes must not keep the page away for ever.
        let end = Instant::now() + Duration::from_secs(8);
        while open > 0 && !self.stop.load(Ordering::Relaxed) {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(x) => {
                    open -= 1;
                    open += self.got(x, page, css, old, asked, tx);
                }
                Err(_) => break,
            }
        }
    }

    /// Starts fetching a sheet. Gives how many answers will come.
    fn ask(&self, u: String, page: &str, css: &mut Map<String, Arc<Blob>>, old: &mut Map<String, Arc<Blob>>, tx: &Sender<(String, Option<Blob>)>) -> i32 {
        if let Some(b) = old.remove(&u) {
            css.insert(u, b);
            return 0;
        }
        if self.o.block.as_ref().is_some_and(|b| b(&u, page, What::Css.name())) {
            return 0;
        }
        let (tx, stop, page) = (tx.clone(), self.stop.clone(), page.to_string());
        net::spawn(true, move || {
            let b = net::get(&u, What::Css, &page, &stop).inspect_err(|e| if cfg!(unix) { eprintln!("FAILED sheet {e} {u}") }).ok().map(|(h, b)| Blob::new(b, h.gz, &h.ctype));
            let _ = tx.send((u, b));
        });
        1
    }

    fn got(&self, x: (String, Option<Blob>), page: &str, css: &mut Map<String, Arc<Blob>>, old: &mut Map<String, Arc<Blob>>, asked: &mut HashSet<String>, tx: &Sender<(String, Option<Blob>)>) -> i32 {
        let (u, Some(b)) = x else { return 0 };
        let text = b.text();
        css.insert(u.clone(), Arc::new(b));
        let mut n = 0;
        if text.contains("@import") {
            for (i, _) in imports(&strip_comments(text), &self.env) {
                let i = url::join(&u, &i);
                if asked.insert(i.clone()) {
                    n += self.ask(i, page, css, old, tx);
                }
            }
        }
        n
    }
}

fn is_page(kind: &str) -> bool {
    matches!(kind, "text/html" | "application/xhtml+xml" | "text/plain" | "")
}

/// Cuts an unfinished page before its last, half-arrived tag.
fn whole(s: &str) -> &str {
    s.rfind('<').map_or(s, |i| &s[..i])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> View {
        with(None)
    }

    fn with(hide: Option<Hide>) -> View {
        let mut v = View::new(Options { wake: Arc::new(|| {}), block: None, hide, force: false, lcd: true, dark: false });
        v.resize(400, 300, 1.0);
        v
    }

    fn settle(v: &mut View) -> Vec<Event> {
        let mut all = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            all.extend(v.pump());
            if !v.busy() {
                v.print();
                if !v.busy() {
                    return all;
                }
            }
            assert!(Instant::now() < end, "never settles");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// What the ad filter names is gone, and stays gone when the page is made again.
    #[test]
    fn parts_can_be_hidden() {
        let f = std::env::temp_dir().join(format!("press-hide-{}.html", std::process::id()));
        std::fs::write(&f, format!("<title>T</title><div class='promo x' id=one>Buy this now</div><p>{}", "Words to read here. ".repeat(100))).unwrap();
        let mut v = with(Some(Arc::new(|_, classes, ids| {
            assert!(classes.contains(&"promo".to_string()) && ids == ["one"]);
            "a[broken{display:none!important}\n.promo{display:none!important}\n".into()
        })));
        v.go(&format!("file:///{}", f.display()).replace('\\', "/"));
        settle(&mut v);
        assert!(v.tape().unwrap().text.contains("Words") && !v.tape().unwrap().text.contains("Buy"));
        v.resize(700, 300, 1.0);
        settle(&mut v);
        assert!(!v.tape().unwrap().text.contains("Buy"));
        assert!(v.behind().is_empty() && v.history() == (false, false));
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn a_visit() {
        let dir = std::env::temp_dir().join(format!("press-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let word = "Words to read here. ".repeat(300);
        std::fs::write(dir.join("one.html"), format!("<title>One</title><body style='margin:0'><a href=two.html style='display:block;height:50px'>To two</a><details><summary>More</summary>secret</details><p>{word}<p id=end>The needle")).unwrap();
        std::fs::write(dir.join("two.html"), format!("<title>Two</title><p>{word}")).unwrap();
        std::fs::write(dir.join("app.html"), "<div id=root></div><script src=x.js></script>").unwrap();
        let at = |f: &str| format!("file:///{}/{f}", dir.display()).replace('\\', "/");

        let mut v = view();
        v.go(&at("one.html"));
        let ev = settle(&mut v);
        assert!(ev.iter().any(|e| matches!(e, Event::Title(t) if t == "One")));
        assert!(v.max_top() > 1000);

        // Scrolling, finding and jumping stay inside the page.
        v.scroll_to(1 << 30);
        assert_eq!(v.top(), v.max_top());
        v.scroll_to(0);
        assert_eq!(v.find("NEEDLE"), 1);
        assert!(v.top() > 500);
        v.jump("top");
        assert_eq!(v.top(), 0);
        v.select((0, 5), (399, 40));
        assert!(v.selected().unwrap().contains("To two"));

        // Opening a detail makes the page again.
        let y = v.tape().unwrap().ops.iter().find(|o| v.tape().unwrap().text_of(o).contains("More")).unwrap().y as i32;
        assert!(v.click(40, y - 4).is_none());
        settle(&mut v);
        assert!(v.tape().unwrap().text.contains("secret"));

        // A new width gives a new length, and the reader stays at the same words.
        v.scroll_to(900);
        let long = v.max_top();
        v.resize(800, 300, 1.0);
        settle(&mut v);
        assert!(v.max_top() < long && v.top() > 200 && v.top() < 900);

        // Asleep it holds little; awake it is where it was.
        let top = v.top();
        v.sleep();
        assert!(v.held().iter().map(|h| h.1).sum::<usize>() < 4000);
        v.wake();
        settle(&mut v);
        assert!((v.top() - top).abs() <= 1);

        // A link, and back without reading the file again.
        v.scroll_to(0);
        assert!(v.click(20, 10).is_none());
        settle(&mut v);
        assert_eq!(v.tape().unwrap().title, "Two");
        std::fs::remove_file(dir.join("one.html")).unwrap();
        v.back();
        settle(&mut v);
        assert_eq!(v.tape().unwrap().title, "One");
        v.forward();
        settle(&mut v);
        assert!(v.url().ends_with("two.html"));

        // What it cannot show it says, and why.
        v.go(&at("app.html"));
        assert!(settle(&mut v).iter().any(|e| matches!(e, Event::HandOver { why, .. } if why.contains("script"))));
        v.go(&at("none.html"));
        assert!(settle(&mut v).iter().any(|e| matches!(e, Event::Failed(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
