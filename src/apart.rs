//! Engines that run as programs of their own: Servo (`pane-servo.exe`, beside this one) and the
//! reading engine (this program again, see `reading`).
//!
//! Each is started for the first page that uses it and closed with the last. Orders go to it as lines
//! of JSON, and events come back the same way. If one crashes, only its own tabs are lost.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::{AttachThreadInput, OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SendMessageTimeoutW, SMTO_NORMAL, WM_NULL, WM_SETFOCUS};

use crate::engine::{Ask, Event, ExtensionChange, Kind, Page, Popup, Sink, TabId};
use crate::keys::{command, search, Cmd};
use crate::scripts;
use crate::shields::{site, Shields};

struct Running {
    child: Child,
    to: ChildStdin,
    /// Lines from an earlier run must not be taken for this one's.
    run: usize,
    /// Holds the reading engine to one process and a limit of memory, and ends it with Pane.
    _cage: Option<Cage>,
}

struct Cage(HANDLE);

impl Drop for Cage {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A page that needs more than this is an attack or a mistake.
const MOST: usize = 1 << 30;

fn cage(child: &Child) -> windows::core::Result<Cage> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::JobObjects::*;
    unsafe {
        let job = Cage(CreateJobObjectW(None, None)?);
        let mut l = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        l.BasicLimitInformation.ActiveProcessLimit = 1;
        l.ProcessMemoryLimit = MOST;
        SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const l).cast(), size_of_val(&l) as u32)?;
        AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()))?;
        Ok(job)
    }
}

/// The engine's window in Pane's, with its thread.
fn window_of(pane: HWND, process: u32) -> Option<(HWND, u32)> {
    let mut last = None;
    while let Ok(h) = unsafe { FindWindowExW(Some(pane), last, None, None) } {
        let mut p = 0;
        let thread = unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
        if p == process {
            return Some((h, thread));
        }
        last = Some(h);
    }
    None
}

/// How long an engine may hold up Pane before it is ended. Windows calls Pane stuck after five seconds,
/// and noticing takes one and a half.
const PATIENCE: Duration = Duration::from_secs(3);

/// What the watcher of an engine needs.
struct Watch {
    pane: isize,
    msg: u32,
    process: u32,
    /// For ending the engine; owned.
    handle: isize,
    /// The engine is gone.
    ended: Arc<AtomicBool>,
    /// Set by Pane when it gets the watcher's message.
    heard: Arc<AtomicBool>,
}

/// Keeps Pane usable while an engine is stuck.
///
/// Windows gives a window and the windows inside it one queue of input, even across programs, and
/// taking the keyboard from a page waits until the page's program agrees. So one stuck engine stops
/// all of Pane. The two are therefore taken apart while the engine does not answer, and joined again
/// when it does, as typing needs that. That does not free a Pane that waits already: then the engine
/// is ended, which costs only its own tabs.
fn watch(w: Watch) {
    let (pane, handle) = (HWND(w.pane as *mut _), HANDLE(w.handle as *mut _));
    let mine = unsafe { GetWindowThreadProcessId(pane, None) };
    let mut stuck: Option<Instant> = None;
    while !w.ended.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        let Some((h, thread)) = window_of(pane, w.process) else { continue };
        unsafe {
            let answers = SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, 1000, None).0 != 0;
            match (answers, stuck) {
                (false, None) => {
                    stuck = Some(Instant::now());
                    let _ = AttachThreadInput(thread, mine, false);
                    w.heard.store(false, Relaxed);
                    let _ = PostMessageW(Some(pane), w.msg, WPARAM(0), LPARAM(0));
                }
                (false, Some(_)) if w.heard.swap(false, Relaxed) => {
                    // Pane is well, so the engine may take its time.
                    let _ = PostMessageW(Some(pane), w.msg, WPARAM(0), LPARAM(0));
                    stuck = Some(Instant::now());
                }
                (false, Some(since)) if since.elapsed() >= PATIENCE => {
                    let _ = TerminateProcess(handle, 1);
                    break;
                }
                (true, Some(_)) => {
                    stuck = None;
                    let _ = AttachThreadInput(thread, mine, true);
                    if GetForegroundWindow() == pane {
                        // Each had a focus of its own meanwhile.
                        let _ = PostMessageW(Some(pane), WM_SETFOCUS, WPARAM(0), LPARAM(0));
                    }
                }
                _ => {}
            }
        }
    }
    unsafe {
        let _ = CloseHandle(handle);
    }
}

