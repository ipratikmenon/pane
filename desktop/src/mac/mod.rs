//! The window on a Mac: AppKit around `core`, WKWebView for the web, and `press` for pages to read.
//!
//! All of it runs on the main thread. `Core` is only ever borrowed for a moment, never while AppKit or WebKit is
//! called, because these call back when they like.

mod draw;
#[cfg(debug_assertions)]
mod door;
mod find;
mod frame;
mod menus;
mod one;
mod reading;
mod rules;
mod tabmenu;
mod web;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;

use crate::core::{Core, Do, Kind, TabId};
use crate::keys::{self, Cmd};
use crate::shields;
use crate::store::{self, Group};
use draw::{rect, Palette};

/// Tabs that nobody looked at for so long lose their view.
const UNLOAD: Duration = Duration::from_secs(20 * 60);
/// Pages in the reading engine let go of what can be made again.
const SLEEP: Duration = Duration::from_secs(60);

pub struct App {
    pub mtm: MainThreadMarker,
    pub data: PathBuf,
    pub private: bool,
    pub core: RefCell<Core>,
    pub window: Retained<NSWindow>,
    pub frame: Retained<frame::Frame>,
    /// Where pages go.
    pub stage: Retained<Stage>,
    pub field: Retained<NSTextField>,
    pub boss: Retained<Boss>,
    pub dark: Cell<bool>,
    pub engine: OnceCell<web::Engine>,
    pub webs: RefCell<HashMap<TabId, Retained<web::WebPage>>>,
    pub pages: RefCell<HashMap<TabId, Rc<reading::Page>>>,
    /// Closed tabs whose downloads still run.
    pub leaving: RefCell<Vec<Retained<web::WebPage>>>,
    /// Where a tab was, back and forward too, when its view was taken away.
    pub states: RefCell<HashMap<TabId, (String, Retained<AnyObject>)>>,
    /// What is shown instead of a page.
    pub notes: RefCell<HashMap<TabId, String>>,
    /// Since when a tab has been out of sight.
    pub hidden: RefCell<HashMap<TabId, Instant>>,
    /// By site.
    pub icons: RefCell<HashMap<String, Retained<NSImage>>>,
    pub guard: Sender<reading::Ask>,
    pub menu: RefCell<Option<tabmenu::Menu>>,
    pub menu_closed: Cell<Option<Instant>>,
    pub find: OnceCell<find::Bar>,
    notice: RefCell<Option<(Retained<NSBox>, Instant)>>,
    /// The question on screen, for tests to answer.
    pub alert: RefCell<Option<Retained<NSAlert>>>,
    /// Length of what was typed, to tell adding from deleting.
    typed: Cell<usize>,
    asking: Cell<bool>,
    /// The tab that `show` showed last.
    shown: Cell<TabId>,
    dirty: Cell<bool>,
    spinning: Cell<bool>,
    updating: Cell<bool>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
    static START: RefCell<Option<crate::Options>> = const { RefCell::new(None) };
    /// Addresses that the system handed over before the window was there.
    static EARLY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn app() -> Option<Rc<App>> {
    APP.with_borrow(Clone::clone)
}

/// Something that stays on the main thread although it goes through a queue that takes any thread's work.
struct Here<T>(T);
// SAFETY: only used by `later` and `after`, which put it in on the main thread and take it out on the main queue.
unsafe impl<T> Send for Here<T> {}
impl<T> Here<T> {
    fn take(self) -> T {
        self.0
    }
}

/// Runs `f` when the present event is done. Only for the main thread.
pub fn later(f: impl FnOnce(&Rc<App>) + 'static) {
    debug_assert!(MainThreadMarker::new().is_some());
    let f = Here(f);
    DispatchQueue::main().exec_async(move || run_here(f.take()));
}

pub fn after(secs: f64, f: impl FnOnce(&Rc<App>) + 'static) {
    debug_assert!(MainThreadMarker::new().is_some());
    let f = Here(f);
    if let Ok(t) = DispatchTime::try_from(Duration::from_secs_f64(secs)) {
        let _ = DispatchQueue::main().after(t, move || run_here(f.take()));
    }
}

/// From any thread.
pub fn on_main(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    DispatchQueue::main().exec_async(move || run_here(f));
}

fn run_here(f: impl FnOnce(&Rc<App>)) {
    if let Some(a) = app() {
        f(&a);
    }
}

pub fn any<T: Message>(x: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every object is one.
    unsafe { Retained::cast_unchecked(x) }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from)
}

pub fn copy(s: &str) {
    let p = NSPasteboard::generalPasteboard();
    p.clearContents();
    // SAFETY: a constant of AppKit.
    p.setString_forType(&NSString::from_str(s), unsafe { NSPasteboardTypeString });
}

/// A text field without a frame: whoever holds it draws one.
pub fn plain_field(mtm: MainThreadMarker, hint: &str) -> Retained<NSTextField> {
    let f = NSTextField::initWithFrame(NSTextField::alloc(mtm), rect(0.0, 0.0, 100.0, 18.0));
    f.setBezeled(false);
    f.setBordered(false);
    f.setDrawsBackground(false);
    f.setFocusRingType(NSFocusRingType::None);
    f.setUsesSingleLineMode(true);
    f.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if let Some(c) = f.cell() {
        c.setScrollable(true);
        c.setSendsActionOnEndEditing(false);
    }
    f.setPlaceholderString(Some(&NSString::from_str(hint)));
    f.setAccessibilityLabel(Some(&NSString::from_str(hint)));
    f.setAutomaticTextCompletionEnabled(false);
    f
}

pub fn field_look(f: &NSTextField, p: &Palette) {
    f.setFont(Some(&draw::font(13.0, false)));
    f.setTextColor(Some(&draw::color(p.text)));
}

// ---- Views and the one who listens ----

