//! Pages in the reading engine, `press`. It draws a picture of what is in view; an empty scroll view of the page's
//! length lies on top, so that scrolling feels as it does everywhere on a Mac.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_core_foundation::CFData;
use objc2_core_graphics::*;
use objc2_foundation::*;
use objc2_quartz_core::{CAMediaTimingFunction, CATransaction};
use press::net::{self, What};
use press::tape::Link;
use press::view::{Event, Options, View};

use super::{app, menus, on_main, App};
use crate::core::TabId;
use crate::keys::Cmd;
use crate::shields::{strip_tracking, Shields};

// ---- The ad filter, which only one thread may use ----

pub enum Ask {
    Blocks(String, String, String, Sender<bool>),
    Sheet(String, Vec<String>, Vec<String>, Sender<String>),
    /// Whether it is on, and the sites where it is off.
    Set(bool, Vec<String>),
    Load,
}

pub fn guard(data: PathBuf) -> Sender<Ask> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let s = Shields::new();
        let lists = data.join("filters");
        s.load(&lists);
        for a in rx {
            match a {
                Ask::Blocks(url, page, kind, to) => {
                    let _ = to.send(s.active_for(&page) && s.blocks(&url, &page, &kind));
                }
                Ask::Sheet(url, classes, ids, to) => {
                    let _ = to.send(s.sheet(&url, classes, ids));
                }
                Ask::Set(on, allow) => {
                    s.on.set(on);
                    *s.allow.borrow_mut() = allow.into_iter().collect();
                }
                Ask::Load => {
                    s.load(&lists);
                }
            }
        }
    });
    tx
}

// ---- Views ----