pub struct Apart {
    kind: Kind,
    hwnd: HWND,
    msg: u32,
    data: PathBuf,
    private: bool,
    shields: Rc<Shields>,
    sink: Sink,
    running: RefCell<Option<Running>>,
    runs: Cell<usize>,
    /// Pane still handles messages, for the watcher.
    heard: Arc<AtomicBool>,
    tabs: RefCell<HashSet<TabId>>,
    urls: RefCell<HashMap<TabId, String>>,
    count: Cell<u64>,
    waiting: RefCell<HashMap<u64, Box<dyn FnOnce(String)>>>,
}

fn exe() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.with_file_name("pane-servo.exe");
    p.is_file().then_some(p)
}

/// Whether the Servo add-on is there at all.
pub fn servo_installed() -> bool {
    exe().is_some()
}

impl Apart {
    /// Starts nothing yet. `msg` is posted to `hwnd` for each line, for [`Apart::line`].
    pub fn new(kind: Kind, hwnd: HWND, msg: u32, data: &Path, private: bool, shields: Rc<Shields>, sink: Sink) -> Rc<Self> {
        Rc::new(Apart {
            kind, hwnd, msg, data: data.into(), private, shields, sink, running: RefCell::new(None), runs: Cell::new(0), heard: Arc::default(),
            tabs: RefCell::default(), urls: RefCell::default(), count: Cell::new(0), waiting: RefCell::default(),
        })
    }

    pub fn open(self: &Rc<Self>, tab: TabId, dark: bool) -> Rc<dyn Page> {
        if self.running.borrow().is_none() {
            if let Err(e) = self.start(dark) {
                (self.sink)(tab, Event::Failed(e.to_string()));
            }
        }
        self.tabs.borrow_mut().insert(tab);
        if self.kind == Kind::Press { Rc::new(PressPage(ApartPage { engine: self.clone(), tab })) } else { Rc::new(ApartPage { engine: self.clone(), tab }) }
    }

    fn start(&self, dark: bool) -> std::io::Result<()> {
        let mut c = if self.kind == Kind::Press {
            let mut c = Command::new(std::env::current_exe()?);
            c.arg("--press");
            c
        } else {
            Command::new(exe().ok_or_else(|| std::io::Error::other("pane-servo.exe is missing"))?)
        };
        if dark && self.kind == Kind::Press {
            c.arg("--dark");
        }
        c.arg("--window").arg((self.hwnd.0 as isize).to_string()).arg("--data").arg(&self.data);
        if self.private {
            c.arg("--private");
        }
        const NO_WINDOW: u32 = 0x0800_0000;
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(NO_WINDOW).spawn()?;
        let mut kept = None;
        if self.kind == Kind::Press {
            match cage(&child) {
                Ok(c) => kept = Some(c),
                Err(e) => {
                    // It has been told nothing yet, so it has loaded nothing.
                    let _ = child.kill();
                    return Err(std::io::Error::other(e.message()));
                }
            }
        }
        let (to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let run = self.runs.get() + 1;
        self.runs.set(run);
        let (hwnd, msg) = (self.hwnd.0 as isize, self.msg);
        let (ended, process) = (Arc::new(AtomicBool::new(false)), child.id());
        // Opened while the child is held, so its number cannot have gone to another program.
        if let Ok(h) = unsafe { OpenProcess(PROCESS_TERMINATE, false, process) } {
            let w = Watch { pane: hwnd, msg, process, handle: h.0 as isize, ended: ended.clone(), heard: self.heard.clone() };
            std::thread::spawn(move || watch(w));
        }
        std::thread::spawn(move || {
            let post = |line: Option<String>| {
                let p = line.map_or(0, |l| Box::into_raw(Box::new(l)) as isize);
                unsafe {
                    if PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(run), LPARAM(p)).is_err() && p != 0 {
                        drop(Box::from_raw(p as *mut String));
                    }
                }
            };
            for l in BufReader::new(from).lines() {
                let Ok(l) = l else { break };
                post(Some(l));
            }
            ended.store(true, Relaxed);
            post(None);
        });
        *self.running.borrow_mut() = Some(Running { child, to, run, _cage: kept });
        self.tell_shields();
        Ok(())
    }

    fn send(&self, v: Value) {
        if let Some(r) = self.running.borrow_mut().as_mut() {
            // When it is gone, its reader notices and says so.
            let _ = writeln!(r.to, "{v}");
        }
    }

