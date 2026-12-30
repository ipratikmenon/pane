//! The reading engine (`press`) in a program of its own: `pane-browser --press`.
//!
//! Pane starts it with the first page that uses it and closes it with the last. It draws into a
//! window inside Pane's. Orders come as lines of JSON on standard input, events go back the same way
//! (`apart` is the other end). It reads whatever the web sends, so it gives up its rights first:
//! it cannot change files or settings, start programs or make new code.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use press::net::{self, What};
use press::paint;
use press::tape::Link;
use press::view::{Event, Options, View};
use serde_json::{json, Value};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{SetScrollInfo, SetWindowTheme};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::agent::base64;
use crate::app::{copy, dark_menus};
use crate::keys::command;
use crate::shields::{strip_tracking, Shields};

/// An order arrived.
const WM_ORDER: u32 = WM_APP + 1;
/// A page has something new.
const WM_NEWS: u32 = WM_APP + 2;

type Rcd = Rc<RefCell<Tab>>;

struct Tab {
    id: u64,
    hwnd: HWND,
    v: View,
    goal: f32,
    pos: f32,
    moving: bool,
    down: Option<(i32, i32)>,
    dragged: bool,
    icon: String,
    title: String,
}

struct Host {
    frame: HWND,
    guard: Sender<Ask>,
    tabs: RefCell<HashMap<u64, Rcd>>,
    size: Cell<(i32, i32)>,
    dark: Cell<bool>,
}

thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}

fn say(v: Value) {
    let mut o = std::io::stdout().lock();
    if writeln!(o, "{v}").and_then(|()| o.flush()).is_err() {
        // Pane is gone.
        std::process::exit(0);
    }
}

// ---- The ad filter, which only one thread may use ----

enum Ask {
    Blocks(String, String, String, Sender<bool>),
    Sheet(String, Vec<String>, Vec<String>, Sender<String>),
    Set(Value),
    Load,
}

fn guard(data: PathBuf) -> Sender<Ask> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let s = Shields::new();
        let lists = data.join("filters");
        s.load(&lists);
        let strings = |v: &Value| v.as_array().map(|a| a.iter().filter_map(|s| Some(s.as_str()?.to_string())).collect::<Vec<_>>()).unwrap_or_default();
        for a in rx {
            match a {
                Ask::Blocks(url, page, kind, to) => {
                    let _ = to.send(s.active_for(&page) && s.blocks(&url, &page, &kind));
                }
                Ask::Sheet(url, classes, ids, to) => {
                    let _ = to.send(s.sheet(&url, classes, ids));
                }
                Ask::Set(o) => {
                    s.on.set(o["on"] == true);
                    *s.allow.borrow_mut() = strings(&o["allow"]).into_iter().collect();
                    *s.hidden.borrow_mut() = o["hidden"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), strings(v))).collect()).unwrap_or_default();
                }
                Ask::Load => {
                    s.load(&lists);
                }
            }
        }
    });
    tx
}

// ---- Pages ----

impl Host {
    fn get(&self, id: u64) -> Option<Rcd> {
        self.tabs.borrow().get(&id).cloned()
    }

