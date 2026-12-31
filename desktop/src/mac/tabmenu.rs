//! The tab menu, drawn as `Core::menu` says: commands and the search field stand still, pages scroll below.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;

use super::draw::{self, has, rect};
use super::frame::{Part, Spot};
use super::{app, App};
use crate::core::Core;
use crate::tabs::{Icon, Line, Pick};

const W: f64 = 330.0;
const PAD: f64 = 6.0;

define_class!(
    /// A window without a frame that can still be typed in.
    // SAFETY: NSPanel has no rules for subclasses that are broken here.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneDrop"]
    pub struct Drop;

    // SAFETY: the signatures are those of NSWindow.
    impl Drop {
        #[unsafe(method(canBecomeKeyWindow))]
        fn key(&self) -> bool {
            true
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel(&self, _: Option<&AnyObject>) {
            super::later(|a| a.close_menu());
        }
    }
);

#[derive(Default)]
pub struct LinesVars {
    /// The lines from here on, up to the next part.
    from: Cell<usize>,
    to: Cell<usize>,
    /// The line under the pointer, and whether the pointer is on the button at its end.
    hover: Cell<Option<(usize, bool)>>,
    spots: RefCell<Vec<Retained<Spot>>>,
}

define_class!(
    /// Some lines of the menu, one below the other.
    // SAFETY: NSView has no rules for subclasses that are broken here.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneLines"]
    #[ivars = LinesVars]
    pub struct Lines;

    // SAFETY: nothing to keep.
    unsafe impl NSObjectProtocol for Lines {}

    // SAFETY: the signatures are those of NSView.
    impl Lines {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn first(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let Some(a) = app() else { return };
            match e.keyCode() {
                125 => a.menu_step(1),
                126 => a.menu_step(-1),
                36 | 76 => a.menu_enter(),
                53 => a.close_menu(),
                _ => {}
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
            let o = NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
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
            self.over(None);
        }

        #[unsafe(method(mouseUp:))]
        fn up(&self, e: &NSEvent) {
            if let (Some((i, extra)), Some(a)) = (self.at(e), app()) {
                a.menu_press(i, extra);
            }
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn role(&self) -> Option<Retained<NSString>> {
            // SAFETY: a constant of AppKit.
            Some(unsafe { NSAccessibilityListRole }.retain())
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn label(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("Tab menu"))
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn children(&self) -> Option<Retained<NSArray>> {
            (|| {
                let a = app()?;
                let menu = a.menu.borrow();
                let m = menu.as_ref()?;
                let mut spots = Vec::new();
                for (i, r) in self.places(&m.lines) {
                    let line = &m.lines[i];
                    if matches!(line, Line::Rule | Line::Search) {
                        continue;
                    }
                    // SAFETY: constants of AppKit.
                    let role = unsafe { if line.pick().is_some() { NSAccessibilityButtonRole } else { NSAccessibilityStaticTextRole } };
                    spots.push(Spot::new(Part::Line(i, false), self, r, role, &line.words()));
                    if let Line::Page { title, extra: Some(_), .. } = line {
                        // SAFETY: a constant of AppKit.
                        spots.push(Spot::new(Part::Line(i, true), self, end(r), unsafe { NSAccessibilityButtonRole }, &format!("Close {title}")));
                    }
                }
                let mut v: Vec<Retained<AnyObject>> = spots.iter().cloned().map(super::any).collect();
                v.extend(self.subviews().iter().map(super::any));
                *self.ivars().spots.borrow_mut() = spots;
                Some(NSArray::from_retained_slice(&v))
            })()
        }
    }
);

/// Where the button at the end of a page's line is.
fn end(r: NSRect) -> NSRect {
    rect(r.origin.x + r.size.width - 34.0, r.origin.y + (r.size.height - 24.0) / 2.0, 24.0, 24.0)
}

fn height(l: &Line) -> f64 {
    f64::from(l.height())
}

impl Lines {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(LinesVars::default());
        // SAFETY: the plain initialiser of a view.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, W, 100.0)] }
    }

    fn places(&self, lines: &[Line]) -> Vec<(usize, NSRect)> {
        let (from, to) = (self.ivars().from.get(), self.ivars().to.get().min(lines.len()));
        let mut y = 0.0;
        (from..to).map(|i| {
            let h = height(&lines[i]);
            y += h;
            (i, rect(0.0, y - h, W, h))
        }).collect()
    }

    fn at(&self, e: &NSEvent) -> Option<(usize, bool)> {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        let a = app()?;
        let menu = a.menu.borrow();
        let lines = &menu.as_ref()?.lines;
        let (i, r) = self.places(lines).into_iter().find(|x| has(x.1, p))?;
        lines[i].pick()?;
        Some((i, matches!(&lines[i], Line::Page { extra: Some(_), .. }) && has(end(r), p)))
    }

    fn over(&self, h: Option<(usize, bool)>) {
        if self.ivars().hover.replace(h) != h {
            self.setNeedsDisplay(true);
        }
    }

    fn paint(&self, a: &App, dirty: NSRect) {
        let menu = a.menu.borrow();
        let Some(m) = menu.as_ref() else { return };
        let p = a.palette();
        let (plain, small, bold) = (draw::font(13.0, false), draw::font(11.0, false), draw::font(12.0, true));
        let end_of = dirty.origin.y + dirty.size.height;
        for (i, r) in self.places(&m.lines) {
            let (y, h) = (r.origin.y, r.size.height);
            if y + h < dirty.origin.y || y > end_of {
                continue;
            }
            let line = &m.lines[i];
            let hover = self.ivars().hover.get().filter(|x| x.0 == i);
            let lit = line.pick().is_some() && (hover.is_some() || m.chosen.get() == Some(i));
            if lit {
                draw::fill(rect(PAD, y + 1.0, W - 2.0 * PAD, h - 2.0), 6.0, p.hover);
            }
            match line {
                Line::Do { icon, text, on, .. } => {
                    let ink = if *on { p.text } else { p.dim };
                    draw::icon(path(*icon), 18.0, y + (h - 17.0) / 2.0, 17.0, ink);
                    draw::text(text, &plain, rect(48.0, y, W - 66.0, h), ink);
                }
                Line::Rule => draw::fill(rect(0.0, y + 8.0, W, 1.0), 0.0, p.line),
                Line::Search => {
                    let b = rect(12.0, y + 3.0, W - 24.0, h - 8.0);
                    draw::fill(b, 7.0, p.field);
                    draw::outline(b, 7.0, p.tab_line);
                    draw::icon(draw::FIND, 21.0, b.origin.y + (b.size.height - 15.0) / 2.0, 15.0, p.muted);
                    let keys = "\u{21e7}\u{2318}A";
                    draw::text(keys, &small, rect(W - 22.0 - draw::width(keys, &small), b.origin.y, 40.0, b.size.height), p.muted);
                }
                Line::Head { text, open, .. } => {
                    draw::text(text, &bold, rect(18.0, y, W - 70.0, h), p.text);
                    draw::icon(if *open { draw::UP } else { draw::DOWN }, W - 33.0, y + (h - 14.0) / 2.0, 14.0, p.muted);
                }
                Line::Page { title, site, below, extra, chosen, .. } => {
                    if *chosen && !lit {
                        draw::fill(rect(PAD, y + 1.0, W - 2.0 * PAD, h - 2.0), 6.0, p.field);
                    }
                    draw::tile(site, a.icons.borrow().get(site).map(|i| &**i), rect(17.0, y + (h - 22.0) / 2.0, 22.0, 22.0), p);
                    let button = extra.is_some() && (lit || *chosen);
                    let w = W - 48.0 - if button { 40.0 } else { 18.0 };
                    draw::text(title, &plain, rect(48.0, y + 4.0, w, 17.0), p.text);
                    draw::text(below, &small, rect(48.0, y + 21.0, w, 14.0), p.muted);
                    if button {
                        if hover == Some((i, true)) {
                            draw::fill(end(r), 5.0, p.tab_line);
                        }
                        draw::middle(draw::CROSS, end(r), 13.0, p.muted);
                    }
                }
                Line::Note(t) => draw::text(t, &plain, rect(18.0, y, W - 36.0, h), p.muted),
            }
        }
    }
}

fn path(i: Icon) -> &'static str {
    match i {
        Icon::Vertical => draw::VERTICAL,
        Icon::Organize => draw::ORGANIZE,
        Icon::Spaces => draw::SPACES,
        Icon::Back => draw::BACK,
        Icon::Plus => draw::PLUS,
        Icon::Pen => draw::PEN,
        Icon::Bin => draw::BIN,
        Icon::None => "",
    }
}

/// The open menu.
pub struct Menu {
    pub panel: Retained<Drop>,
    pub search: Retained<NSTextField>,
    pub lines: Vec<Line>,
    head: Retained<Lines>,
    body: Retained<Lines>,
    scroll: Retained<NSScrollView>,
    back: Retained<NSBox>,
    /// The line the arrow keys are on.
    chosen: Cell<Option<usize>>,
}

impl Menu {
    fn new(a: &App) -> Self {
        let mtm = a.mtm;
        let r = rect(0.0, 0.0, W, 300.0);
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        // SAFETY: the plain initialiser of a window, which is kept by this struct.
        let panel: Retained<Drop> = unsafe { msg_send![Drop::alloc(mtm), initWithContentRect: r, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false] };
        // SAFETY: it is released once, by `Retained`.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::UtilityWindow);
        panel.setTitle(&NSString::from_str("Tab menu"));
        panel.setRestorable(false);

        let back = NSBox::initWithFrame(NSBox::alloc(mtm), r);
        back.setBoxType(NSBoxType::Custom);
        back.setTitlePosition(NSTitlePosition::NoTitle);
        back.setCornerRadius(10.0);
        back.setBorderWidth(1.0);
        back.setContentViewMargins(NSSize::ZERO);
        panel.setContentView(Some(&back));

        let (head, body) = (Lines::new(mtm), Lines::new(mtm));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), r);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&body));
        back.addSubview(&head);
        back.addSubview(&scroll);

        let search = super::plain_field(mtm, "Search tabs");
        // SAFETY: the delegate lives as long as the program.
        unsafe { search.setDelegate(Some(a.boss.as_delegate())) };
        head.addSubview(&search);
        Menu { panel, search, lines: Vec::new(), head, body, scroll, back, chosen: Cell::new(None) }
    }

    /// Puts the lines where they belong, below the button of the tab menu.
    fn arrange(&mut self, a: &App, lines: Vec<Line>) {
        let split = lines.iter().position(|l| *l == Line::Search).map_or(0, |i| i + 1);
        self.lines = lines;
        let sum = |l: &[Line]| l.iter().map(height).sum::<f64>();
        let (top, rest) = (sum(&self.lines[..split]), sum(&self.lines[split..]));
        self.head.ivars().from.set(0);
        self.head.ivars().to.set(split);
        self.body.ivars().from.set(split);
        self.body.ivars().to.set(self.lines.len());

        let p = a.palette();
        self.back.setFillColor(&draw::color(p.tab));
        self.back.setBorderColor(&draw::color(p.tab_line));
        super::field_look(&self.search, p);

        let button = a.frame.convertRect_toView(a.frame.ivars().layout.borrow().rect(super::frame::Hit::TabMenu).unwrap_or(NSRect::ZERO), None);
        let button = a.window.convertRectToScreen(button);
        let screen = a.window.screen().or_else(|| NSScreen::mainScreen(a.mtm)).map_or(rect(0.0, 0.0, 1440.0, 900.0), |s| s.visibleFrame());
        let edge = button.origin.y - 5.0;
        let most = (edge - screen.origin.y - 12.0).clamp(top + 120.0, 640.0f64.max(top + 120.0));
        let h = (top + rest + 2.0 * PAD).min(most);
        let x = button.origin.x.min(screen.origin.x + screen.size.width - W - 8.0).max(screen.origin.x + 8.0);
        self.panel.setFrame_display(rect(x, edge - h, W, h), true);
        // A box counts from its lower end.
        let inner = h - 2.0 * PAD;
        self.head.setFrame(rect(0.0, h - PAD - top, W, top));
        self.scroll.setFrame(rect(0.0, PAD, W, inner - top));
        self.body.setFrame(rect(0.0, 0.0, W, rest));
        self.search.setHidden(split == 0);
        self.head.setHidden(split == 0);
        if split > 0 {
            self.search.setFrame(rect(43.0, top - height(&Line::Search) + 10.0, W - 105.0, 18.0));
        }
        self.head.setNeedsDisplay(true);
        self.body.setNeedsDisplay(true);
        self.panel.invalidateShadow();
    }

    fn show_chosen(&self) {
        let Some(i) = self.chosen.get() else { return };
        if let Some((_, r)) = self.body.places(&self.lines).into_iter().find(|x| x.0 == i) {
            self.body.scrollRectToVisible(r);
        }
        self.head.setNeedsDisplay(true);
        self.body.setNeedsDisplay(true);
    }
}