    /// Sends an order that is answered later.
    fn ask(&self, mut v: Value, done: Box<dyn FnOnce(String)>) {
        let n = self.count.get() + 1;
        self.count.set(n);
        if self.running.borrow().is_none() {
            return done("null".into());
        }
        self.waiting.borrow_mut().insert(n, done);
        v["n"] = n.into();
        self.send(v);
    }

    /// Passes on which sites are not blocked and what is hidden, after a change.
    pub fn tell_shields(&self) {
        self.send(json!({ "op": "shields", "on": self.shields.on.get(), "allow": *self.shields.allow.borrow(), "hidden": *self.shields.hidden.borrow() }));
    }

    pub fn tell_dark(&self, on: bool) {
        self.send(json!({ "op": "dark", "on": on }));
    }

    pub fn new_filters(&self) {
        self.send(json!({ "op": "filters" }));
    }

    /// Deletes the cookies and data of every site, running or not.
    pub fn forget_all(&self) {
        if self.running.borrow().is_some() {
            self.send(json!({ "op": "forget", "url": null }));
        } else if !self.private {
            let _ = std::fs::remove_dir_all(self.data.join("servo"));
        }
    }

    /// Handles the message `msg` that [`Apart::new`] was given.
    pub fn line(self: &Rc<Self>, run: usize, p: isize) {
        if run == 0 {
            return self.heard.store(true, Relaxed);
        }
        let line = (p != 0).then(|| unsafe { *Box::from_raw(p as *mut String) });
        if self.running.borrow().as_ref().is_none_or(|r| r.run != run) {
            return;
        }
        match line {
            Some(l) => {
                if let Ok(v) = serde_json::from_str(&l) {
                    self.told(v);
                }
            }
            None => {
                let gone = self.running.borrow_mut().take();
                if let Some(mut r) = gone {
                    let _ = r.child.wait();
                }
                for f in std::mem::take(&mut *self.waiting.borrow_mut()).into_values() {
                    f("null".into());
                }
                for t in std::mem::take(&mut *self.tabs.borrow_mut()) {
                    (self.sink)(t, Event::Crashed);
                }
            }
        }
    }

    fn told(self: &Rc<Self>, v: Value) {
        let tab = v["tab"].as_u64().unwrap_or(0) as TabId;
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let n = v["n"].as_u64().unwrap_or(0);
        if tab != 0 && v["ev"] != "result" && !self.tabs.borrow().contains(&tab) {
            return;
        }
        // The engine reads what strangers wrote. Should one take it over, it still cannot make Pane
        // open a file or start a program.
        if self.kind == Kind::Press && matches!(v["ev"].as_str(), Some("url" | "link" | "open" | "handover")) && v["url"].as_str().is_some_and(|u| !u.is_empty() && !is_web(u)) {
            return;
        }
        let event = match v["ev"].as_str().unwrap_or("") {
            "result" => {
                let f = self.waiting.borrow_mut().remove(&n);
                if let Some(f) = f {
                    f(text("value"));
                }
                return;
            }
            "failed" => {
                for t in self.tabs.borrow().iter() {
                    (self.sink)(*t, Event::Failed(text("why")));
                }
                return;
            }
            "url" => {
                self.urls.borrow_mut().insert(tab, text("url"));
                Event::Url(text("url"))
            }
            "title" => Event::Title(text("title")),
            "loading" => Event::Loading(v["on"] == true),
            "history" => {
                if let Some(b) = v["behind"].as_array() {
                    (self.sink)(tab, Event::Behind(b.iter().filter_map(|u| Some(u.as_str()?.to_string())).collect()));
                }
                Event::History { back: v["back"] == true, forward: v["forward"] == true }
            }
            "icon" if v["png64"].is_string() => Event::Icon(unbase64(&text("png64"))),
            "link" => Event::Link(text("url")),
            "open" => match v["search"].as_str() {
                Some(s) => Event::Open { url: search(s), background: false },
                None => Event::Open { url: text("url"), background: v["background"] == true },
            },
            "handover" => Event::HandOver { url: text("url"), why: text("why"), failed: v["failed"] == true },
            // A click on an address for writing mail; anything else stays unopened.
            "outside" => {
                let url = text("url");
                if url.to_ascii_lowercase().starts_with("mailto:") {
                    unsafe {
                        windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("open"), &windows::core::HSTRING::from(url), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
                    }
                }
                return;
            }
            "icon" => Event::Icon(v["png"].as_array().map(|a| a.iter().filter_map(|b| b.as_u64().map(|b| b as u8)).collect()).unwrap_or_default()),
            "fullscreen" => Event::Fullscreen(v["on"] == true),
            "blocked" => Event::Blocked(text("url")),
            "cookies" => Event::Cookies(v["count"].as_u64().unwrap_or(0) as usize),
            "crashed" => Event::Crashed,
            "closed" => Event::Closed,
            "message" => Event::Message { from: self.urls.borrow().get(&tab).cloned().unwrap_or_default(), json: text("json") },
            "popup" => Event::Popup { popup: Box::new(ServoPopup { servo: self.clone(), n, used: false }), background: v["background"] == true },
            "permission" => {
                let what = match v["what"].as_str().unwrap_or("") {
                    "location" => "location",
                    "notifications" => "notifications",
                    "camera" => "camera",
                    "microphone" => "microphone",
                    _ => return,
                };
                let s = self.clone();
                let from = self.urls.borrow().get(&tab).cloned().unwrap_or_default();
                Event::Permission(Ask { site: site(&from).into(), what, answer: Some(Box::new(move |yes| s.send(json!({ "op": "answer", "n": n, "yes": yes })))) })
            }
            "key" => {
                let vk = v["vk"].as_u64().unwrap_or(0) as u32;
                match command(vk, v["ctrl"] == true, v["shift"] == true, v["alt"] == true) {
                    Some(c) => Event::Key(c),
                    None => Event::Key(Cmd::Leave),
                }
            }
            "command" => Event::Key(match v["name"].as_str().unwrap_or("") {
                "back" => Cmd::Back,
                "forward" => Cmd::Forward,
                "reload" => Cmd::Reload,
                "pick" => Cmd::Pick,
                "source" => Cmd::Source,
                "full" => Cmd::Full,
                "reader" => Cmd::Reader,
                "qr" => Cmd::Qr,
                "translate" => Cmd::Translate,
                "engine" => Cmd::Engine,
                _ => return,
            }),
            _ => return,
        };
        (self.sink)(tab, event);
    }