    fn tab(&self, id: u64) -> Option<Rcd> {
        if let Some(t) = self.get(id) {
            return Some(t);
        }
        let (cw, ch) = self.size.get();
        let hwnd = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("PanePress"), w!(""), WS_CHILD | WS_VSCROLL, 0, 0, cw, ch, Some(self.frame), None, Some(GetModuleHandleW(None).ok()?.into()), None).ok()?
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, id as isize);
            let _ = SetWindowTheme(hwnd, if self.dark.get() { w!("DarkMode_Explorer") } else { PCWSTR::null() }, None);
        }
        let to = hwnd.0 as isize;
        let (g, g2) = (self.guard.clone(), self.guard.clone());
        let v = View::new(Options {
            wake: Arc::new(move || unsafe {
                let _ = PostMessageW(Some(HWND(to as *mut _)), WM_NEWS, WPARAM(0), LPARAM(0));
            }),
            block: Some(Arc::new(move |url, page, kind| {
                let (tx, rx) = channel();
                let _ = g.send(Ask::Blocks(url.into(), page.into(), kind.into(), tx));
                let no = rx.recv().unwrap_or(false);
                if no {
                    say(json!({ "ev": "blocked", "tab": id, "url": url }));
                }
                no
            })),
            hide: Some(Arc::new(move |url, classes, ids| {
                let (tx, rx) = channel();
                let _ = g2.send(Ask::Sheet(url.into(), classes, ids, tx));
                rx.recv().unwrap_or_default()
            })),
            force: false,
            lcd: lcd(),
            dark: self.dark.get(),
        });
        let t = Rc::new(RefCell::new(Tab { id, hwnd, v, goal: 0.0, pos: 0.0, moving: false, down: None, dragged: false, icon: String::new(), title: String::new() }));
        t.borrow_mut().fit();
        self.tabs.borrow_mut().insert(id, t.clone());
        Some(t)
    }

    fn order(&self, o: &Value) {
        let id = o["tab"].as_u64().unwrap_or(0);
        let n = |k: &str| o[k].as_i64().unwrap_or(0) as i32;
        match o["op"].as_str().unwrap_or("") {
            "shields" => {
                let _ = self.guard.send(Ask::Set(o.clone()));
            }
            "filters" => {
                let _ = self.guard.send(Ask::Load);
            }
            "dark" => {
                self.dark.set(o["on"] == true);
                for t in self.tabs.borrow().values() {
                    t.borrow_mut().v.dark(self.dark.get());
                    unsafe {
                        let _ = SetWindowTheme(t.borrow().hwnd, if self.dark.get() { w!("DarkMode_Explorer") } else { PCWSTR::null() }, None);
                    }
                }
            }
            "place" => {
                let (cw, ch) = (n("w").max(1), n("h").max(1));
                self.size.set((cw, ch));
                unsafe {
                    let _ = SetWindowPos(self.frame, None, n("x"), n("y"), cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if let Some(t) = self.tab(id) {
                    let h = t.borrow().hwnd;
                    unsafe {
                        let _ = SetWindowPos(h, None, 0, 0, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
                        let _ = InvalidateRect(Some(h), None, false);
                    }
                    t.borrow_mut().fit();
                }
            }
            "show" => {
                let Some(t) = self.tab(id) else { return };
                let (h, on) = (t.borrow().hwnd, o["on"] == true);
                if on {
                    t.borrow_mut().v.wake();
                }
                unsafe {
                    let _ = ShowWindow(h, if on { SW_SHOWNA } else { SW_HIDE });
                    if on {
                        let _ = SetWindowPos(self.frame, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    } else if !self.tabs.borrow().values().any(|t| t.try_borrow().is_ok_and(|t| (GetWindowLongW(t.hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0) != 0)) {
                        let _ = ShowWindow(self.frame, SW_HIDE);
                    }
                }
            }
            "go" => {
                let Some(t) = self.tab(id) else { return };
                let url = o["url"].as_str().unwrap_or("");
                let url = press::url::plain(&strip_tracking(url).unwrap_or_else(|| url.into()));
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return say(json!({ "ev": "handover", "tab": id, "url": url, "why": "it is not a web page" }));
                }
                let mut t = t.borrow_mut();
                t.moving = false;
                t.v.go(&url);
                t.state();
            }
            "close" => {
                let t = self.tabs.borrow_mut().remove(&id);
                if let Some(t) = t {
                    t.borrow_mut().v.stop();
                    let h = t.borrow().hwnd;
                    drop(t);
                    unsafe {
                        let _ = DestroyWindow(h);
                    }
                }
                press::mem::tidy();
            }
            op => {
                let Some(t) = self.get(id) else { return };
                if op == "focus" {
                    let h = t.borrow().hwnd;
                    unsafe {
                        let _ = SetFocus(Some(h));
                    }
                    return;
                }
                t.borrow_mut().order(op, o);
            }
        }
    }

    fn moving(&self) -> Vec<Rcd> {
        self.tabs.borrow().values().filter(|t| t.try_borrow().is_ok_and(|t| t.moving)).cloned().collect()
    }
}

impl Tab {
    fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) as f32 / 96.0 }
    }

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        (r.right.max(1), r.bottom.max(1))
    }

    fn fit(&mut self) {
        let (cw, ch) = self.client();
        let k = self.scale();
        self.v.resize(cw as usize, ch as usize, k);
        self.bar();
    }

    fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Tells where the tab is and what it is doing.
    fn state(&self) {
        let (back, forward) = self.v.history();
        say(json!({ "ev": "url", "tab": self.id, "url": self.v.url() }));
        say(json!({ "ev": "history", "tab": self.id, "back": back, "forward": forward, "behind": self.v.behind() }));
        say(json!({ "ev": "loading", "tab": self.id, "on": self.v.loading }));
    }

    fn order(&mut self, op: &str, o: &Value) {
        match op {
            "back" | "forward" | "reload" => {
                self.moving = false;
                match op {
                    "back" => self.v.back(),
                    "forward" => self.v.forward(),
                    _ => self.v.reload(),
                }
                self.state();
            }
            "stop" => {
                self.v.stop();
                self.state();
            }
            "zoom" => self.v.zoom(o["by"].as_f64().unwrap_or(1.0) as f32),
            "find" => {
                self.v.find(o["text"].as_str().unwrap_or(""));
            }
            "findnext" => self.v.find_next(),
            "findstop" => self.v.unfind(),
            "sleep" => {
                if !self.v.busy() {
                    self.v.sleep();
                    press::mem::tidy();
                }
            }
            "wake" => self.v.wake(),
            "shot" => {
                let png = if self.v.tape().is_some() { base64(&paint::png(self.v.print())) } else { String::new() };
                say(json!({ "ev": "result", "n": o["n"], "value": png }));
            }
            _ => {}
        }
        self.redraw();
        self.bar();
    }

    /// Passes on what the page has to say.
    fn news(&mut self) {
        let ev = self.v.pump();
        let gone = ev.iter().any(|e| matches!(e, Event::HandOver { .. } | Event::Failed(_)));
        let id = self.id;
        for e in ev {
            match e {
                Event::Url(u) => say(json!({ "ev": "url", "tab": id, "url": u })),
                Event::Title(t) if gone || t == self.title => {}
                Event::Title(t) => {
                    say(json!({ "ev": "title", "tab": id, "title": t }));
                    self.title = t;
                }
                // The other engine is about to load it: it has not finished.
                Event::Loading(_) if gone => {}
                Event::Loading(on) => {
                    say(json!({ "ev": "loading", "tab": id, "on": on }));
                    if !on {
                        self.find_icon();
                    }
                }
                Event::History { back, forward } => say(json!({ "ev": "history", "tab": id, "back": back, "forward": forward, "behind": self.v.behind() })),
                Event::Redraw => {
                    self.redraw();
                    self.bar();
                }
                Event::HandOver { url, why } => self.hand_over(url, &why),
                Event::Outside(_) => {}
                Event::Failed(why) => say(json!({ "ev": "handover", "tab": id, "url": self.v.url(), "why": why, "failed": true })),
            }
        }
        if !self.v.busy() {
            press::mem::tidy();
        }
    }

    fn hand_over(&self, mut url: String, why: &str) {
        // Where a redirect led has lost the part of the page that was asked for.
        if let Some((_, mark)) = self.v.url().split_once('#').filter(|_| !url.contains('#')) {
            url = format!("{url}#{mark}");
        }
        say(json!({ "ev": "handover", "tab": self.id, "url": url, "why": why }));
    }

    fn find_icon(&mut self) {
        let page = self.v.url().to_string();
        let icon = self.v.tape().and_then(|t| t.icon.clone()).unwrap_or_else(|| format!("{}/favicon.ico", press::url::origin(&page)));
        if icon == self.icon {
            return;
        }
        self.icon.clone_from(&icon);
        let id = self.id;
        net::spawn(false, move || {
            let stop = std::sync::atomic::AtomicBool::new(false);
            let Some(b) = net::get(&icon, What::Image, &page, &stop).ok().and_then(|x| press::image::decode(&x.1, 32, 32)) else { return };
            // Taken apart here and put together again, so that Pane never opens a file from the web.
            say(json!({ "ev": "icon", "tab": id, "png64": base64(&paint::png_of(&b)) }));
        });
    }

    fn draw(&mut self, dc: HDC) {
        let s = self.v.print();
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: s.w as i32, biHeight: -(s.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        unsafe {
            SetDIBitsToDevice(dc, 0, 0, s.w as u32, s.h as u32, 0, 0, 0, s.h as u32, s.px.as_ptr().cast(), &bi, DIB_RGB_COLORS);
        }
    }

    fn now(&mut self) {
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            self.draw(dc);
            ReleaseDC(Some(self.hwnd), dc);
        }
        self.bar();
    }

    fn bar(&self) {
        let h = self.client().1;
        let si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: self.v.max_top() + h - 1,
            nPage: h as u32,
            nPos: self.v.top(),
            nTrackPos: 0,
        };
        unsafe {
            SetScrollInfo(self.hwnd, SB_VERT, &si, true);
        }
    }

    fn at(&self) -> f32 {
        if self.moving { self.goal } else { self.v.top() as f32 }
    }

    fn to(&mut self, y: f32) {
        self.goal = y.clamp(0.0, self.v.max_top() as f32);
        if !self.moving {
            self.pos = self.v.top() as f32;
        }
        self.moving = true;
    }

    fn step(&mut self) {
        let d = self.goal - self.pos;
        self.pos += d * 0.28;
        if d.abs() < 1.0 {
            self.pos = self.goal;
            self.moving = false;
        }
        self.v.scroll_to(self.pos.round() as i32);
        self.now();
    }

    fn click(&mut self, x: i32, y: i32, new: bool) {
        match self.v.link_at(x, y).cloned() {
            Some(Link::Go(u)) if u.starts_with("http") => {
                let page = |u: &str| u.split('#').next().unwrap_or("").to_string();
                if new {
                    say(json!({ "ev": "open", "tab": self.id, "url": u, "background": true }));
                } else if u.contains('#') && page(&u) == page(self.v.url()) {
                    self.v.go(&u);
                } else {
                    // Pane decides which engine it belongs to.
                    say(json!({ "ev": "link", "tab": self.id, "url": u }));
                }
            }
            Some(Link::Go(u)) => say(json!({ "ev": "outside", "tab": self.id, "url": u })),
            Some(_) => {
                if let Some(Event::HandOver { url, why }) = self.v.click(x, y) {
                    self.hand_over(url, &why);
                }
            }
            None => {}
        }
        self.redraw();
        self.bar();
    }
}