define_class!(
    /// The place of the pages. What it draws itself is seen when a tab is empty or its page did not open.
    // SAFETY: NSView has no rules for subclasses that are broken here.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneStage"]
    pub struct Stage;

    // SAFETY: the signatures are those of NSView.
    impl Stage {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method(setFrameSize:))]
        fn resized(&self, s: NSSize) {
            // SAFETY: the same method of the superclass.
            let _: () = unsafe { msg_send![super(self), setFrameSize: s] };
            if let Some(a) = app() {
                let id = a.core.borrow().tab().id;
                if let Some(p) = a.press(id) {
                    p.fit();
                }
                a.place_extras();
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            let Some(a) = app() else { return };
            let p = a.palette();
            let b = self.bounds();
            draw::fill(b, 0.0, p.bg);
            let id = a.core.borrow().tab().id;
            let note = a.notes.borrow().get(&id).cloned();
            if let Some(n) = &note {
                let w = (b.size.width - 80.0).clamp(100.0, 480.0);
                let (mut y, f, bold) = ((b.size.height * 0.32).round(), draw::font(14.0, false), draw::font(14.0, true));
                for (i, l) in wrap(n, &f, w).iter().enumerate() {
                    draw::text(l, if i == 0 { &bold } else { &f }, rect((b.size.width - w) / 2.0, y, w, 20.0), if i == 0 { p.text } else { p.muted });
                    y += 21.0;
                }
            }
        }
    }
);

/// Breaks a text into lines that fit.
fn wrap(s: &str, f: &NSFont, w: f64) -> Vec<String> {
    let mut v = Vec::new();
    for para in s.split('\n') {
        let mut l = String::new();
        for word in para.split_whitespace() {
            let longer = if l.is_empty() { word.to_string() } else { format!("{l} {word}") };
            if !l.is_empty() && draw::width(&longer, f) > w {
                v.push(std::mem::replace(&mut l, word.into()));
            } else {
                l = longer;
            }
        }
        v.push(l);
    }
    v
}