    fn closed(&self, tab: TabId) {
        self.urls.borrow_mut().remove(&tab);
        if self.tabs.borrow_mut().remove(&tab) {
            self.send(json!({ "op": "close", "tab": tab }));
        }
        if self.tabs.borrow().is_empty() {
            // Closing its input ends it, and gives back all its memory.
            self.running.borrow_mut().take();
            for f in std::mem::take(&mut *self.waiting.borrow_mut()).into_values() {
                f("null".into());
            }
        }
    }
}

fn is_web(u: &str) -> bool {
    ["http://", "https://"].iter().any(|s| u.get(..s.len()).is_some_and(|x| x.eq_ignore_ascii_case(s)))
}

/// Of base64 as our own program writes it.
fn unbase64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => break,
        };
        acc = acc << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    out
}

struct ServoPopup {
    servo: Rc<Apart>,
    n: u64,
    used: bool,
}

impl Popup for ServoPopup {
    fn open(mut self: Box<Self>, tab: TabId, _: bool) -> Rc<dyn Page> {
        self.used = true;
        let page = self.servo.open(tab, false);
        self.servo.send(json!({ "op": "adopt", "tab": tab, "n": self.n }));
        page
    }
    fn servo(&self) -> bool {
        true
    }
}

impl Drop for ServoPopup {
    fn drop(&mut self) {
        if !self.used {
            self.servo.send(json!({ "op": "drop", "n": self.n }));
        }
    }
}

struct ApartPage {
    engine: Rc<Apart>,
    tab: TabId,
}

impl ApartPage {
    fn op(&self, op: &str) {
        self.engine.send(json!({ "op": op, "tab": self.tab }));
    }
    fn run(&self, js: String) {
        self.eval(&js, Box::new(|_| {}));
    }
}

impl Drop for ApartPage {
    fn drop(&mut self) {
        self.engine.closed(self.tab);
    }
}