fn lcd() -> bool {
    let mut kind = 0u32;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, Some((&raw mut kind).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    kind == 2
}

/// The right button. No page is borrowed while the menu is open.
fn menu(t: &Rcd, x: i32, y: i32) {
    let (id, hwnd, link, sel, (back, forward), url) = {
        let t = t.borrow();
        let link = t.v.link_at(x, y).and_then(|l| if let Link::Go(u) = l { Some(u.clone()) } else { None }).filter(|u| u.starts_with("http"));
        (t.id, t.hwnd, link, t.v.selected().filter(|s| !s.trim().is_empty()), t.v.history(), t.v.url().to_string())
    };
    let name = |n: &str| json!({ "ev": "command", "tab": id, "name": n });
    let mut items: Vec<(String, bool, Value)> = Vec::new();
    let line = || (String::new(), true, Value::Null);
    if let Some(u) = &link {
        items.push(("Open link in new tab".into(), true, json!({ "ev": "open", "tab": id, "url": u, "background": true })));
        items.push(("Copy link".into(), true, json!({ "copy": u })));
        items.push(line());
    }
    if let Some(s) = &sel {
        let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let short: String = one.chars().take(30).collect();
        items.push(("Copy\tCtrl+C".into(), true, json!({ "copy": s })));
        items.push((format!("Search for \u{201c}{short}{}\u{201d}", if short.len() < one.len() { "\u{2026}" } else { "" }), true, json!({ "ev": "open", "tab": id, "search": one.chars().take(500).collect::<String>() })));
        items.push(line());
    }
    if link.is_none() && sel.is_none() {
        items.push(("Back\tAlt+Left".into(), back, name("back")));
        items.push(("Forward\tAlt+Right".into(), forward, name("forward")));
        items.push(("Reload\tCtrl+R".into(), true, name("reload")));
        items.push(line());
        items.push(("Copy address".into(), true, json!({ "copy": url })));
        items.push(("Create QR code for this page".into(), true, name("qr")));
        items.push(("Translate to English (Google)".into(), true, name("translate")));
        items.push(("Hide part of the page".into(), true, name("pick")));
        items.push(("View page source\tCtrl+U".into(), true, name("source")));
        items.push(line());
    }
    items.push(("Open this site with WebView2\tF8".into(), true, name("full")));
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (i, (text, on, _)) in items.iter().enumerate() {
            let _ = if text.is_empty() { AppendMenuW(m, MF_SEPARATOR, 0, None) } else { AppendMenuW(m, MF_STRING | if *on { MF_ENABLED } else { MF_GRAYED }, i + 1, &HSTRING::from(text.replace('&', "&&"))) };
        }
        let mut p = POINT { x, y };
        let _ = ClientToScreen(hwnd, &mut p);
        let n = TrackPopupMenuEx(m, TPM_RETURNCMD.0, p.x, p.y, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        if let Some((_, _, v)) = n.checked_sub(1).and_then(|n| items.get(n)) {
            match v["copy"].as_str() {
                Some(s) => copy(hwnd, s),
                None => say(v.clone()),
            }
        }
    }
}

unsafe extern "system" fn frame_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ORDER => {
            let line = *Box::from_raw(lp.0 as *mut String);
            let host = HOST.with_borrow(Clone::clone);
            if let (Some(host), Ok(o)) = (host, serde_json::from_str::<Value>(&line)) {
                host.order(&o);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let id = GetWindowLongPtrW(h, GWLP_USERDATA) as u64;
    let Some(rc) = HOST.with_borrow(Clone::clone).and_then(|x| x.get(id)) else { return DefWindowProcW(h, m, wp, lp) };
    let xy = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0.into()) < 0;
    if m == WM_RBUTTONUP {
        menu(&rc, xy.0, xy.1);
        return LRESULT(0);
    }
    if m == WM_LBUTTONDOWN || m == WM_RBUTTONDOWN || m == WM_MBUTTONDOWN {
        // Pane ends its address field when it hears that the page was pressed.
        let _ = SetFocus(Some(h));
    }
    if m == WM_LBUTTONUP {
        let _ = ReleaseCapture();
    }
    // Windows may call in the middle of an operation; that one goes on to finish the job.
    let Ok(mut t) = rc.try_borrow_mut() else { return DefWindowProcW(h, m, wp, lp) };
    let t = &mut *t;
    match m {
        WM_NEWS => t.news(),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            t.draw(dc);
            let _ = EndPaint(h, &ps);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEWHEEL => {
            let d = (wp.0 >> 16) as i16 as f32 / 120.0;
            if down(VK_CONTROL) {
                say(json!({ "ev": "key", "tab": id, "vk": if d > 0.0 { 0xbb } else { 0xbd }, "ctrl": true }));
            } else {
                let from = t.at();
                t.to(from - d * 110.0 * t.scale());
            }
        }
        WM_VSCROLL => {
            let page = t.client().1 as f32 * 0.9;
            let at = t.at();
            match SCROLLBAR_COMMAND((wp.0 & 0xFFFF) as i32) {
                SB_THUMBTRACK => {
                    let mut si = SCROLLINFO { cbSize: size_of::<SCROLLINFO>() as u32, fMask: SIF_TRACKPOS, ..Default::default() };
                    let _ = GetScrollInfo(h, SB_VERT, &mut si);
                    t.moving = false;
                    t.v.scroll_to(si.nTrackPos);
                    t.now();
                }
                SB_LINEUP => t.to(at - 60.0),
                SB_LINEDOWN => t.to(at + 60.0),
                SB_PAGEUP => t.to(at - page),
                SB_PAGEDOWN => t.to(at + page),
                _ => {}
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let page = t.client().1 as f32 * 0.9;
            let at = t.at();
            let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
            let k = VIRTUAL_KEY(wp.0 as u16);
            if k == VK_ESCAPE || command(wp.0 as u32, ctrl, shift, alt).is_some() {
                say(json!({ "ev": "key", "tab": id, "vk": wp.0, "ctrl": ctrl, "shift": shift, "alt": alt }));
                return LRESULT(0);
            }
            if alt {
                return DefWindowProcW(h, m, wp, lp);
            }
            match k {
                VK_DOWN => t.to(at + 60.0),
                VK_UP => t.to(at - 60.0),
                VK_SPACE if shift => t.to(at - page),
                VK_NEXT | VK_SPACE => t.to(at + page),
                VK_PRIOR => t.to(at - page),
                VK_HOME => t.to(0.0),
                VK_END => t.to(1e9),
                VK_C if ctrl => {
                    if let Some(s) = t.v.selected() {
                        copy(h, &s);
                    }
                }
                VK_A if ctrl => {
                    let (cw, ch) = t.client();
                    let (top, end) = (t.v.top(), t.v.max_top() + ch);
                    t.v.select((0, -top), (cw, end - top));
                    t.redraw();
                }
                _ => {}
            }
        }
        WM_LBUTTONDOWN => {
            t.down = Some(xy);
            t.dragged = false;
            SetCapture(h);
        }
        WM_MOUSEMOVE => {
            if let Some(d) = t.down {
                if t.dragged || (d.0 - xy.0).abs() + (d.1 - xy.1).abs() > 4 {
                    t.dragged = true;
                    t.v.select(d, xy);
                    t.redraw();
                }
            }
            let c = match t.v.link_at(xy.0, xy.1) {
                Some(Link::More(_)) | None => IDC_ARROW,
                Some(_) => IDC_HAND,
            };
            SetCursor(LoadCursorW(None, c).ok());
        }
        WM_LBUTTONUP => {
            if t.down.take().is_some() && !t.dragged {
                t.v.select((0, 0), (0, 0));
                t.click(xy.0, xy.1, down(VK_CONTROL));
            }
        }
        WM_MBUTTONUP => t.click(xy.0, xy.1, true),
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    LRESULT(0)
}

/// Gives up, for good, what a page engine never needs. What is already open stays usable.
/// The other half is done by Pane: it allows no second process and only so much memory.
fn give_up_rights() -> windows::core::Result<()> {
    use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows::Win32::Security::*;
    use windows::Win32::System::SystemServices::{PROCESS_MITIGATION_DYNAMIC_CODE_POLICY, PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY, PROCESS_MITIGATION_IMAGE_LOAD_POLICY, SE_GROUP_INTEGRITY};
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT | TOKEN_QUERY, &mut token)?;
        let mut sid = PSID::default();
        // Low integrity: Windows then refuses it every change to the user's files and settings.
        ConvertStringSidToSidW(w!("S-1-16-4096"), &mut sid)?;
        let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: SE_GROUP_INTEGRITY as u32 } };
        let r = SetTokenInformation(token, TokenIntegrityLevel, (&raw const label).cast(), size_of_val(&label) as u32 + GetLengthSid(sid));
        LocalFree(Some(HLOCAL(sid.0)));
        let _ = CloseHandle(token);
        r?;
        // Bit 0 of each: no code made while running, no hooks from old programs, no libraries from
        // the network (bit 0) or from places a low process can write to (bit 1).
        let mut code = PROCESS_MITIGATION_DYNAMIC_CODE_POLICY::default();
        code.Anonymous.Flags = 1;
        SetProcessMitigationPolicy(ProcessDynamicCodePolicy, (&raw const code).cast(), size_of_val(&code))?;
        let mut hooks = PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY::default();
        hooks.Anonymous.Flags = 1;
        SetProcessMitigationPolicy(ProcessExtensionPointDisablePolicy, (&raw const hooks).cast(), size_of_val(&hooks))?;
        let mut load = PROCESS_MITIGATION_IMAGE_LOAD_POLICY::default();
        load.Anonymous.Flags = 3;
        SetProcessMitigationPolicy(ProcessImageLoadPolicy, (&raw const load).cast(), size_of_val(&load))
    }
}

