//! The browser's frame: tabs, buttons and the address field around the page. One view that draws itself.
//! For VoiceOver each part is an element of its own: see [`Spot`].

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;

use super::draw::{self, has, rect, Palette};
use super::{app, menus, App};
use crate::core::{Kind, TabId};
use crate::keys::Cmd;
use crate::shields::site;

pub const TABS_H: f64 = 43.0;
/// Tab row, hairline, toolbar, hairline.
pub const FRAME_H: f64 = 81.0;
pub const SIDE_W: f64 = 220.0;
const TAB_MAX: f64 = 200.0;
/// Icon, gaps and close button around a tab's title.
const TAB_PAD: f64 = 64.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    TabMenu,
    Tab(usize),
    CloseTab(usize),
    Group(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    Address,
    Engine,
    More,
}

/// One entry of the tab strip, in order.
#[derive(Clone, Copy)]
pub enum Entry {
    /// Tab index, width of its title, whether it is in a group.
    Tab(usize, f64, bool),
    /// Group index, width of its name.
    Group(usize, f64),
}

#[derive(Default)]
pub struct Layout {
    pub items: Vec<(Hit, NSRect)>,
    /// Bottom of the frame above the page.
    pub top: f64,
    /// Width of the vertical tab column; 0 with tabs on top.
    pub side: f64,
}

impl Layout {
    /// `left` is where the window's own buttons end, `right` what is kept free at the other end.
    pub fn new(width: f64, left: f64, right: f64, strip: &[Entry]) -> Self {
        let mut items = Vec::with_capacity(strip.len() * 2 + 10);
        items.push((Hit::TabMenu, rect(left, 7.0, 28.0, 28.0)));
        let start = left + 34.0;
        let room = (width - right - 40.0 - start).max(0.0) - 4.0 * strip.len() as f64;
        let want: Vec<f64> = strip.iter().map(|e| match e {
            Entry::Tab(_, t, _) => (t + TAB_PAD).min(TAB_MAX),
            Entry::Group(_, t) => (t + 20.0).min(140.0),
        }).collect();
        // Too many tabs: long ones give way first, all the way down to an icon.
        let cap = fit(&want, room);
        let mut x = start;
        for (e, w) in strip.iter().zip(&want) {
            let w = w.min(cap);
            match *e {
                Entry::Tab(i, ..) => tab(&mut items, i, rect(x, 7.0, w, 28.0)),
                Entry::Group(i, _) => items.push((Hit::Group(i), rect(x, 10.0, w, 22.0))),
            }
            x += w + 4.0;
        }
        items.push((Hit::NewTab, rect(x, 7.0, 28.0, 28.0)));
        toolbar(&mut items, 9.0, 48.0, width - 9.0);
        Self { items, top: FRAME_H, side: 0.0 }
    }

    /// Tabs down the left. The toolbar moves up beside the window's buttons, so the page gains the height of a row.
    pub fn vertical(width: f64, height: f64, left: f64, right: f64, scroll: f64, strip: &[Entry]) -> Self {
        let mut items = Vec::with_capacity(strip.len() * 2 + 10);
        items.push((Hit::TabMenu, rect(left, 7.0, 28.0, 28.0)));
        toolbar(&mut items, left + 34.0, 7.0, width - right - 9.0);
        items.push((Hit::NewTab, rect(6.0, TABS_H + 7.0, SIDE_W - 12.0, 28.0)));
        let first = TABS_H + 41.0;
        let mut y = first - scroll;
        for e in strip {
            let shown = y >= first - 0.5 && y + 28.0 <= height;
            match *e {
                Entry::Tab(i, _, grouped) if shown => {
                    let inset = if grouped { 12.0 } else { 0.0 };
                    tab(&mut items, i, rect(6.0 + inset, y, SIDE_W - 12.0 - inset, 28.0));
                }
                Entry::Group(i, _) if shown => items.push((Hit::Group(i), rect(6.0, y + 3.0, SIDE_W - 12.0, 22.0))),
                _ => {}
            }
            y += 32.0;
        }
        Self { items, top: TABS_H + 1.0, side: SIDE_W }
    }

    pub fn hit(&self, p: NSPoint) -> Hit {
        self.items.iter().find(|(_, r)| has(*r, p)).map_or(Hit::None, |i| i.0)
    }