define_class!(
    /// Shows the picture.
    // SAFETY: NSView has no rules for subclasses that are broken here.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PanePressPicture"]
    #[ivars = TabId]
    struct Picture;

    // SAFETY: the signatures are those of NSView.
    impl Picture {
        #[unsafe(method(wantsUpdateLayer))]
        fn wants(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update(&self) {
            if let Some(p) = app().and_then(|a| a.press(*self.ivars())) {
                p.draw();
            }
        }
    }
);

#[derive(Default)]
struct DocVars {
    id: TabId,
    /// Where the button went down, in device pixels of the page.
    down: Cell<Option<(i32, i32)>>,
    dragged: Cell<bool>,
}

define_class!(
    /// The page as the user touches it: as long as the page, and empty.
    // SAFETY: NSView has no rules for subclasses that are broken here.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PanePressPage"]
    #[ivars = DocVars]
    struct Doc;

    // SAFETY: nothing to keep.
    unsafe impl NSObjectProtocol for Doc {}

    // SAFETY: the signatures are those of the system.
    impl Doc {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn first(&self) -> bool {
            true
        }

        #[unsafe(method(scrolled:))]
        fn scrolled(&self, _: &NSNotification) {
            if let Some(p) = self.page() {
                p.scrolled();
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn tracking(&self) {
            for t in &self.trackingAreas() {
                self.removeTrackingArea(&t);
            }
            let o = NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::CursorUpdate | NSTrackingAreaOptions::ActiveInKeyWindow | NSTrackingAreaOptions::InVisibleRect;
            // SAFETY: the view is the owner, and the area goes with it.
            let t = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, o, Some(self), None) };
            self.addTrackingArea(&t);
            // SAFETY: as the documentation asks.
            unsafe { msg_send![super(self), updateTrackingAreas] }
        }

        #[unsafe(method(cursorUpdate:))]
        fn cursor(&self, e: &NSEvent) {
            self.point(e);
        }

        #[unsafe(method(mouseMoved:))]
        fn moved(&self, e: &NSEvent) {
            self.point(e);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            if let Some(w) = self.window() {
                w.makeFirstResponder(Some(self));
            }
            self.ivars().down.set(self.page().map(|p| p.on_page(self.place(e))));
            self.ivars().dragged.set(false);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let (Some(from), Some(p)) = (self.ivars().down.get(), self.page()) else { return };
            let to = p.on_page(self.place(e));
            if self.ivars().dragged.get() || (from.0 - to.0).abs() + (from.1 - to.1).abs() > 6 {
                self.ivars().dragged.set(true);
                p.select(from, to);
                self.autoscroll(e);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            let down = self.ivars().down.take();
            if let (Some(_), false, Some(p)) = (down, self.ivars().dragged.get(), self.page()) {
                p.select((0, 0), (0, 0));
                p.click(self.place(e), e.modifierFlags().contains(NSEventModifierFlags::Command));
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn middle_up(&self, e: &NSEvent) {
            if let (2, Some(p)) = (e.buttonNumber(), self.page()) {
                p.click(self.place(e), true);
            }
        }

        #[unsafe(method_id(menuForEvent:))]
        fn menu_for(&self, e: &NSEvent) -> Option<Retained<NSMenu>> {
            (|| {
                self.page()?.menu(self.place(e))
            })()
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let Some(p) = self.page() else { return };
            let f = e.modifierFlags();
            let (cmd, shift, alt) = (f.contains(NSEventModifierFlags::Command), f.contains(NSEventModifierFlags::Shift), f.contains(NSEventModifierFlags::Option));
            let page = p.height() * 0.9;
            match e.keyCode() {
                125 if cmd => p.glide(f64::MAX),
                126 if cmd => p.glide(0.0),
                125 if alt => p.by(page),
                126 if alt => p.by(-page),
                125 => p.by(60.0),
                126 => p.by(-60.0),
                49 if shift => p.by(-page),
                49 | 121 => p.by(page),
                116 => p.by(-page),
                115 => p.glide(0.0),
                119 => p.glide(f64::MAX),
                123 if cmd => super::later(|a| a.run(Cmd::Back)),
                124 if cmd => super::later(|a| a.run(Cmd::Forward)),
                // SAFETY: the same method of the superclass.
                _ => unsafe { msg_send![super(self), keyDown: e] },
            }
        }

        #[unsafe(method(copy:))]
        fn copy(&self, _: Option<&AnyObject>) {
            if let Some(s) = self.page().and_then(|p| p.v.borrow().selected()) {
                super::copy(&s.replace("\r\n", "\n"));
            }
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _: Option<&AnyObject>) {
            if let Some(p) = self.page() {
                p.select((0, 0), p.on_page(NSPoint::new(self.bounds().size.width, self.bounds().size.height)));
            }
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, i: &NSMenuItem) -> bool {
            i.action() != Some(sel!(copy:)) || self.page().is_some_and(|p| p.v.borrow().selected().is_some())
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn role(&self) -> Option<Retained<NSString>> {
            // SAFETY: a constant of AppKit.
            Some(unsafe { NSAccessibilityStaticTextRole }.retain())
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn label(&self) -> Option<Retained<NSString>> {
            self.page().and_then(|p| p.v.borrow().tape().map(|t| NSString::from_str(&t.title)))
        }

        #[unsafe(method_id(accessibilityValue))]
        fn value(&self) -> Option<Retained<AnyObject>> {
            self.page().and_then(|p| p.v.borrow().tape().map(|t| super::any(NSString::from_str(&t.text.replace('\u{1}', "")))))
        }
    }
);

impl Doc {
    fn page(&self) -> Option<Rc<Page>> {
        app()?.press(self.ivars().id)
    }

    fn place(&self, e: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(e.locationInWindow(), None)
    }

    fn point(&self, e: &NSEvent) {
        let hand = self.page().is_some_and(|p| {
            let (x, y) = p.in_view(self.place(e));
            matches!(p.v.borrow().link_at(x, y), Some(l) if !matches!(l, Link::More(_)))
        });
        if hand { NSCursor::pointingHandCursor() } else { NSCursor::arrowCursor() }.set();
    }
}

/// A tab's page in the reading engine.
pub struct Page {
    pub id: TabId,
    pub v: RefCell<View>,
    /// Holds both views below.
    pub view: Retained<NSView>,
    picture: Retained<Picture>,
    scroll: Retained<NSScrollView>,
    doc: Retained<Doc>,
    /// The scroll view is being moved to where the page is, not by the user.
    quiet: Cell<bool>,
    icon: RefCell<String>,
    title: RefCell<String>,
}

impl Page {
    fn new(a: &App, id: TabId) -> Rc<Self> {
        let mtm = a.mtm;
        let r = a.stage.bounds();
        let (g, g2) = (a.guard.clone(), a.guard.clone());
        // Many answers at once need only one look.
        let asked = Arc::new(AtomicBool::new(false));
        let v = View::new(Options {
            wake: Arc::new(move || {
                if !asked.swap(true, Ordering::AcqRel) {
                    let asked = asked.clone();
                    on_main(move |a| {
                        asked.store(false, Ordering::Release);
                        if let Some(p) = a.press(id) {
                            p.news(a);
                        }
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
            // macOS draws no coloured edges either.
            lcd: false,
            dark: a.dark.get(),
        });
        let view = NSView::initWithFrame(NSView::alloc(mtm), r);
        // SAFETY: the plain initialisers of views.
        let picture: Retained<Picture> = unsafe { msg_send![super(Picture::alloc(mtm).set_ivars(id)), initWithFrame: r] };
        let doc: Retained<Doc> = unsafe { msg_send![super(Doc::alloc(mtm).set_ivars(DocVars { id, ..DocVars::default() })), initWithFrame: r] };
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), r);
        let all = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
        picture.setWantsLayer(true);
        picture.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::OnSetNeedsDisplay);
        picture.setLayerContentsPlacement(NSViewLayerContentsPlacement::TopLeft);
        for v in [&view, &**picture, &**scroll] {
            v.setAutoresizingMask(all);
        }
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setAutohidesScrollers(true);
        // The picture ends where the page ends, so there is nothing to show beyond it.
        scroll.setVerticalScrollElasticity(NSScrollElasticity::None);
        scroll.setHorizontalScrollElasticity(NSScrollElasticity::None);
        scroll.setDocumentView(Some(&doc));
        let clip = scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        // SAFETY: the method takes a notification. The centre forgets views that are gone.
        unsafe { NSNotificationCenter::defaultCenter().addObserver_selector_name_object(&doc, sel!(scrolled:), Some(NSViewBoundsDidChangeNotification), Some(&clip)) };
        view.addSubview(&picture);
        view.addSubview(&scroll);
        view.setHidden(true);
        a.stage.addSubview(&view);
        let p = Rc::new(Self { id, v: RefCell::new(v), view, picture, scroll, doc, quiet: Cell::new(false), icon: RefCell::default(), title: RefCell::default() });
        p.fit();
        p
    }

    fn k(&self) -> f64 {
        self.view.window().map_or(1.0, |w| w.backingScaleFactor())
    }

    pub fn height(&self) -> f64 {
        self.view.bounds().size.height
    }

    pub fn responder(&self) -> &NSResponder {
        &self.doc
    }

    /// The window has a new size, or moved to another screen.
    pub fn fit(&self) {
        let (k, s) = (self.k(), self.view.bounds().size);
        self.v.borrow_mut().resize(((s.width * k).round() as usize).max(1), ((s.height * k).round() as usize).max(1), k as f32);
        self.sync();
    }

    /// Makes the scroll view as long as the page and puts it where the page is.
    fn sync(&self) {
        let (k, s) = (self.k(), self.view.bounds().size);
        let (top, most) = {
            let v = self.v.borrow();
            (f64::from(v.top()), f64::from(v.max_top()))
        };
        self.quiet.set(true);
        self.doc.setFrameSize(NSSize::new(s.width, s.height + most / k));
        let clip = self.scroll.contentView();
        if (clip.bounds().origin.y * k - top).abs() >= 1.0 {
            clip.setBoundsOrigin(NSPoint::new(0.0, top / k));
            self.scroll.reflectScrolledClipView(&clip);
        }
        self.quiet.set(false);
        self.picture.setNeedsDisplay(true);
    }

    fn scrolled(&self) {
        if !self.quiet.get() {
            let y = self.scroll.contentView().bounds().origin.y * self.k();
            // The view may be in use further up, when it was moved from there.
            if let Ok(mut v) = self.v.try_borrow_mut() {
                v.scroll_to(y.round() as i32);
            }
            self.picture.setNeedsDisplay(true);
        }
    }

    pub fn by(&self, d: f64) {
        self.glide(self.scroll.contentView().bounds().origin.y + d);
    }

    pub fn glide(&self, y: f64) {
        let most = (self.doc.frame().size.height - self.height()).max(0.0);
        let y = y.clamp(0.0, most);
        let clip = self.scroll.contentView();
        NSAnimationContext::runAnimationGroup(&RcBlock::new(|c: std::ptr::NonNull<NSAnimationContext>| {
            // SAFETY: AppKit gives a live object, and the name is one of its constants.
            unsafe {
                let c = c.as_ref();
                c.setDuration(0.18);
                c.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(objc2_quartz_core::kCAMediaTimingFunctionEaseOut)));
            }
            clip.animator().setBoundsOrigin(NSPoint::new(0.0, y));
        }));
        self.scroll.reflectScrolledClipView(&clip);
    }

    fn draw(&self) {
        // The page may be busy further up; that one asks for a picture again.
        let Ok(mut v) = self.v.try_borrow_mut() else { return };
        let s = v.print();
        if s.w == 0 || s.h == 0 {
            return;
        }
        // SAFETY: numbers may be read as bytes.
        let bytes = unsafe { std::slice::from_raw_parts(s.px.as_ptr().cast::<u8>(), s.px.len() * 4) };
        let data = CFData::from_bytes(bytes);
        // SAFETY: a constant of the system.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        let info = CGBitmapInfo(CGImageAlphaInfo::NoneSkipFirst.0 | CGImageByteOrderInfo::Order32Little.0);
        // SAFETY: the sizes are those of the picture, and there is no table.
        let i = unsafe { CGImage::new(s.w, s.h, 8, 32, s.w * 4, space.as_deref(), info, CGDataProvider::with_cf_data(Some(&data)).as_deref(), std::ptr::null(), false, CGColorRenderingIntent::RenderingIntentDefault) };
        if let (Some(i), Some(l)) = (i, self.picture.layer()) {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            l.setContentsScale(self.k());
            // SAFETY: a CGImage is what a layer shows.
            unsafe { l.setContents(Some(&*(std::ptr::from_ref::<CGImage>(&i).cast::<AnyObject>()))) };
            CATransaction::commit();
        }
    }

    /// Device pixels below the top left corner of the view.
    fn in_view(&self, p: NSPoint) -> (i32, i32) {
        let (k, top) = (self.k(), self.v.borrow().top());
        ((p.x * k) as i32, (p.y * k) as i32 - top)
    }

    fn on_page(&self, p: NSPoint) -> (i32, i32) {
        let k = self.k();
        ((p.x * k) as i32, (p.y * k) as i32)
    }

    fn select(&self, from: (i32, i32), to: (i32, i32)) {
        let mut v = self.v.borrow_mut();
        let top = v.top();
        v.select((from.0, from.1 - top), (to.0, to.1 - top));
        self.picture.setNeedsDisplay(true);
    }

    // ---- what the page tells ----

    fn state(&self, a: &App) {
        let (url, (back, forward), behind, loading) = {
            let v = self.v.borrow();
            (v.url().to_string(), v.history(), v.behind(), v.loading)
        };
        let d = {
            let mut c = a.core.borrow_mut();
            let mut d = c.on_url(self.id, &url);
            d.extend(c.on_history(self.id, back, forward, behind));
            d.extend(c.on_loading(self.id, loading));
            d
        };
        a.act(d);
    }

    fn news(&self, a: &Rc<App>) {
        let ev = self.v.borrow_mut().pump();
        let gone = ev.iter().any(|e| matches!(e, Event::HandOver { .. } | Event::Failed(_)));
        let id = self.id;
        let mut d = Vec::new();
        for e in ev {
            let mut c = a.core.borrow_mut();
            match e {
                Event::Url(u) => d.extend(c.on_url(id, &u)),
                Event::Title(t) if gone || t == *self.title.borrow() => {}
                Event::Title(t) => {
                    d.extend(c.on_title(id, &t));
                    *self.title.borrow_mut() = t;
                }
                // The other engine is about to load it: it has not finished.
                Event::Loading(_) if gone => {}
                Event::Loading(on) => {
                    d.extend(c.on_loading(id, on));
                    drop(c);
                    if !on {
                        self.find_icon(a);
                    }
                }
                Event::History { back, forward } => {
                    let behind = self.v.borrow().behind();
                    d.extend(c.on_history(id, back, forward, behind));
                }
                Event::Redraw => {
                    drop(c);
                    self.sync();
                }
                Event::HandOver { url, why } => {
                    let url = self.with_mark(url);
                    d.extend(c.on_hand_over(id, &url, &why, false));
                }
                Event::Outside(_) => {}
                Event::Failed(why) => {
                    let url = self.v.borrow().url().to_string();
                    d.extend(c.on_hand_over(id, &url, &why, true));
                }
            }
        }
        if !self.v.borrow().busy() {
            press::mem::tidy();
        }
        // Last: it may end this page.
        a.act(d);
    }

    /// Where a redirect led has lost the part of the page that was asked for.
    fn with_mark(&self, url: String) -> String {
        match self.v.borrow().url().split_once('#') {
            Some((_, m)) if !url.contains('#') => format!("{url}#{m}"),
            _ => url,
        }
    }

    fn find_icon(&self, a: &App) {
        let (page, icon) = {
            let v = self.v.borrow();
            let page = v.url().to_string();
            let icon = v.tape().and_then(|t| t.icon.clone()).unwrap_or_else(|| format!("{}/favicon.ico", press::url::origin(&page)));
            (page, icon)
        };
        if *self.icon.borrow() != icon {
            self.icon.borrow_mut().clone_from(&icon);
            a.fetch_icon(&page, &icon);
        }
    }

    // ---- what the user does ----

    pub fn go(&self, a: &App, url: &str) {
        let url = press::url::plain(&strip_tracking(url).unwrap_or_else(|| url.into()));
        if !url.starts_with("http://") && !url.starts_with("https://") {
            let d = a.core.borrow_mut().on_hand_over(self.id, &url, "it is not a web page", false);
            return a.act(d);
        }
        self.v.borrow_mut().go(&url);
        self.state(a);
        self.sync();
    }

    /// Back, forward, reload, stop, zoom and the like.
    pub fn order(&self, a: &App, f: impl FnOnce(&mut View)) {
        f(&mut self.v.borrow_mut());
        self.state(a);
        self.sync();
    }

    /// What does not change where the page is.
    pub fn look(&self, f: impl FnOnce(&mut View)) {
        f(&mut self.v.borrow_mut());
        self.sync();
    }

    fn click(&self, p: NSPoint, new: bool) {
        let Some(a) = app() else { return };
        let (x, y) = self.in_view(p);
        let link = self.v.borrow().link_at(x, y).cloned();
        match link {
            Some(Link::Go(u)) if u.starts_with("http") => {
                let page = |u: &str| u.split('#').next().unwrap_or("").to_string();
                let same = u.contains('#') && page(&u) == page(self.v.borrow().url());
                if new {
                    a.open_beside(self.id, &u, false);
                } else if same {
                    self.order(&a, |v| v.go(&u));
                } else {
                    // The core decides which engine it belongs to.
                    let d = a.core.borrow_mut().on_link(self.id, &u);
                    a.act(d);
                }
            }
            Some(Link::Go(u)) => {
                let here = self.v.borrow().url().to_string();
                a.outside(&here, &u);
            }
            Some(_) => {
                let ev = self.v.borrow_mut().click(x, y);
                if let Some(Event::HandOver { url, why }) = ev {
                    let url = self.with_mark(url);
                    let d = a.core.borrow_mut().on_hand_over(self.id, &url, &why, false);
                    return a.act(d);
                }
                self.sync();
            }
            None => {}
        }
    }

    fn menu(&self, p: NSPoint) -> Option<Retained<NSMenu>> {
        let (x, y) = self.in_view(p);
        let v = self.v.borrow();
        let link = v.link_at(x, y).and_then(|l| if let Link::Go(u) = l { Some(u.clone()) } else { None }).filter(|u| u.starts_with("http"));
        let sel = v.selected().filter(|s| !s.trim().is_empty());
        Some(menus::for_reading(MainThreadMarker::from(&*self.view), self.id, link, sel, v.history(), v.url()))
    }
}

impl App {
    pub fn press(&self, id: TabId) -> Option<Rc<Page>> {
        self.pages.borrow().get(&id).cloned()
    }

    pub fn load_press(&self, id: TabId, url: &str) {
        if self.press(id).is_none() {
            let p = Page::new(self, id);
            self.pages.borrow_mut().insert(id, p);
        }
        if let Some(p) = self.press(id) {
            p.go(self, url);
        }
    }

    pub fn end_press(&self, id: TabId) {
        let p = self.pages.borrow_mut().remove(&id);
        if let Some(p) = p {
            p.v.borrow_mut().stop();
            p.view.removeFromSuperview();
            drop(p);
            press::mem::tidy();
        }
    }

    pub fn tell_shields(&self) {
        let core = self.core.borrow();
        let allow = core.shields.allow.borrow().iter().cloned().collect();
        let _ = self.guard.send(Ask::Set(core.shields.on.get(), allow));
    }

    /// Fetches a site's icon without cookies. `press` takes it apart and puts it together again, so AppKit never
    /// opens a file from the web.
    pub fn fetch_icon(&self, page: &str, icon: &str) {
        let key = crate::shields::site(page).to_string();
        if self.icons.borrow().contains_key(&key) || !icon.starts_with("http") {
            return;
        }
        let (page, icon) = (page.to_string(), icon.to_string());
        net::spawn(false, move || {
            let stop = AtomicBool::new(false);
            let Some(mut b) = net::get(&icon, What::Image, &page, &stop).ok().and_then(|x| press::image::decode(&x.1, 32, 32)) else { return };
            plate(&mut b.px, b.w);
            let png = press::paint::png_of(&b);
            on_main(move |a| {
                let Some(i) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png)) else { return };
                i.setSize(NSSize::new(16.0, 16.0));
                a.icons.borrow_mut().insert(key, i);
                a.changed();
            });
        });
    }
}

/// A dark icon without a ground of its own would vanish in a dark window, so it gets a light one.
fn plate(px: &mut [u32], w: usize) {
    let (mut ink, mut light) = (0u64, 0u64);
    for p in px.iter() {
        ink += u64::from(p >> 24);
        light += u64::from((p >> 16 & 255) * 3 + (p >> 8 & 255) * 6 + (p & 255)) / 10;
    }
    let all = px.len() as u64 * 255;
    if w == 0 || ink == 0 || ink * 10 > all * 9 || light * 100 > ink * 30 {
        return;
    }
    let (w, h) = (w as i64, (px.len() / w) as i64);
    let r = w / 6;
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i as i64 % w, i as i64 / w);
        // How far into the round of a corner.
        let (dx, dy) = ((r - x).max(x - (w - 1 - r)).max(0), (r - y).max(y - (h - 1 - r)).max(0));
        if dx * dx + dy * dy <= r * r {
            // The colours are multiplied by alpha already: what is missing is white.
            let rest = 255 - (*p >> 24);
            *p = 0xff00_0000 | ((*p & 0xff_ffff) + rest * 0x01_0101);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dark_icons_get_a_light_ground() {
        let mut v = vec![0u32; 32 * 32];
        v[16 * 32 + 16] = 0xff10_1010;
        let mut w = v.clone();
        super::plate(&mut w, 32);
        assert_eq!((w[0], w[16 * 32 + 16], w[16 * 32]), (0, 0xff10_1010, 0xffff_ffff));
        // A light one stays as it is.
        v[16 * 32 + 16] = 0xffff_c000;
        let mut w = v.clone();
        super::plate(&mut w, 32);
        assert!(v == w);
    }
}