pub fn run(parent: isize, data: PathBuf, dark: bool) {
    // A page that breaks the engine must end it, so that Pane notices and uses the other one.
    std::panic::set_hook(Box::new(|_| std::process::abort()));
    let failed = |why: String| say(json!({ "ev": "failed", "why": why }));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        dark_menus();
        let module: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(frame_proc), hInstance: module, lpszClassName: w!("PanePressFrame"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module, lpszClassName: w!("PanePress"), ..Default::default() });
        let frame = match CreateWindowExW(WINDOW_EX_STYLE(0), w!("PanePressFrame"), w!(""), WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN, 0, 0, 800, 600, Some(HWND(parent as *mut _)), None, Some(module), None) {
            Ok(h) => h,
            Err(e) => return failed(e.message()),
        };
        // After the window is inside Pane's, and before anything comes from the web.
        if let Err(e) = give_up_rights() {
            return failed(format!("the reading engine could not be locked down: {}", e.message()));
        }
        HOST.set(Some(Rc::new(Host { frame, guard: guard(data), tabs: RefCell::default(), size: Cell::new((800, 600)), dark: Cell::new(dark) })));

        let to = frame.0 as isize;
        std::thread::spawn(move || {
            for l in std::io::stdin().lock().lines() {
                let Ok(l) = l else { break };
                let p = Box::into_raw(Box::new(l));
                if PostMessageW(Some(HWND(to as *mut _)), WM_ORDER, WPARAM(0), LPARAM(p as isize)).is_err() {
                    drop(Box::from_raw(p));
                }
            }
            // Pane is gone or has no tabs left here. Nothing is kept, so there is nothing to finish.
            std::process::exit(0);
        });

        let mut m = MSG::default();
        loop {
            let moving = HOST.with_borrow(Clone::clone).map(|h| h.moving()).unwrap_or_default();
            if moving.is_empty() {
                if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                    return;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
                continue;
            }
            // Moving: one step for each picture the screen shows.
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            for t in moving {
                if let Ok(mut t) = t.try_borrow_mut() {
                    t.step();
                }
            }
            let _ = DwmFlush();
        }
    }
}