define_class!(
    /// Hears what the program, the window, the fields and the menus have to say.
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneBoss"]
    pub struct Boss;

    // SAFETY: nothing to keep.
    unsafe impl NSObjectProtocol for Boss {}

    // SAFETY: the signatures are those of the protocol.
    unsafe impl NSApplicationDelegate for Boss {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            if let Some(o) = START.take() {
                App::start(o, self.retain());
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let v: Vec<String> = urls.iter().filter_map(|u| u.absoluteString()).map(|s| s.to_string()).filter(|u| u.starts_with("http") || u.starts_with("file:")).collect();
            match app() {
                Some(a) => v.iter().for_each(|u| a.open(u)),
                None => EARLY.with_borrow_mut(|e| e.extend(v)),
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn ends_with_window(&self, _: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_state(&self, _: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn ending(&self, _: &NSNotification) {
            if let Some(a) = app() {
                a.core.borrow_mut().save();
            }
        }
    }

    // SAFETY: the signatures are those of the protocol.
    unsafe impl NSWindowDelegate for Boss {
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _: &NSNotification) {
            arrange();
        }

        #[unsafe(method(windowDidUpdate:))]
        fn updated(&self, _: &NSNotification) {
            if let Some(a) = app() {
                a.frame.lights(&a);
            }
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn full(&self, _: &NSNotification) {
            arrange();
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn not_full(&self, _: &NSNotification) {
            arrange();
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn key(&self, _: &NSNotification) {
            arrange();
        }

        #[unsafe(method(windowDidResignKey:))]
        fn not_key(&self, n: &NSNotification) {
            let from = n.object();
            later(move |a| {
                let of_menu = a.menu.borrow().as_ref().is_some_and(|m| from.as_ref().is_some_and(|f| std::ptr::eq(Retained::as_ptr(f).cast::<()>(), Retained::as_ptr(&m.panel).cast())) && !m.panel.isKeyWindow());
                if of_menu {
                    a.close_menu();
                }
                a.frame.arrange();
            });
        }

        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn new_screen(&self, _: &NSNotification) {
            later(|a| for p in a.pages.borrow().values() {
                p.fit();
            });
        }
    }

    // SAFETY: the signatures are those of the protocol.
    unsafe impl NSControlTextEditingDelegate for Boss {
        #[unsafe(method(controlTextDidBeginEditing:))]
        fn begins(&self, _: &NSNotification) {
            later(|a| a.frame.setNeedsDisplay(true));
        }

        #[unsafe(method(controlTextDidChange:))]
        fn changes(&self, n: &NSNotification) {
            if let (Some(a), Some(f)) = (app(), n.object()) {
                a.text_changed(&f);
            }
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn ends(&self, _: &NSNotification) {
            later(|a| a.changed());
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, c: &NSControl, _: &NSTextView, s: Sel) -> bool {
            app().is_some_and(|a| a.text_key(c, s))
        }
    }

    // SAFETY: nothing to keep.
    unsafe impl NSTextFieldDelegate for Boss {}

    // SAFETY: the signatures are those of the protocol.
    unsafe impl NSMenuDelegate for Boss {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_update(&self, m: &NSMenu) {
            if let Some(a) = app() {
                menus::update(&a, m);
            }
        }
    }

    // SAFETY: each takes the one who sends it, as AppKit does.
    impl Boss {
        #[unsafe(method(paneAct:))]
        fn act(&self, i: &NSMenuItem) {
            let t = i.representedObject().and_then(|o| o.downcast::<menus::Token>().ok());
            if let (Some(a), Some(t)) = (app(), t) {
                a.do_act(t.ivars().clone());
            }
        }

        #[unsafe(method(findNext:))]
        fn find_next(&self, _: Option<&AnyObject>) {
            later(|a| a.find_again(false));
        }

        #[unsafe(method(findPrevious:))]
        fn find_previous(&self, _: Option<&AnyObject>) {
            later(|a| a.find_again(true));
        }

        #[unsafe(method(findDone:))]
        fn find_done(&self, _: Option<&AnyObject>) {
            later(|a| a.find_close());
        }
    }
);

impl Boss {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: the plain initialiser of NSObject.
        unsafe { msg_send![Self::alloc(mtm), init] }
    }

    pub fn as_delegate(&self) -> &ProtocolObject<dyn NSTextFieldDelegate> {
        ProtocolObject::from_ref(self)
    }

    pub fn as_window_delegate(&self) -> &ProtocolObject<dyn NSWindowDelegate> {
        ProtocolObject::from_ref(self)
    }
}

fn arrange() {
    if let Some(a) = app() {
        a.frame.arrange();
    }
}

// ---- The program ----

pub fn run(o: crate::Options) {
    use std::os::unix::fs::PermissionsExt;
    let mtm = MainThreadMarker::new().expect("the program starts on its main thread");
    // The browser starts itself like this: see `rules`.
    if o.open.as_deref() == Some(UPDATE) {
        match rules::make(&o.data) {
            Ok(n) => println!("{n} rules"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if !o.private {
        let _ = std::fs::set_permissions(&o.data, std::fs::Permissions::from_mode(0o700));
        if !one::first(&o.data, o.open.as_deref()) {
            return;
        }
    }
    let n = NSApplication::sharedApplication(mtm);
    n.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    // Pane brings its own tabs back. The system would write down what the window shows, private or not.
    let d = NSUserDefaults::standardUserDefaults();
    let off = NSNumber::new_bool(false);
    // SAFETY: values of the right kind. They count for this run only and are not written.
    unsafe { d.registerDefaults(&NSDictionary::from_slices(&[&*NSString::from_str("NSQuitAlwaysKeepsWindows")], &[&**off as &AnyObject])) };
    let boss = Boss::new(mtm);
    n.setDelegate(Some(ProtocolObject::from_ref(&*boss)));
    START.set(Some(o));
    n.run();
}

const UPDATE: &str = "--update-rules";

fn dark_now(n: &NSApplication) -> bool {
    // SAFETY: constants of AppKit.
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    // SAFETY: as above.
    n.effectiveAppearance().bestMatchFromAppearancesWithNames(&names).is_some_and(|m| unsafe { m.isEqualToString(NSAppearanceNameDarkAqua) })
}

impl App {
    fn start(o: crate::Options, boss: Retained<Boss>) {
        let mtm = MainThreadMarker::from(&*boss);
        let n = NSApplication::sharedApplication(mtm);
        let screen = NSScreen::mainScreen(mtm).map_or(rect(0.0, 0.0, 1280.0, 800.0), |s| s.visibleFrame());
        let (w, h) = (1200.0f64.min(screen.size.width - 40.0), 820.0f64.min(screen.size.height - 20.0));
        // A private window opens a little off, so that it does not hide the other one.
        let off = if o.private { 24.0 } else { 0.0 };
        let r = rect(screen.origin.x + (screen.size.width - w) / 2.0 + off, screen.origin.y + (screen.size.height - h) / 2.0 - off, w, h);
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable | NSWindowStyleMask::FullSizeContentView;
        // SAFETY: the window is kept by `App`, and released once: see the next line.
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), r, style, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setMinSize(NSSize::new(480.0, 320.0));
        window.setTabbingMode(NSWindowTabbingMode::Disallowed);
        window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
        window.setRestorable(false);
        window.setAcceptsMouseMovedEvents(true);

        let frame = frame::Frame::new(mtm, rect(0.0, 0.0, w, h));
        // SAFETY: the plain initialiser of a view.
        let stage: Retained<Stage> = unsafe { msg_send![Stage::alloc(mtm), initWithFrame: rect(0.0, frame::FRAME_H, w, h - frame::FRAME_H)] };
        stage.setClipsToBounds(true);
        let field = plain_field(mtm, "Search or type an address");
        // SAFETY: the delegate lives as long as the program.
        unsafe { field.setDelegate(Some(boss.as_delegate())) };
        frame.addSubview(&field);
        frame.addSubview(&stage);
        window.setContentView(Some(&frame));
        window.setDelegate(Some(boss.as_window_delegate()));

        // The core has a tab from here on, before anything is drawn.
        let mut core = Core::new(o.data.clone(), o.private);
        let early = EARLY.take();
        let begin = core.start(o.open.as_deref().or(early.first().map(String::as_str)));
        let a = Rc::new(App {
            mtm, guard: reading::guard(o.data.clone()), data: o.data, private: o.private, core: RefCell::new(core), window, frame, stage, field, boss,
            dark: Cell::new(dark_now(&n)), engine: OnceCell::new(), webs: RefCell::default(), pages: RefCell::default(), leaving: RefCell::default(), states: RefCell::default(),
            notes: RefCell::default(), hidden: RefCell::default(), icons: RefCell::default(), menu: RefCell::new(None), menu_closed: Cell::new(None), find: OnceCell::new(),
            notice: RefCell::new(None), alert: RefCell::new(None), typed: Cell::new(0), asking: Cell::new(false), shown: Cell::new(0), dirty: Cell::new(false), spinning: Cell::new(false), updating: Cell::new(false),
        });
        APP.set(Some(a.clone()));
        a.tell_shields();
        menus::install(&a);
        a.watch_keys();
        a.new_look();
        a.frame.arrange();
        a.window.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        n.activateIgnoringOtherApps(true);

        a.act(begin);
        for u in early.iter().skip(usize::from(o.open.is_none())) {
            a.open(u);
        }
        if !a.private {
            one::listen(&a.data);
            after(3.0, |a| a.update_filters());
        }
        let chores = RcBlock::new(|_: std::ptr::NonNull<NSTimer>| run_here(|a| a.chores()));
        // SAFETY: the block stays on the main thread, where the timer runs.
        let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(30.0, true, &chores) };
        // The system may wait a little, to do several things at once.
        t.setTolerance(5.0);
        #[cfg(debug_assertions)]
        door::open();
    }

    pub fn palette(&self) -> &'static Palette {
        if self.dark.get() { &draw::DARK } else { &draw::LIGHT }
    }

    /// Carries out what the core has decided, in order.
    pub fn act(&self, v: Vec<Do>) {
        for d in v {
            match d {
                Do::Load { tab, kind, url } => {
                    self.notes.borrow_mut().remove(&tab);
                    if kind == Kind::Web {
                        self.end_press(tab);
                        self.load_web(tab, &url);
                    } else {
                        self.end_web(tab);
                        self.load_press(tab, &url);
                    }
                    // One engine takes over from the other, and the keys too.
                    let lost = self.window.firstResponder().is_none_or(|r| std::ptr::eq(Retained::as_ptr(&r).cast::<()>(), Retained::as_ptr(&self.window).cast()));
                    if lost && tab == self.active() {
                        self.focus_page();
                    }
                }
                Do::Show(id) => self.show(id),
                Do::End(id) => {
                    self.end_web(id);
                    self.end_press(id);
                    self.notes.borrow_mut().remove(&id);
                    self.states.borrow_mut().remove(&id);
                    self.hidden.borrow_mut().remove(&id);
                }
                // SAFETY: plain orders to a live view.
                Do::Back(id) => self.step(id, |w| unsafe { w.view().goBack(); }, press::view::View::back),
                Do::Forward(id) => self.step(id, |w| unsafe { w.view().goForward(); }, press::view::View::forward),
                Do::Stop(id) => self.step(id, |w| unsafe { w.view().stopLoading() }, press::view::View::stop),
                Do::Reload(id) => {
                    let url = self.core.borrow().tabs.iter().find(|t| t.id == id).map(|t| t.url.clone()).unwrap_or_default();
                    self.unnote(id);
                    if let Some(w) = self.web(id) {
                        w.reload(self, &url);
                    }
                    if let Some(p) = self.press(id) {
                        p.order(self, press::view::View::reload);
                    }
                }
                Do::Zoom(id, z) => {
                    if let Some(w) = self.web(id) {
                        // SAFETY: a plain order.
                        unsafe { w.view().setPageZoom(z) };
                    }
                    if let Some(p) = self.press(id) {
                        p.look(|v| v.zoom(z as f32));
                    }
                }
                Do::Field => self.edit_address(),
                Do::Find => self.find_open(),
                Do::TabMenu => self.toggle_menu(false),
                Do::NameSpace(name) => self.ask_text("Name of this workspace", "", &name, |s| {
                    if let (Some(a), Some(s)) = (app(), s) {
                        let v = a.core.borrow_mut().name_space(&s);
                        a.act(v);
                    }
                }),
                Do::Changed => self.changed(),
                Do::Private => self.start_private(),
                Do::FullScreen => self.window.toggleFullScreen(None),
                Do::Print => match self.web(self.active()) {
                    Some(w) => w.print(self),
                    None => self.notice("Pages in the reading engine cannot be printed. Press F8 to open this site with WebKit."),
                },
                Do::Inspect => {
                    if !self.web(self.active()).is_some_and(|w| w.inspect()) {
                        self.notice("The inspector is only there for pages in WebKit. Press F8 to open this site with WebKit.");
                    }
                }
                Do::Quit => NSApplication::sharedApplication(self.mtm).terminate(None),
            }
        }
    }

    fn step(&self, id: TabId, web: impl FnOnce(&web::WebPage), read: impl FnOnce(&mut press::view::View)) {
        self.unnote(id);
        if let Some(w) = self.web(id) {
            web(&w);
        }
        if let Some(p) = self.press(id) {
            p.order(self, read);
        }
    }

    pub fn run(&self, c: Cmd) {
        let v = self.core.borrow_mut().run(c);
        self.act(v);
    }

    pub fn active(&self) -> TabId {
        self.core.borrow().tab().id
    }

    fn end_web(&self, id: TabId) {
        let w = self.webs.borrow_mut().remove(&id);
        if let Some(w) = w {
            w.drop_view();
            // It still hears how its downloads end.
            if w.ivars().downloads.get() > 0 {
                self.leaving.borrow_mut().push(w);
            }
        }
    }

    /// Shows one tab and hides the others.
    fn show(&self, id: TabId) {
        let noted = self.notes.borrow().contains_key(&id);
        let mut hidden = self.hidden.borrow_mut();
        let mut all: Vec<(TabId, Retained<NSView>)> = self.webs.borrow().iter().map(|(i, w)| (*i, Retained::into_super(Retained::into_super(w.view().clone())))).collect();
        all.extend(self.pages.borrow().iter().map(|(i, p)| (*i, p.view.clone())));
        let had_focus = all.iter().any(|(i, v)| *i != id && !v.isHidden() && self.focus_in(v));
        for (i, v) in &all {
            if *i == id {
                hidden.remove(i);
            } else {
                hidden.entry(*i).or_insert_with(Instant::now);
            }
            v.setHidden(*i != id || noted);
        }
        drop(hidden);
        if let Some(p) = self.press(id) {
            p.look(press::view::View::wake);
            p.fit();
        }
        // The page that is shown takes the keys over from the one that is hidden, and from what was typed for that one.
        if self.shown.replace(id) != id && (had_focus || self.editing()) {
            self.focus_page();
        }
        self.find_close();
        self.stage.setNeedsDisplay(true);
        self.changed();
    }

    fn focus_in(&self, v: &NSView) -> bool {
        self.window.firstResponder().and_then(|r| r.downcast::<NSView>().ok()).is_some_and(|r| r.isDescendantOf(v))
    }

    pub fn focus_page(&self) {
        let id = self.active();
        if let Some(w) = self.web(id) {
            self.window.makeFirstResponder(Some(w.view()));
        } else if let Some(p) = self.press(id) {
            self.window.makeFirstResponder(Some(p.responder()));
        } else {
            self.window.makeFirstResponder(None);
        }
    }

    /// Says something in place of the page.
    pub fn note(&self, id: TabId, text: &str, title: Option<&str>) {
        self.notes.borrow_mut().insert(id, text.into());
        {
            let mut c = self.core.borrow_mut();
            c.on_loading(id, false);
            if let (Some(t), Some(title)) = (c.tabs.iter_mut().find(|t| t.id == id), title) {
                t.title = title.into();
            }
        }
        self.show(self.active());
    }

    pub fn unnote(&self, id: TabId) {
        if self.notes.borrow_mut().remove(&id).is_some() {
            self.show(self.active());
        }
    }

    /// A tab for a window that a page opens, beside the page. Its view comes from WebKit, so nothing is loaded here.
    pub fn adopt(&self, from: TabId) -> Option<TabId> {
        let mut c = self.core.borrow_mut();
        let i = c.tabs.iter().position(|t| t.id == from)?;
        let was = c.active;
        c.new_tab();
        let mut t = c.tabs.pop()?;
        (t.live, t.kind, t.group) = (true, Kind::Web, c.tabs[i].group);
        let id = t.id;
        c.tabs.insert(i + 1, t);
        c.active = if was > i { was + 1 } else { was };
        Some(id)
    }

    pub fn open_beside(&self, from: TabId, url: &str, front: bool) {
        let v = self.core.borrow_mut().open_behind(from, url);
        let new = v.iter().find_map(|d| if let Do::Load { tab, .. } = d { Some(*tab) } else { None });
        self.act(v);
        // It has not been shown, so its wait begins now.
        if let Some(id) = new {
            self.hidden.borrow_mut().entry(id).or_insert_with(Instant::now);
            if front {
                let v = self.core.borrow_mut().select_id(id);
                self.act(v);
            }
        }
    }

    /// An address from outside: another program, or a second start of this one.
    pub fn open(&self, url: &str) {
        let v = self.core.borrow_mut().open(&keys::to_url(url));
        self.act(v);
        self.focus_page();
        self.window.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        NSApplication::sharedApplication(self.mtm).activateIgnoringOtherApps(true);
    }

    pub fn close_at(&self, i: usize) {
        let id = self.core.borrow().tabs.get(i).map(|t| t.id);
        if let Some(id) = id {
            let v = self.core.borrow_mut().close(id);
            self.act(v);
        }
    }

    /// The view of a tab is gone; the tab stays.
    pub fn asleep(&self, id: TabId) {
        self.core.borrow_mut().unload(id);
        self.changed();
    }

    // ---- groups ----

    pub fn fold(&self, i: usize) {
        if let Some(g) = self.core.borrow_mut().groups.get_mut(i) {
            g.collapsed = !g.collapsed;
        }
        self.changed();
    }

    /// Within one group only, so a drag never splits another.
    pub fn move_tab(&self, id: TabId, to: usize) {
        {
            let mut c = self.core.borrow_mut();
            let Some(from) = c.tabs.iter().position(|t| t.id == id) else { return };
            if from == to || c.tabs.get(to).is_none_or(|t| t.group != c.tabs[from].group) {
                return;
            }
            let open = c.tab().id;
            let t = c.tabs.remove(from);
            c.tabs.insert(to, t);
            c.active = c.tabs.iter().position(|t| t.id == open).unwrap_or(0);
        }
        self.changed();
    }

    pub fn to_group(&self, id: TabId, group: Option<u32>) {
        {
            let mut c = self.core.borrow_mut();
            let Some(at) = c.tabs.iter().position(|t| t.id == id) else { return };
            let open = c.tab().id;
            let mut t = c.tabs.remove(at);
            let rest: Vec<Option<u32>> = c.tabs.iter().map(|t| t.group).collect();
            let to = store::slot(&rest, at, t.group, group);
            t.group = group;
            c.tabs.insert(to, t);
            c.active = c.tabs.iter().position(|t| t.id == open).unwrap_or(0);
            let used: Vec<u32> = c.tabs.iter().filter_map(|t| t.group).collect();
            c.groups.retain(|g| used.contains(&g.id));
        }
        self.changed();
    }

    pub fn new_group(&self, id: TabId) {
        self.ask_text("Name of the new group", "", "", move |s| {
            let (Some(a), Some(s)) = (app(), s.filter(|s| !s.trim().is_empty())) else { return };
            let g = {
                let mut c = a.core.borrow_mut();
                let g = c.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
                c.groups.push(Group { id: g, name: s.trim().chars().take(60).collect(), color: (g % 8) as u8, collapsed: false });
                g
            };
            a.to_group(id, Some(g));
        });
    }

    // ---- the address field ----

    pub fn editing(&self) -> bool {
        self.field.currentEditor().is_some()
    }

    pub fn edit_address(&self) {
        self.close_menu();
        self.window.makeKeyWindow();
        self.window.makeFirstResponder(Some(&self.field));
        // Focus alone selects the text too, but not when the field has it already.
        // SAFETY: nobody is named as the sender.
        unsafe { self.field.selectText(None) };
        self.typed.set(self.field.stringValue().length());
        self.frame.setNeedsDisplay(true);
    }

    fn text_changed(&self, f: &AnyObject) {
        let is = |c: &NSTextField| std::ptr::eq(std::ptr::from_ref(f).cast::<()>(), std::ptr::from_ref(c).cast());
        if is(&self.field) {
            return self.complete();
        }
        if self.find.get().is_some_and(|b| is(&b.field)) {
            return self.find_typed();
        }
        let q = self.menu.borrow().as_ref().filter(|m| is(&m.search)).map(|m| m.search.stringValue().to_string());
        if let Some(q) = q {
            self.menu_query(&q);
        }
    }

    /// Fills in the rest of an address that is known, selected, so that typing on replaces it.
    fn complete(&self) {
        let Some(ed) = self.field.currentEditor() else { return };
        let typed = ed.string().to_string();
        let n = typed.encode_utf16().count();
        let longer = n > self.typed.replace(n);
        if !longer || typed.contains(char::is_whitespace) || typed.is_empty() {
            return;
        }
        let bare = |u: &str| {
            let r = u.split_once("://").map_or(u, |x| x.1);
            r.strip_prefix("www.").unwrap_or(r).to_string()
        };
        let full = self.core.borrow().store.suggest(&typed, 10).iter().map(|p| bare(&p.url)).find(|u| u.get(..typed.len()).is_some_and(|s| s.eq_ignore_ascii_case(&typed)));
        let Some(full) = full else { return };
        // The site first; the rest of the address once something after the site is typed.
        let end = full[typed.len()..].find('/').map_or(full.len(), |p| typed.len() + p);
        let rest = &full[typed.len()..if typed.contains('/') { full.len() } else { end }];
        if !rest.is_empty() {
            ed.setString(&NSString::from_str(&format!("{typed}{rest}")));
            ed.setSelectedRange(NSRange::new(n, rest.encode_utf16().count()));
        }
    }

    /// A key in a field that is not text. True when it has been dealt with.
    fn text_key(&self, c: &NSControl, s: Sel) -> bool {
        let is = |x: &NSTextField| std::ptr::eq(std::ptr::from_ref(c).cast::<()>(), std::ptr::from_ref(x).cast());
        if is(&self.field) {
            if s == sel!(insertNewline:) {
                let text = self.field.currentEditor().map_or_else(|| self.field.stringValue(), |e| e.string()).to_string();
                self.window.makeFirstResponder(None);
                let v = self.core.borrow_mut().typed(&text);
                self.act(v);
                self.focus_page();
                return true;
            }
            if s == sel!(cancelOperation:) {
                self.focus_page();
                self.changed();
                return true;
            }
            return false;
        }
        if self.find.get().is_some_and(|b| is(&b.field)) {
            return self.find_key(s);
        }
        self.menu.borrow().as_ref().is_some_and(|m| is(&m.search)) && self.menu_key(s)
    }

    // ---- looks ----

    /// Tabs, titles or buttons look different now. Many changes at once are drawn once.
    pub fn changed(&self) {
        if !self.dirty.replace(true) {
            later(|a| {
                a.dirty.set(false);
                a.refresh();
            });
        }
    }

    fn refresh(&self) {
        self.frame.arrange();
        let (url, title, any) = {
            let c = self.core.borrow();
            (c.tab().url.clone(), c.tab().title.clone(), c.tabs.iter().any(|t| t.loading))
        };
        if !self.editing() {
            self.field.setStringValue(&NSString::from_str(&url));
        }
        // Not drawn, but read out, and shown by Mission Control and the Window menu.
        let title = if self.private { format!("{title} (Private)") } else { title };
        if self.window.title().to_string() != title {
            self.window.setTitle(&NSString::from_str(&title));
        }
        self.renew_menu();
        if any && !self.spinning.replace(true) {
            spin();
        }
    }

    pub fn new_look(&self) {
        let dark = dark_now(&NSApplication::sharedApplication(self.mtm));
        let turned = self.dark.replace(dark) != dark;
        field_look(&self.field, self.palette());
        self.window.setBackgroundColor(Some(&draw::color(self.palette().bg)));
        if turned {
            let all: Vec<_> = self.pages.borrow().values().cloned().collect();
            for p in all {
                p.look(|v| v.dark(dark));
            }
        }
        if turned {
            self.recolour_menu();
        }
        self.find_look();
        self.stage.setNeedsDisplay(true);
        self.changed();
    }

    pub fn title_double_click(&self) {
        let d = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str("AppleActionOnDoubleClick")).map(|s| s.to_string());
        match d.as_deref() {
            Some("Minimize") => self.window.performMiniaturize(None),
            Some("None") => {}
            _ => self.window.performZoom(None),
        }
    }

    /// A few words at the bottom of the page, for a few seconds.
    pub fn notice(&self, text: &str) {
        if let Some((b, _)) = self.notice.borrow_mut().take() {
            b.removeFromSuperview();
        }
        let p = self.palette();
        let f = draw::font(12.5, false);
        let w = draw::width(text, &f).min(self.stage.bounds().size.width - 60.0).max(40.0);
        let b = NSBox::initWithFrame(NSBox::alloc(self.mtm), rect(0.0, 0.0, w + 28.0, 32.0));
        b.setBoxType(NSBoxType::Custom);
        b.setTitlePosition(NSTitlePosition::NoTitle);
        b.setCornerRadius(8.0);
        b.setBorderWidth(1.0);
        b.setContentViewMargins(NSSize::ZERO);
        b.setFillColor(&draw::color(p.tab));
        b.setBorderColor(&draw::color(p.tab_line));
        let l = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        l.setFont(Some(&f));
        l.setTextColor(Some(&draw::color(p.text)));
        l.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        l.setFrame(rect(12.0, 7.0, w + 4.0, 17.0));
        b.addSubview(&l);
        self.stage.addSubview(&b);
        let at = Instant::now();
        *self.notice.borrow_mut() = Some((b, at));
        self.place_extras();
        // SAFETY: the window is a live element.
        unsafe {
            let said = NSDictionary::from_slices(&[NSAccessibilityAnnouncementKey], &[&*any(NSString::from_str(text))]);
            NSAccessibilityPostNotificationWithUserInfo(&self.window, NSAccessibilityAnnouncementRequestedNotification, Some(&said));
        }
        after(6.0, move |a| {
            let mut n = a.notice.borrow_mut();
            if n.as_ref().is_some_and(|x| x.1 == at) {
                if let Some((b, _)) = n.take() {
                    b.removeFromSuperview();
                }
            }
        });
    }

    /// Puts what floats over the page where it belongs.
    pub fn place_extras(&self) {
        let s = self.stage.bounds().size;
        if let Some((b, _)) = self.notice.borrow().as_ref() {
            b.setFrameOrigin(NSPoint::new(14.0, s.height - 46.0));
        }
        if let Some(b) = self.find.get() {
            b.place(s);
        }
    }

    // ---- questions ----

    /// Asks with a sheet. The first button answers to Return; `then` gets the number of the one pressed.
    pub fn ask(&self, title: &str, text: &str, buttons: &[&str], then: impl FnOnce(usize) + 'static) {
        self.sheet(title, text, buttons, None, then);
    }

    fn sheet(&self, title: &str, text: &str, buttons: &[&str], extra: Option<&NSView>, then: impl FnOnce(usize) + 'static) {
        self.close_menu();
        let n = NSAlert::new(self.mtm);
        n.setMessageText(&NSString::from_str(title));
        n.setInformativeText(&NSString::from_str(text));
        for b in buttons {
            let b2 = n.addButtonWithTitle(&NSString::from_str(b));
            if *b == "Cancel" || b.starts_with("Don") {
                b2.setKeyEquivalent(&NSString::from_str(if *b == buttons[0] { "\r" } else { "\u{1b}" }));
            }
        }
        n.setAccessoryView(extra);
        let then = Cell::new(Some(then));
        *self.alert.borrow_mut() = Some(n.clone());
        n.beginSheetModalForWindow_completionHandler(&self.window, Some(&RcBlock::new(move |r: NSModalResponse| {
            if let Some(f) = then.take() {
                let i = (r - NSAlertFirstButtonReturn).max(0) as usize;
                run_here(|a| drop(a.alert.borrow_mut().take()));
                f(i);
            }
        })));
        if let Some(v) = extra {
            // The first field in it takes the keys.
            let f = v.subviews().firstObject().unwrap_or_else(|| v.retain());
            n.window().makeFirstResponder(Some(&f));
        }
    }

    pub fn ask_text(&self, title: &str, text: &str, value: &str, then: impl FnOnce(Option<String>) + 'static) {
        let f = NSTextField::initWithFrame(NSTextField::alloc(self.mtm), rect(0.0, 0.0, 260.0, 24.0));
        f.setStringValue(&NSString::from_str(value));
        let of = f.clone();
        self.sheet(title, text, &["OK", "Cancel"], Some(&f), move |n| then((n == 0).then(|| of.stringValue().to_string())));
    }

    pub fn ask_login(&self, title: &str, text: &str, then: impl FnOnce(Option<(String, String)>) + 'static) {
        let v = NSView::initWithFrame(NSView::alloc(self.mtm), rect(0.0, 0.0, 260.0, 56.0));
        let name = NSTextField::initWithFrame(NSTextField::alloc(self.mtm), rect(0.0, 32.0, 260.0, 24.0));
        let word = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(self.mtm), rect(0.0, 0.0, 260.0, 24.0));
        name.setPlaceholderString(Some(&NSString::from_str("Name")));
        word.setPlaceholderString(Some(&NSString::from_str("Password")));
        v.addSubview(&name);
        v.addSubview(&word);
        // SAFETY: both live as long as the sheet.
        unsafe { name.setNextKeyView(Some(&word)) };
        self.sheet(title, text, &["Sign In", "Cancel"], Some(&v), move |n| then((n == 0).then(|| (name.stringValue().to_string(), word.stringValue().to_string()))));
    }

    /// An address for another program: mail, a call, a shop.
    pub fn outside(&self, from: &str, to: &str) {
        let scheme = to.split(':').next().unwrap_or("").to_string();
        if scheme.is_empty() || ["javascript", "file", "about"].contains(&scheme.as_str()) || self.asking.get() {
            return;
        }
        let Some(url) = NSURL::URLWithString(&NSString::from_str(to)) else { return };
        let ws = NSWorkspace::sharedWorkspace();
        let Some(program) = ws.URLForApplicationToOpenURL(&url) else { return self.notice(&format!("No program here opens \u{201c}{scheme}:\u{201d} addresses")) };
        let name = program.lastPathComponent().map(|s| s.to_string().trim_end_matches(".app").to_string()).unwrap_or_default();
        let who = match shields::site(from) {
            "" => "this page",
            s => s,
        };
        self.asking.set(true);
        self.ask(&format!("Let {who} open {name}?"), &to.chars().take(200).collect::<String>(), &["Don\u{2019}t Open", "Open"], move |n| {
            run_here(|a| a.asking.set(false));
            if n == 1 {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        });
    }

    // ---- keys ----

    /// Pane's own keys come first, also while a page has the focus or does not answer.
    fn watch_keys(&self) {
        let b = RcBlock::new(|e: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit gives a live event.
            let used = app().is_some_and(|a| a.key(unsafe { e.as_ref() }));
            if used { std::ptr::null_mut() } else { e.as_ptr() }
        });
        // SAFETY: the block gives back what it got, or nothing.
        let m = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &b) };
        // It stays until the program ends.
        std::mem::forget(m);
    }

    pub fn key(&self, e: &NSEvent) -> bool {
        // A question comes first, and so does the inspector's own window.
        let ours = e.window(self.mtm).is_none_or(|w| std::ptr::eq(&*w, &*self.window) || self.menu.borrow().as_ref().is_some_and(|m| std::ptr::eq::<NSWindow>(&*w, &***m.panel)));
        if self.window.attachedSheet().is_some() || !ours {
            return false;
        }
        let f = e.modifierFlags();
        let has = |x| f.contains(x);
        let (cmd, shift, alt, ctrl) = (has(NSEventModifierFlags::Command), has(NSEventModifierFlags::Shift), has(NSEventModifierFlags::Option), has(NSEventModifierFlags::Control));
        let c = e.charactersIgnoringModifiers().and_then(|s| s.to_string().chars().next()).unwrap_or(' ').to_ascii_lowercase();
        let Some(c) = shortcut(c, e.keyCode(), cmd, shift, alt, ctrl) else { return false };
        // The menu is a list: Return and the arrows belong to it, all else goes on.
        if c == Cmd::Reopen && self.core.borrow().store.closed.is_empty() {
            return true;
        }
        self.run(c);
        true
    }

    // ---- chores ----

    fn chores(&self) {
        self.core.borrow_mut().save();
        for (id, since) in self.hidden.borrow().iter() {
            if let Some(p) = self.press(*id).filter(|_| since.elapsed() > SLEEP) {
                let mut v = p.v.borrow_mut();
                if !v.busy() && v.tape().is_some() {
                    v.sleep();
                    press::mem::tidy();
                }
            }
        }
        self.unload(UNLOAD);
        self.update_filters();
    }

    /// Newer filter lists, made by a helper process. A private window uses what is there.
    pub fn update_filters(&self) {
        if self.private || self.updating.get() || !rules::stale(&self.data) {
            return;
        }
        let Ok(me) = std::env::current_exe() else { return };
        let Ok(mut c) = std::process::Command::new(me).arg("--data").arg(&self.data).arg(UPDATE).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn() else { return };
        self.updating.set(true);
        std::thread::spawn(move || {
            let ok = c.wait().is_ok_and(|s| s.success());
            on_main(move |a| {
                if ok {
                    a.updating.set(false);
                    a.core.borrow().shields.load(&a.data.join("filters"));
                    let _ = a.guard.send(reading::Ask::Load);
                    if let Some(e) = a.engine.get() {
                        e.rules.reload(a);
                    }
                } else {
                    // No network, it seems. Another try in a while.
                    after(1800.0, |a| a.updating.set(false));
                }
            });
        });
    }

    fn start_private(&self) {
        let Ok(me) = std::env::current_exe() else { return };
        let r = std::process::Command::new(me).arg("--private").arg("--data").arg(&self.data).arg("--search").arg(keys::search_name()).stdin(std::process::Stdio::null()).spawn();
        if let Ok(mut c) = r {
            // Someone has to hear that it ended.
            std::thread::spawn(move || drop(c.wait()));
        }
    }
}

/// Turns the circles that show loading, for as long as something loads.
fn spin() {
    after(1.0 / 30.0, |a| {
        // Out of sight, nobody sees it turn.
        let seen = a.window.occlusionState().contains(NSWindowOcclusionState::Visible);
        let more = a.frame.spin(a);
        if more && seen {
            spin();
        } else {
            a.spinning.set(false);
            if more {
                after(1.0, |a| a.changed());
            }
        }
    });
}

/// The command of a key, with Cmd where other systems have Ctrl. `c` is the character without the modifiers.
pub fn shortcut(c: char, code: u16, cmd: bool, shift: bool, alt: bool, ctrl: bool) -> Option<Cmd> {
    // Tab, F5, F8, F12
    match (code, cmd, ctrl, alt) {
        (48, false, true, false) => return Some(if shift { Cmd::PrevTab } else { Cmd::NextTab }),
        (100, _, false, false) if cmd == shift => return Some(Cmd::Full),
        (96, false, false, false) => return Some(Cmd::Reload),
        (111, false, false, false) => return Some(Cmd::DevTools),
        _ => {}
    }
    if !cmd {
        return None;
    }
    if ctrl {
        return (c == 'f' && !alt && !shift).then_some(Cmd::Expand);
    }
    if alt {
        return (c == 'i' || c == '\u{2c6}').then_some(Cmd::DevTools);
    }
    let vk = match c {
        '[' | '{' => return Some(if shift { Cmd::PrevTab } else { Cmd::Back }),
        ']' | '}' => return Some(if shift { Cmd::NextTab } else { Cmd::Forward }),
        'a'..='z' => c.to_ascii_uppercase() as u32,
        '0'..='9' => c as u32,
        '+' | '=' => 0xbb,
        '-' | '_' => 0xbd,
        // The digits of a keyboard that has them on the shifted keys.
        _ => [29, 18, 19, 20, 21, 23, 22, 26, 28, 25].iter().position(|k| *k == code).map(|n| 0x30 + n as u32)?,
    };
    keys::command(vk, true, shift, false).filter(|c| !matches!(c, Cmd::Source | Cmd::Reader | Cmd::Menu | Cmd::Translate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_a_mac() {
        let k = |c, cmd, shift| shortcut(c, 0, cmd, shift, false, false);
        assert_eq!(k('t', true, false), Some(Cmd::NewTab));
        assert_eq!(k('t', true, true), Some(Cmd::Reopen));
        assert_eq!(k('a', true, true), Some(Cmd::Tabs));
        assert_eq!(k('n', true, true), Some(Cmd::NewPrivate));
        assert_eq!(k('9', true, false), Some(Cmd::TabNumber(9)));
        assert_eq!(k('[', true, false), Some(Cmd::Back));
        assert_eq!(k('=', true, false), Some(Cmd::ZoomIn));
        // These belong to the system or to text.
        for c in ['a', 'c', 'v', 'x', 'z', 'q', 'h', 'm', 'u', 's'] {
            assert_eq!(k(c, true, false), None, "{c}");
        }
        assert_eq!(k('t', false, false), None);
        assert_eq!(shortcut('\t', 48, false, true, false, true), Some(Cmd::PrevTab));
        assert_eq!(shortcut('f', 3, true, false, false, true), Some(Cmd::Expand));
        assert_eq!(shortcut(' ', 100, false, false, false, false), Some(Cmd::Full));
    }
}