    pub fn rect(&self, h: Hit) -> Option<NSRect> {
        self.items.iter().find(|i| i.0 == h).map(|i| i.1)
    }
}

fn toolbar(items: &mut Vec<(Hit, NSRect)>, x: f64, y: f64, right: f64) {
    for (i, h) in [Hit::Back, Hit::Forward, Hit::Reload].into_iter().enumerate() {
        items.push((h, rect(x + 32.0 * i as f64, y, 28.0, 28.0)));
    }
    for (i, h) in [Hit::Engine, Hit::More].into_iter().enumerate() {
        items.push((h, rect(right - 60.0 + 32.0 * i as f64, y, 28.0, 28.0)));
    }
    items.push((Hit::Address, rect(x + 98.0, y, (right - 68.0 - x - 98.0).max(0.0), 28.0)));
}

fn tab(items: &mut Vec<(Hit, NSRect)>, i: usize, r: NSRect) {
    // The close button comes first so it wins over the tab beneath it.
    if r.size.width >= 60.0 {
        items.push((Hit::CloseTab(i), rect(r.origin.x + r.size.width - 26.0, r.origin.y + 4.0, 20.0, 20.0)));
    }
    items.push((Hit::Tab(i), r));
}

/// The largest width that lets every tab fit in `room`.
fn fit(want: &[f64], room: f64) -> f64 {
    let mut sorted = want.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mut left = room.max(0.0);
    for (i, w) in sorted.iter().enumerate() {
        let share = left / (sorted.len() - i) as f64;
        if *w > share {
            return share;
        }
        left -= w;
    }
    f64::MAX
}

/// What an element for VoiceOver stands for.
#[derive(Clone, Copy)]
pub enum Part {
    Frame(Hit),
    /// A line of the tab menu, or the button at its end.
    Line(usize, bool),
}

define_class!(
    /// A part of a view that draws itself, as VoiceOver sees it.
    // SAFETY: the superclass has no rules for subclasses.
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneSpot"]
    #[ivars = Part]
    pub struct Spot;

    // SAFETY: the signature is that of the system.
    impl Spot {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let part = *self.ivars();
            super::later(move |a| match part {
                Part::Frame(h) => a.frame.press(h, false),
                Part::Line(i, extra) => a.menu_press(i, extra),
            });
            true
        }
    }
);

impl Spot {
    /// `r` is a place in the view.
    pub fn new(part: Part, view: &NSView, r: NSRect, role: &NSAccessibilityRole, label: &str) -> Retained<Self> {
        let mtm = MainThreadMarker::from(view);
        let this = Self::alloc(mtm).set_ivars(part);
        // SAFETY: the plain initialiser of the superclass.
        let s: Retained<Self> = unsafe { msg_send![super(this), init] };
        s.setAccessibilityElement(true);
        s.setAccessibilityRole(Some(role));
        s.setAccessibilityLabel(Some(&NSString::from_str(label)));
        if let Some(w) = view.window() {
            s.setAccessibilityFrame(w.convertRectToScreen(view.convertRect_toView(r, None)));
        }
        // SAFETY: a view is an accessibility element.
        unsafe { s.setAccessibilityParent(Some(view)) };
        s
    }
}

#[derive(Default)]
pub struct Vars {
    pub layout: RefCell<Layout>,
    hover: Cell<Option<Hit>>,
    down: Cell<Option<Hit>>,
    drag: Cell<Option<TabId>>,
    pub scroll: Cell<f64>,
    /// Turn of the circles that show loading.
    turn: Cell<f64>,
    spots: RefCell<Vec<(Hit, Retained<Spot>)>>,
}

