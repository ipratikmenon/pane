//! Searching in the page: a small bar at its top right corner.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{sel, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;

use super::draw::{self, rect};
use super::{field_look, plain_field, App};

const W: f64 = 330.0;

pub struct Bar {
    back: Retained<NSBox>,
    pub field: Retained<NSTextField>,
    count: Retained<NSTextField>,
    /// What the page has been searched for.
    last: RefCell<String>,
}

impl Bar {
    fn new(a: &App) -> Self {
        let b = NSBox::initWithFrame(NSBox::alloc(a.mtm), rect(0.0, 0.0, W, 40.0));
        b.setBoxType(NSBoxType::Custom);
        b.setTitlePosition(NSTitlePosition::NoTitle);
        b.setCornerRadius(9.0);
        b.setBorderWidth(1.0);
        b.setContentViewMargins(NSSize::ZERO);
        let field = plain_field(a.mtm, "Find in page");
        field.setFrame(rect(14.0, 11.0, 150.0, 18.0));
        // SAFETY: the delegate lives as long as the program.
        unsafe { field.setDelegate(Some(a.boss.as_delegate())) };
        b.addSubview(&field);
        let count = NSTextField::labelWithString(&NSString::from_str(""), a.mtm);
        count.setFrame(rect(166.0, 11.0, 68.0, 17.0));
        count.setAlignment(NSTextAlignment::Right);
        count.setFont(Some(&draw::font(11.0, false)));
        b.addSubview(&count);
        for (i, (icon, say, act)) in [("chevron.up", "Previous", sel!(findPrevious:)), ("chevron.down", "Next", sel!(findNext:)), ("xmark", "Close", sel!(findDone:))].into_iter().enumerate() {
            let say = NSString::from_str(say);
            let Some(pic) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(icon), Some(&say)) else { continue };
            // SAFETY: `Boss` has these methods, and lives as long as the program.
            let k = unsafe { NSButton::buttonWithImage_target_action(&pic, Some(&a.boss), Some(act), a.mtm) };
            k.setBordered(false);
            k.setFrame(rect(240.0 + 28.0 * i as f64, 7.0, 26.0, 26.0));
            k.setToolTip(Some(&say));
            b.addSubview(&k);
        }
        b.setHidden(true);
        a.stage.addSubview(&b);
        Self { back: b, field, count, last: RefCell::default() }
    }

    pub fn place(&self, stage: NSSize) {
        self.back.setFrameOrigin(NSPoint::new((stage.width - W - 18.0).max(8.0), 10.0));
    }

    fn say(&self, s: &str) {
        self.count.setStringValue(&NSString::from_str(s));
    }
}

impl App {
    fn bar(&self) -> &Bar {
        let new = self.find.get().is_none();
        let b = self.find.get_or_init(|| Bar::new(self));
        if new {
            self.find_look();
        }
        b
    }

    pub fn find_look(&self) {
        let (Some(b), p) = (self.find.get(), self.palette()) else { return };
        field_look(&b.field, p);
        b.back.setFillColor(&draw::color(p.tab));
        b.back.setBorderColor(&draw::color(p.tab_line));
        b.count.setTextColor(Some(&draw::color(p.muted)));
    }

    pub fn find_open(&self) {
        self.close_menu();
        let b = self.bar();
        // Pages are added later than the bar, and must not cover it.
        b.back.removeFromSuperview();
        self.stage.addSubview(&b.back);
        b.place(self.stage.bounds().size);
        b.back.setHidden(false);
        b.last.borrow_mut().clear();
        b.say("");
        self.window.makeFirstResponder(Some(&b.field));
        // SAFETY: nobody is named as the sender.
        unsafe { b.field.selectText(None) };
    }

    pub fn find_close(&self) {
        let Some(b) = self.find.get().filter(|b| !b.back.isHidden()) else { return };
        let had = b.field.currentEditor().is_some();
        b.back.setHidden(true);
        if let Some(p) = self.press(self.active()) {
            p.look(press::view::View::unfind);
        }
        if had {
            self.focus_page();
        }
    }

    /// Searches while typing in the reading engine, where it costs nothing; WebKit waits for Return.
    pub fn find_typed(&self) {
        let b = self.bar();
        let what = b.field.stringValue().to_string();
        b.say("");
        if let Some(p) = self.press(self.active()) {
            let mut n = 0;
            p.look(|v| if what.is_empty() { v.unfind() } else { n = v.find(&what) });
            b.say(&match (n, what.is_empty()) {
                (_, true) => String::new(),
                (0, _) => "Not found".into(),
                (1, _) => "1 match".into(),
                _ => format!("{n} matches"),
            });
            *b.last.borrow_mut() = what;
        }
    }

    pub fn find_again(&self, back: bool) {
        let b = self.bar();
        if b.back.isHidden() && b.last.borrow().is_empty() {
            return self.find_open();
        }
        let what = b.field.stringValue().to_string();
        if what.is_empty() {
            return;
        }
        if let Some(w) = self.web(self.active()) {
            w.find(&what, back);
        } else if let Some(p) = self.press(self.active()) {
            if *b.last.borrow() != what {
                return self.find_typed();
            }
            // The reading engine goes forward only, and round at the end.
            p.look(|v| v.find_next());
        }
        *b.last.borrow_mut() = what;
    }

    pub fn found(&self, ok: bool) {
        self.bar().say(if ok { "" } else { "Not found" });
    }

    pub fn find_key(&self, s: Sel) -> bool {
        if s == sel!(insertNewline:) {
            self.find_again(NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Shift));
        } else if s == sel!(cancelOperation:) {
            self.find_close();
            self.focus_page();
        } else {
            return false;
        }
        true
    }
}