impl App {
    pub fn menu_open(&self) -> bool {
        self.menu.try_borrow().is_ok_and(|m| m.is_some())
    }

    /// `mouse`: the button was pressed. Pressing it takes the keys away from an open menu, which closes it, so a
    /// press right after that means "close".
    pub fn toggle_menu(&self, mouse: bool) {
        if self.menu_open() {
            return self.close_menu();
        }
        if mouse && self.menu_closed.get().is_some_and(|t: Instant| t.elapsed().as_millis() < 250) {
            return;
        }
        {
            let look = &mut self.core.borrow_mut().look;
            look.query.clear();
            look.spaces = false;
            look.armed = None;
        }
        let mut m = Menu::new(self);
        let lines = self.core.borrow().menu();
        *self.menu.borrow_mut() = None;
        m.arrange(self, lines);
        let (panel, search) = (m.panel.clone(), m.search.clone());
        *self.menu.borrow_mut() = Some(m);
        // SAFETY: the panel is taken off again in `close_menu`, before it goes.
        unsafe { self.window.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above) };
        // SAFETY: the delegate lives as long as the program.
        panel.setDelegate(Some(self.boss.as_window_delegate()));
        panel.makeKeyAndOrderFront(None);
        panel.makeFirstResponder(Some(&search));
        self.frame.setNeedsDisplay(true);
    }

    pub fn close_menu(&self) {
        let Some(m) = self.menu.borrow_mut().take() else { return };
        self.menu_closed.set(Some(Instant::now()));
        m.panel.setDelegate(None);
        self.window.removeChildWindow(&m.panel);
        m.panel.orderOut(None);
        if m.panel.isKeyWindow() || NSApplication::sharedApplication(self.mtm).keyWindow().is_none() {
            self.window.makeKeyWindow();
        }
        self.frame.setNeedsDisplay(true);
    }

    /// The tabs changed while the menu is open.
    pub fn renew_menu(&self) {
        if !self.menu_open() {
            return;
        }
        let lines = self.core.borrow().menu();
        let mut menu = self.menu.borrow_mut();
        let Some(m) = menu.as_mut() else { return };
        if m.lines == lines {
            m.body.setNeedsDisplay(true);
            return;
        }
        let had_field = !m.search.isHidden();
        m.arrange(self, lines);
        if m.chosen.get().is_some_and(|i| m.lines.get(i).and_then(Line::pick).is_none()) {
            m.chosen.set(None);
        }
        let (panel, search, body, has_field) = (m.panel.clone(), m.search.clone(), m.body.clone(), !m.search.isHidden());
        drop(menu);
        if has_field != had_field {
            if has_field {
                panel.makeFirstResponder(Some(&search));
            } else {
                panel.makeFirstResponder(Some(&body));
            }
        }
    }

    /// Light or dark has changed while the menu is open.
    pub fn recolour_menu(&self) {
        if let Some(m) = self.menu.borrow_mut().as_mut() {
            let lines = std::mem::take(&mut m.lines);
            m.arrange(self, lines);
        }
    }

    pub fn menu_query(&self, q: &str) {
        self.core.borrow_mut().look.query = q.into();
        self.renew_menu();
        // The first page found is the one that Return opens.
        let menu = self.menu.borrow();
        if let Some(m) = menu.as_ref() {
            m.chosen.set(if q.trim().is_empty() { None } else { m.lines.iter().position(|l| matches!(l, Line::Page { .. })) });
            m.show_chosen();
            m.body.setNeedsDisplay(true);
        }
    }

    pub fn menu_step(&self, by: isize) {
        let menu = self.menu.borrow();
        let Some(m) = menu.as_ref() else { return };
        let can: Vec<usize> = (0..m.lines.len()).filter(|i| m.lines[*i].pick().is_some()).collect();
        if can.is_empty() {
            return;
        }
        let n = can.len() as isize;
        let at = m.chosen.get().and_then(|c| can.iter().position(|i| *i == c)).map_or(if by > 0 { 0 } else { n - 1 }, |p| (p as isize + by).rem_euclid(n));
        m.chosen.set(Some(can[at as usize]));
        m.show_chosen();
        // SAFETY: the panel is a live element.
        unsafe {
            let said = NSDictionary::from_slices(&[NSAccessibilityAnnouncementKey], &[&*super::any(NSString::from_str(&m.lines[can[at as usize]].words()))]);
            NSAccessibilityPostNotificationWithUserInfo(&m.panel, NSAccessibilityAnnouncementRequestedNotification, Some(&said));
        }
    }

    pub fn menu_enter(&self) {
        let i = self.menu.borrow().as_ref().and_then(|m| m.chosen.get());
        if let Some(i) = i {
            self.menu_press(i, false);
        }
    }

    pub fn menu_press(&self, i: usize, extra: bool) {
        let pick: Option<Pick> = self.menu.borrow().as_ref().and_then(|m| match m.lines.get(i)? {
            Line::Page { extra: e, .. } if extra => *e,
            l => l.pick(),
        });
        let Some(p) = pick else { return };
        if !Core::stays(p) {
            self.close_menu();
        }
        let v = self.core.borrow_mut().pick(p);
        self.act(v);
        self.renew_menu();
        if !Core::stays(p) && matches!(p, Pick::Tab(_) | Pick::Reopen(_) | Pick::Space(_)) {
            self.focus_page();
        }
    }

    /// A key in the search field. True when it was for the list.
    pub fn menu_key(&self, s: objc2::runtime::Sel) -> bool {
        if s == sel!(moveDown:) {
            self.menu_step(1);
        } else if s == sel!(moveUp:) {
            self.menu_step(-1);
        } else if s == sel!(insertNewline:) {
            self.menu_enter();
        } else if s == sel!(cancelOperation:) {
            self.close_menu();
        } else {
            return false;
        }
        true
    }
}