impl Page for ApartPage {
    fn go(&self, url: &str) {
        self.engine.send(json!({ "op": "go", "tab": self.tab, "url": url }));
    }
    fn back(&self) {
        self.op("back");
    }
    fn forward(&self) {
        self.op("forward");
    }
    fn reload(&self) {
        self.op("reload");
    }
    fn stop(&self) {
        self.op("stop");
    }
    fn place(&self, r: RECT) {
        self.engine.send(json!({ "op": "place", "x": r.left, "y": r.top, "w": r.right - r.left, "h": r.bottom - r.top }));
    }
    fn show(&self, on: bool) {
        self.engine.send(json!({ "op": "show", "tab": self.tab, "on": on }));
    }
    fn focus(&self) {
        self.op("focus");
    }
    fn zoom(&self, by: f64) {
        self.engine.send(json!({ "op": "zoom", "tab": self.tab, "by": by }));
    }
    fn eval(&self, js: &str, done: Box<dyn FnOnce(String)>) {
        self.engine.ask(json!({ "op": "eval", "tab": self.tab, "js": js }), done);
    }
    fn shot(&self, to: PathBuf, done: Box<dyn FnOnce(bool)>) {
        self.engine.ask(json!({ "op": "shot", "tab": self.tab, "to": to }), Box::new(|r| done(r == "true")));
    }
    // Servo slows a hidden page down by itself, and cannot stop one.
    fn sleep(&self) {}
    fn wake(&self) {}
    fn mute(&self, on: bool) {
        self.run(format!("document.querySelectorAll('video,audio').forEach(m=>m.muted={on})"));
    }
    fn find(&self, text: &str) {
        self.run(scripts::find(Some(text)));
    }
    fn find_next(&self) {
        self.run(scripts::find(None));
    }
    fn find_stop(&self) {
        self.run("getSelection().removeAllRanges()".into());
    }
    fn cookies(&self, url: &str) {
        self.engine.send(json!({ "op": "cookies", "tab": self.tab, "url": url }));
    }
    fn forget(&self, url: Option<&str>) {
        self.engine.send(json!({ "op": "forget", "tab": self.tab, "url": url }));
    }
    // Servo has no extensions, printing or developer tools of its own.
    fn extensions(&self, _: ExtensionChange) {}
    fn print(&self) {}
    fn devtools(&self) {}
}

/// A page to read. It runs no scripts and keeps no cookies; what needs either is done by WebView2
/// after a change of engine, which `app` sees to.
struct PressPage(ApartPage);

impl PressPage {
    fn send(&self, mut v: Value) {
        v["tab"] = self.0.tab.into();
        self.0.engine.send(v);
    }
}

impl Page for PressPage {
    fn go(&self, url: &str) {
        self.0.go(url);
    }
    fn back(&self) {
        self.0.back();
    }
    fn forward(&self) {
        self.0.forward();
    }
    fn reload(&self) {
        self.0.reload();
    }
    fn stop(&self) {
        self.0.stop();
    }
    fn place(&self, r: RECT) {
        self.send(json!({ "op": "place", "x": r.left, "y": r.top, "w": r.right - r.left, "h": r.bottom - r.top }));
    }
    fn show(&self, on: bool) {
        self.0.show(on);
    }
    fn focus(&self) {
        self.0.focus();
    }
    fn zoom(&self, by: f64) {
        self.0.zoom(by);
    }
    /// Nothing runs here. The one question asked of any page is whether text was typed: never.
    fn eval(&self, _: &str, done: Box<dyn FnOnce(String)>) {
        done("false".into());
    }
    fn shot(&self, to: PathBuf, done: Box<dyn FnOnce(bool)>) {
        // It may not write files, so it sends the picture.
        self.0.engine.ask(json!({ "op": "shot", "tab": self.0.tab }), Box::new(move |r| {
            let png = unbase64(&r);
            done(png.starts_with(b"\x89PNG") && std::fs::write(to, png).is_ok());
        }));
    }
    fn sleep(&self) {
        self.0.op("sleep");
    }
    fn wake(&self) {
        self.0.op("wake");
    }
    fn mute(&self, _: bool) {}
    fn find(&self, text: &str) {
        self.send(json!({ "op": "find", "text": text }));
    }
    fn find_next(&self) {
        self.0.op("findnext");
    }
    fn find_stop(&self) {
        self.0.op("findstop");
    }
    fn cookies(&self, _: &str) {
        (self.0.engine.sink)(self.0.tab, Event::Cookies(0));
    }
    fn forget(&self, _: Option<&str>) {}
    fn extensions(&self, _: ExtensionChange) {}
    fn print(&self) {}
    fn devtools(&self) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_reading_engine_names_only_web_addresses() {
        assert!(super::is_web("https://a.com/") && super::is_web("HTTP://a.com"));
        for u in ["file:///C:/a", "\\\\host\\share", "httpx://a", "ms-settings:", "javascript:1", "", "h"] {
            assert!(!super::is_web(u), "{u}");
        }
    }

    #[test]
    fn base64_there_and_back() {
        for n in 0..20u8 {
            let b: Vec<u8> = (0..n).map(|i| i.wrapping_mul(77)).collect();
            assert_eq!(super::unbase64(&crate::agent::base64(&b)), b);
        }
    }
}