define_class!(
    // SAFETY: NSView has no rules for subclasses that are broken here.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneFrame"]
    #[ivars = Vars]
    pub struct Frame;

    // SAFETY: nothing to keep.
    unsafe impl NSObjectProtocol for Frame {}

    // SAFETY: the signatures are those of NSView.
    impl Frame {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_window(&self) -> bool {
            false
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        /// AppKit puts the window's buttons back when it lays out the title bar, which is done by now.
        #[unsafe(method(viewWillDraw))]
        fn will_draw(&self) {
            // SAFETY: the same method of the superclass.
            let _: () = unsafe { msg_send![super(self), viewWillDraw] };
            if let Some(a) = app() {
                self.lights(&a);
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            if let Some(a) = app() {
                self.paint(&a, dirty);
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn tracking(&self) {
            for t in &self.trackingAreas() {
                self.removeTrackingArea(&t);
            }
            let o = NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveInActiveApp | NSTrackingAreaOptions::InVisibleRect;
            // SAFETY: the view is the owner, and the area goes with it.
            let t = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, o, Some(self), None) };
            self.addTrackingArea(&t);
            // SAFETY: as the documentation asks.
            unsafe { msg_send![super(self), updateTrackingAreas] }
        }

        #[unsafe(method(mouseMoved:))]
        fn moved(&self, e: &NSEvent) {
            self.over(self.at(e));
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _: &NSEvent) {
            self.over(Hit::None);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let h = self.at(e);
            let Some(a) = app() else { return };
            match h {
                Hit::None if self.convertPoint_fromView(e.locationInWindow(), None).y < TABS_H => {
                    if e.clickCount() == 2 {
                        a.title_double_click();
                    } else {
                        a.window.performWindowDragWithEvent(e);
                    }
                }
                // As in all browsers: a tab answers when the button goes down.
                Hit::Tab(i) => {
                    let id = a.core.borrow().tabs.get(i).map(|t| t.id);
                    self.ivars().drag.set(id);
                    self.press(h, false);
                }
                Hit::TabMenu | Hit::More => self.press(h, true),
                _ => self.ivars().down.set(Some(h)),
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn dragged(&self, e: &NSEvent) {
            let (Some(id), Some(a)) = (self.ivars().drag.get(), app()) else { return };
            if let Hit::Tab(to) | Hit::CloseTab(to) = self.at(e) {
                a.move_tab(id, to);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.ivars().drag.set(None);
            let h = self.at(e);
            if self.ivars().down.take() == Some(h) {
                self.press(h, false);
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn middle_up(&self, e: &NSEvent) {
            let (Some(a), true) = (app(), e.buttonNumber() == 2) else { return };
            if let Hit::Tab(i) | Hit::CloseTab(i) = self.at(e) {
                a.close_at(i);
            }
        }

        #[unsafe(method_id(menuForEvent:))]
        fn menu_for(&self, e: &NSEvent) -> Option<Retained<NSMenu>> {
            (|| {
                let a = app()?;
                match self.at(e) {
                    Hit::Tab(i) | Hit::CloseTab(i) => menus::for_tab(&a, i),
                    Hit::Group(i) => menus::for_group(&a, i),
                    _ => None,
                }
            })()
        }

        #[unsafe(method(scrollWheel:))]
        fn wheel(&self, e: &NSEvent) {
            let side = self.ivars().layout.borrow().side;
            if side > 0.0 && self.convertPoint_fromView(e.locationInWindow(), None).x < side {
                let by = e.scrollingDeltaY() * if e.hasPreciseScrollingDeltas() { 1.0 } else { 16.0 };
                self.ivars().scroll.set(self.ivars().scroll.get() - by);
                self.arrange();
            }
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn new_look(&self) {
            super::later(|a| a.new_look());
        }

        #[unsafe(method_id(view:stringForToolTip:point:userData:))]
        fn tip(&self, _: &NSView, _: NSToolTipTag, p: NSPoint, _: *mut std::ffi::c_void) -> Retained<NSString> {
            let h = self.ivars().layout.borrow().hit(p);
            NSString::from_str(&app().map(|a| self.words(&a, h, true)).unwrap_or_default())
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn role(&self) -> Option<Retained<NSString>> {
            // SAFETY: a constant of AppKit.
            Some(unsafe { NSAccessibilityGroupRole }.retain())
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn label(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("Tabs and tools"))
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn children(&self) -> Option<Retained<NSArray>> {
            (|| {
                let a = app()?;
                let mut v: Vec<Retained<AnyObject>> = self.spots(&a).into_iter().map(|s| super::any(s.1)).collect();
                v.extend(self.subviews().iter().map(|s| super::any(s)));
                Some(NSArray::from_retained_slice(&v))
            })()
        }

        #[unsafe(method_id(accessibilityHitTest:))]
        fn hit_test(&self, p: NSPoint) -> Option<Retained<AnyObject>> {
            (|| {
                let (a, w) = (app()?, self.window()?);
                let here = self.convertPoint_fromView(w.convertPointFromScreen(p), None);
                let h = self.ivars().layout.borrow().hit(here);
                match self.spots(&a).into_iter().find(|s| s.0 == h) {
                    Some(s) if h != Hit::Address => Some(super::any(s.1)),
                    // SAFETY: the same method of the superclass finds the page and the field.
                    _ => unsafe { msg_send![super(self), accessibilityHitTest: p] },
                }
            })()
        }
    }
);

impl Frame {
    pub fn new(mtm: MainThreadMarker, r: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Vars::default());
        // SAFETY: the plain initialiser of a view.
        unsafe { msg_send![super(this), initWithFrame: r] }
    }

    fn at(&self, e: &NSEvent) -> Hit {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        self.ivars().layout.borrow().hit(p)
    }

    fn over(&self, h: Hit) {
        if self.ivars().hover.replace(Some(h)) != Some(h) {
            self.setNeedsDisplay(true);
            // The system would take a press on a tab in the title bar for the start of a move.
            if let Some(w) = self.window() {
                w.setMovable(h == Hit::None);
            }
        }
    }

    /// Tabs in the order they are drawn, with the names of their groups.
    fn strip(&self, a: &App) -> Vec<Entry> {
        let core = a.core.borrow();
        let f = draw::font(13.0, false);
        let mut v = Vec::with_capacity(core.tabs.len());
        let mut last = None;
        for (i, t) in core.tabs.iter().enumerate() {
            let group = t.group.and_then(|g| core.groups.iter().position(|x| x.id == g));
            if let Some(g) = group.filter(|_| group != last) {
                v.push(Entry::Group(g, draw::width(&core.groups[g].name, &f)));
            }
            last = group;
            // The open tab shows even when its group is folded.
            if group.is_none_or(|g| !core.groups[g].collapsed) || i == core.active {
                let title: String = t.title.chars().take(60).collect();
                v.push(Entry::Tab(i, draw::width(&title, &f), group.is_some()));
            }
        }
        v
    }

    /// Works out where everything goes, and puts the field and the page there.
    pub fn arrange(&self) {
        let Some(a) = app() else { return };
        let strip = self.strip(&a);
        let (w, h) = (self.bounds().size.width, self.bounds().size.height);
        let left = self.lights(&a);
        let right = if a.private { 74.0 } else { 0.0 };
        let vertical = a.core.borrow().vertical;
        let l = if vertical {
            let most = (32.0 * strip.len() as f64 - (h - TABS_H - 41.0)).max(0.0);
            self.ivars().scroll.set(self.ivars().scroll.get().clamp(0.0, most));
            Layout::vertical(w, h, left, right, self.ivars().scroll.get(), &strip)
        } else {
            Layout::new(w, left, right, &strip)
        };
        self.removeAllToolTips();
        for (_, r) in l.items.iter().filter(|i| i.0 != Hit::Address) {
            // SAFETY: this view answers `view:stringForToolTip:point:userData:`.
            unsafe { self.addToolTipRect_owner_userData(*r, self, std::ptr::null_mut()) };
        }
        if let Some(r) = l.rect(Hit::Address) {
            a.field.setFrame(rect(r.origin.x + 9.0, r.origin.y + 5.0, (r.size.width - 18.0).max(10.0), 18.0));
        }
        a.stage.setFrame(rect(l.side, l.top, (w - l.side).max(1.0), (h - l.top).max(1.0)));
        *self.ivars().layout.borrow_mut() = l;
        self.ivars().spots.borrow_mut().clear();
        self.setNeedsDisplay(true);
    }

    /// Puts the window's own buttons in the middle of the tab row, where AppKit does not leave them. Gives where they end.
    pub fn lights(&self, a: &App) -> f64 {
        let w = &a.window;
        if w.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return 8.0;
        }
        let buttons: Vec<_> = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton].into_iter().filter_map(|b| w.standardWindowButton(b)).collect();
        // SAFETY: views are only looked at.
        let bar = buttons.first().and_then(|b| unsafe { b.superview() }).and_then(|v| unsafe { v.superview() });
        let Some(bar) = bar else { return 78.0 };
        let mut r = bar.frame();
        r.size.height = TABS_H;
        r.origin.y = w.frame().size.height - TABS_H;
        if bar.frame() != r {
            bar.setFrame(r);
        }
        let mut end = 78.0;
        let step = if buttons.len() > 1 { buttons[1].frame().origin.x - buttons[0].frame().origin.x } else { 20.0 };
        for (i, b) in buttons.iter().enumerate() {
            let f = b.frame();
            let x = 13.0 + step * i as f64;
            let to = NSPoint::new(x, ((TABS_H - f.size.height) / 2.0).round());
            if f.origin != to {
                b.setFrameOrigin(to);
            }
            end = x + f.size.width + 12.0;
        }
        end
    }

    /// Turns the circles that show loading. False when nothing loads.
    pub fn spin(&self, a: &App) -> bool {
        let core = a.core.borrow();
        let mut any = false;
        for (h, r) in &self.ivars().layout.borrow().items {
            if matches!(h, Hit::Tab(i) if core.tabs.get(*i).is_some_and(|t| t.loading)) {
                any = true;
                self.setNeedsDisplayInRect(rect(r.origin.x, r.origin.y, 40.0, r.size.height));
            }
        }
        self.ivars().turn.set((self.ivars().turn.get() + 12.0) % 360.0);
        any
    }

    pub fn press(&self, h: Hit, mouse: bool) {
        let Some(a) = app() else { return };
        match h {
            Hit::TabMenu => a.toggle_menu(mouse),
            Hit::Tab(i) => {
                let v = a.core.borrow_mut().select(i);
                a.act(v);
                a.focus_page();
            }
            Hit::CloseTab(i) => a.close_at(i),
            Hit::Group(i) => a.fold(i),
            Hit::NewTab => a.run(Cmd::NewTab),
            Hit::Back => a.run(Cmd::Back),
            Hit::Forward => a.run(Cmd::Forward),
            Hit::Reload => a.run(Cmd::Reload),
            Hit::Address => a.edit_address(),
            Hit::Engine => a.run(Cmd::Full),
            Hit::More => {
                let r = self.ivars().layout.borrow().rect(h).unwrap_or(NSRect::ZERO);
                let m = menus::more(&a);
                let at = NSPoint::new(r.origin.x + r.size.width - m.size().width, r.origin.y + r.size.height + 6.0);
                m.popUpMenuPositioningItem_atLocation_inView(None, at, Some(self));
            }
            Hit::None => {}
        }
    }

    /// What a part is called: for its tip, or to be read out.
    pub fn words(&self, a: &App, h: Hit, tip: bool) -> String {
        let core = a.core.borrow();
        let t = core.tab();
        let name = |s: &str, k: &str| if tip { format!("{s} ({k})") } else { s.to_string() };
        match h {
            Hit::TabMenu => name("Tab menu", "\u{21e7}\u{2318}A"),
            Hit::Tab(i) => core.tabs.get(i).map(|t| if tip && !t.url.is_empty() { format!("{}\n{}", t.title, t.url.chars().take(200).collect::<String>()) } else { t.title.clone() }).unwrap_or_default(),
            Hit::CloseTab(i) if tip => if i == core.active { "Close tab (\u{2318}W)".into() } else { "Close tab".into() },
            Hit::CloseTab(i) => format!("Close {}", core.tabs.get(i).map_or("", |t| &t.title)),
            Hit::Group(i) => core.groups.get(i).map(|g| format!("{}, {}", g.name, if g.collapsed { "folded" } else { "open" })).unwrap_or_default(),
            Hit::NewTab => name("New tab", "\u{2318}T"),
            Hit::Back => name("Back", "\u{2318}["),
            Hit::Forward => name("Forward", "\u{2318}]"),
            Hit::Reload if t.loading => "Stop".into(),
            Hit::Reload => name("Reload", "\u{2318}R"),
            Hit::Engine if t.url.is_empty() => "Low-memory engine for pages to read".into(),
            Hit::Engine if t.kind == Kind::Press => name("This page is in the reading engine, which needs little memory. Press to open this site with WebKit", "F8"),
            Hit::Engine => {
                let why = if t.why.is_empty() { String::new() } else { format!(": {}", t.why) };
                name(&format!("This page is in WebKit{why}. Press to open this site with the reading engine"), "F8")
            }
            Hit::More => "Menu".into(),
            Hit::Address => "Address".into(),
            Hit::None => String::new(),
        }
    }

    /// What is where, for tests: as it is read out, with its place in the window.
    #[cfg(debug_assertions)]
    pub fn map(&self, a: &App) -> Vec<(String, [f64; 4])> {
        let l = self.ivars().layout.borrow();
        l.items.iter().map(|(h, r)| (self.words(a, *h, false), [r.origin.x, r.origin.y, r.size.width, r.size.height])).collect()
    }

    fn spots(&self, a: &App) -> Vec<(Hit, Retained<Spot>)> {
        if self.ivars().spots.borrow().is_empty() {
            let v: Vec<_> = self.ivars().layout.borrow().items.iter().filter(|i| i.0 != Hit::Address).map(|(h, r)| {
                // SAFETY: constants of AppKit.
                let role = unsafe { if matches!(h, Hit::Tab(_)) { NSAccessibilityRadioButtonRole } else { NSAccessibilityButtonRole } };
                let s = Spot::new(Part::Frame(*h), self, *r, role, &self.words(a, *h, false));
                if let Hit::Tab(i) = h {
                    // SAFETY: constants of AppKit; a number is the right value for this role.
                    unsafe {
                        s.setAccessibilitySubrole(Some(NSAccessibilityTabButtonSubrole));
                        s.setAccessibilityValue(Some(&NSNumber::new_bool(*i == a.core.borrow().active)));
                    }
                }
                (*h, s)
            }).collect();
            *self.ivars().spots.borrow_mut() = v;
        }
        self.ivars().spots.borrow().clone()
    }

    fn paint(&self, a: &App, dirty: NSRect) {
        let p = a.palette();
        let l = self.ivars().layout.borrow();
        let (w, h) = (self.bounds().size.width, self.bounds().size.height);
        draw::color(p.bg).setFill();
        NSBezierPath::fillRect(dirty);
        if l.side == 0.0 {
            draw::fill(rect(0.0, TABS_H, w, 1.0), 0.0, p.line);
        } else {
            draw::fill(rect(l.side - 1.0, l.top, 1.0, h), 0.0, p.line);
        }
        draw::fill(rect(0.0, l.top - 1.0, w, 1.0), 0.0, p.line);
        if a.private {
            let f = draw::font(11.0, true);
            let r = rect(w - 70.0, 11.0, 60.0, 20.0);
            draw::fill(r, 10.0, p.text);
            draw::text("Private", &f, rect(r.origin.x + (60.0 - draw::width("Private", &f)) / 2.0, r.origin.y, 60.0, 20.0), p.bg);
        }
        for (h, r) in l.items.iter().rev() {
            self.item(a, *h, *r, p);
        }
    }

    fn item(&self, a: &App, h: Hit, r: NSRect, p: &Palette) {
        let core = a.core.borrow();
        let hot = self.ivars().hover.get() == Some(h);
        let t = core.tab();
        match h {
            Hit::Tab(i) => return self.tab(a, i, r, p),
            Hit::Group(i) => {
                let Some(g) = core.groups.get(i) else { return };
                draw::fill(r, 6.0, draw::GROUPS[usize::from(g.color) % 8]);
                return draw::text(&g.name, &draw::font(13.0, false), rect(r.origin.x + 10.0, r.origin.y, r.size.width - 18.0, r.size.height), 0x191919);
            }
            Hit::Address => {
                draw::fill(r, 7.0, p.field);
                if a.editing() {
                    draw::outline(r, 7.0, p.tab_line);
                }
                return;
            }
            _ => {}
        }
        let page = !t.url.is_empty();
        let (on, lit) = match h {
            Hit::Back => (core.can_go_back(), false),
            Hit::Forward => (t.forward, false),
            Hit::Reload => (page, false),
            Hit::Engine => (page, page && t.kind == Kind::Press),
            Hit::TabMenu => (true, a.menu_open()),
            _ => (true, false),
        };
        if (hot && on) || (lit && h == Hit::TabMenu) {
            draw::fill(r, 6.0, p.hover);
        }
        let ink = if lit && h == Hit::Engine { p.accent } else if on { p.text } else { p.dim };
        let (path, size) = match h {
            Hit::TabMenu => (draw::DOWN, 16.0),
            Hit::CloseTab(_) => (draw::CROSS, 14.0),
            Hit::NewTab => (draw::PLUS, 18.0),
            Hit::Back => (draw::BACK, 19.0),
            Hit::Forward => (draw::FORWARD, 19.0),
            Hit::Reload if t.loading => (draw::CROSS, 19.0),
            Hit::Reload => (draw::RELOAD, 18.0),
            Hit::Engine => (draw::ENGINE, 19.0),
            _ => {
                for dx in [-5.0, 0.0, 5.0] {
                    draw::fill(rect(r.origin.x + 12.5 + dx, r.origin.y + 12.5, 3.0, 3.0), 1.5, ink);
                }
                return;
            }
        };
        if h == Hit::NewTab && r.size.width > 60.0 {
            draw::icon(path, r.origin.x + 10.0, r.origin.y + 5.0, 18.0, p.muted);
            return draw::text("New tab", &draw::font(13.0, false), rect(r.origin.x + 35.0, r.origin.y, 120.0, r.size.height), p.muted);
        }
        draw::middle(path, r, size, ink);
    }

    fn tab(&self, a: &App, i: usize, r: NSRect, p: &Palette) {
        let core = a.core.borrow();
        let Some(t) = core.tabs.get(i) else { return };
        let (x, y, w, h) = (r.origin.x, r.origin.y, r.size.width, r.size.height);
        let active = i == core.active;
        let asleep = !t.live && !t.url.is_empty();
        if let Some(g) = t.group.and_then(|g| core.groups.iter().find(|x| x.id == g)) {
            draw::fill(rect(x + 8.0, y + h + 1.0, (w - 16.0).max(4.0), 2.0), 1.0, draw::GROUPS[usize::from(g.color) % 8]);
        }
        if active {
            draw::fill(r, 8.0, p.tab);
            draw::outline(r, 8.0, p.tab_line);
        } else if matches!(self.ivars().hover.get(), Some(Hit::Tab(h) | Hit::CloseTab(h)) if h == i) {
            draw::fill(r, 8.0, p.hover);
        }
        let ink = if active { p.text } else if asleep { p.dim } else { p.muted };
        let ix = if w < 40.0 { x + (w - 18.0) / 2.0 } else { x + 10.0 };
        if t.loading {
            draw::spinner(ix + 9.0, y + 14.0, self.ivars().turn.get(), p.accent);
        } else if let Some(b) = a.icons.borrow().get(site(&t.url)) {
            draw::picture(b, rect(ix + 1.0, y + 6.0, 16.0, 16.0), if asleep { 0.5 } else { 1.0 });
        } else {
            draw::icon(draw::GLOBE, ix + 1.0, y + 6.0, 16.0, ink);
        }
        if w >= 60.0 {
            draw::text(&t.title, &draw::font(13.0, false), rect(x + 35.0, y, w - TAB_PAD + 3.0, h), ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_tabs_never_reach_the_end() {
        for n in [1, 5, 20, 60] {
            let l = Layout::new(930.0, 78.0, 74.0, &(0..n).map(|i| Entry::Tab(i, 150.0, false)).collect::<Vec<_>>());
            let plus = l.rect(Hit::NewTab).unwrap();
            assert!(plus.origin.x + plus.size.width <= 930.0 - 74.0, "{n} tabs");
        }
    }

    #[test]
    fn vertical_tabs_scroll_under_the_new_tab_button() {
        let strip: Vec<_> = std::iter::once(Entry::Group(0, 30.0)).chain((0..40).map(|i| Entry::Tab(i, 90.0, i < 3))).collect();
        let l = Layout::vertical(1000.0, 600.0, 78.0, 0.0, 0.0, &strip);
        assert_eq!(l.rect(Hit::Tab(0)).unwrap().origin.x, 18.0);
        assert_eq!(l.rect(Hit::Tab(3)).unwrap().origin.x, 6.0);
        assert!(l.rect(Hit::Tab(39)).is_none());
        let l = Layout::vertical(1000.0, 600.0, 78.0, 0.0, 32.0 * 41.0 - 516.0, &strip);
        assert!(l.rect(Hit::Tab(39)).is_some() && l.rect(Hit::Group(0)).is_none());
        let (more, address) = (l.rect(Hit::More).unwrap(), l.rect(Hit::Address).unwrap());
        assert!(more.origin.x + more.size.width <= 1000.0 && address.size.width > 400.0);
    }
}
