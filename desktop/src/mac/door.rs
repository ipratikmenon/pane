//! A door for tests: orders on standard input, one a line, each with one line of answer. It is only in debug builds,
//! and only opens with `PANE_DOOR` set. See `desktop/mac/test.py`.

use std::io::BufRead;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::*;
use objc2_foundation::*;
use serde_json::{json, Value};

use super::{app, on_main, App};
use crate::core::Kind;
use crate::keys::Cmd;

pub fn open() {
    if std::env::var_os("PANE_DOOR").is_none() {
        return;
    }
    std::thread::spawn(|| {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            on_main(move |a| {
                if let Some(v) = order(a, &l) {
                    println!("{v}");
                }
            });
        }
        // The test has ended.
        std::process::exit(0);
    });
}

fn state(a: &App) -> Value {
    let c = a.core.borrow();
    let menu = a.menu.borrow();
    let id = c.tab().id;
    json!({
        "tabs": c.tabs.iter().map(|t| json!({ "id": t.id, "title": t.title, "url": t.url, "press": t.kind == Kind::Press, "live": t.live, "loading": t.loading, "back": t.back, "why": t.why })).collect::<Vec<_>>(),
        "active": c.active, "vertical": c.vertical, "closed": c.store.closed.len(), "field": a.field.stringValue().to_string(), "editing": a.editing(),
        "menu": menu.as_ref().map(|m| m.lines.iter().map(|l| l.words()).collect::<Vec<_>>()),
        "note": a.notes.borrow().get(&id), "alert": a.alert.borrow().as_ref().map(|n| n.messageText().to_string()), "engine": a.engine.get().is_some(),
        "rules": a.engine.get().map(|e| e.rules.list().map(|l| unsafe { l.identifier() }.to_string())),
        "spots": a.frame.map(a), "place": place(&a.window),
        "window": a.window.windowNumber(), "panel": menu.as_ref().map(|m| m.panel.windowNumber()), "title": a.window.title().to_string(),
        "focus": a.window.firstResponder().map(|r| r.class().name().to_string_lossy().into_owned()), "webs": a.webs.borrow().len(), "dark": a.dark.get(),
        "text": a.press(id).and_then(|p| p.v.borrow().tape().map(|t| t.text.chars().take(4000).collect::<String>())),
        "top": a.press(id).map(|p| p.v.borrow().top()),
        "icons": a.icons.borrow().keys().cloned().collect::<Vec<_>>(),
    })
}

/// Where the window is on the screen, from the top left.
fn place(w: &NSWindow) -> [f64; 4] {
    let (r, s) = (w.frame(), w.screen().map_or(0.0, |s| s.frame().size.height));
    [r.origin.x, s - r.origin.y - r.size.height, r.size.width, r.size.height]
}

fn key(a: &App, name: &str, mods: &str) {
    let (code, c) = match name {
        "return" => (36, "\r"),
        "escape" => (53, "\u{1b}"),
        "down" => (125, "\u{F701}"),
        "up" => (126, "\u{F700}"),
        "left" => (123, "\u{F702}"),
        "space" => (49, " "),
        "tab" => (48, "\t"),
        "f8" => (100, "\u{F70B}"),
        // The number does not matter for letters.
        c => (200, c),
    };
    let mut f = NSEventModifierFlags::empty();
    for m in mods.split('+') {
        f |= match m {
            "cmd" => NSEventModifierFlags::Command,
            "shift" => NSEventModifierFlags::Shift,
            "alt" => NSEventModifierFlags::Option,
            "ctrl" => NSEventModifierFlags::Control,
            _ => NSEventModifierFlags::empty(),
        };
    }
    let w = a.menu.borrow().as_ref().map_or_else(|| a.window.windowNumber(), |m| m.panel.windowNumber());
    let s = NSString::from_str(c);
    let e = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown, NSPoint::ZERO, f, 0.0, w, None, &s, &s, false, code);
    if let Some(e) = e {
        // Through the queue of the program, as a real key comes.
        NSApplication::sharedApplication(a.mtm).postEvent_atStart(&e, false);
    }
}

/// A press of the mouse at a place counted from the window's top left corner.
fn click(a: &App, x: f64, y: f64, n: isize) {
    let at = NSPoint::new(x, a.window.frame().size.height - y);
    for (kind, p) in [(NSEventType::LeftMouseDown, 1.0), (NSEventType::LeftMouseUp, 0.0)] {
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind, at, NSEventModifierFlags::empty(), 0.0, a.window.windowNumber(), None, 0, n, p);
        if let Some(e) = e {
            NSApplication::sharedApplication(a.mtm).postEvent_atStart(&e, false);
        }
    }
}

/// The window as it draws itself, for when no picture of the screen may be taken.
fn shot(w: &NSWindow, path: &str) -> bool {
    let Some(v) = w.contentView() else { return false };
    let Some(r) = v.bitmapImageRepForCachingDisplayInRect(v.bounds()) else { return false };
    v.cacheDisplayInRect_toBitmapImageRep(v.bounds(), &r);
    // SAFETY: no properties are given.
    let d = unsafe { r.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    d.is_some_and(|d| d.writeToFile_atomically(&NSString::from_str(path), true))
}

fn order(a: &std::rc::Rc<App>, l: &str) -> Option<Value> {
    let (op, rest) = l.split_once(' ').unwrap_or((l, ""));
    let ok = |b: bool| Some(json!({ "ok": b }));
    match op {
        "state" => return Some(state(a)),
        "open" => a.open(rest),
        "go" => {
            let v = a.core.borrow_mut().typed(rest);
            a.act(v);
            a.focus_page();
        }
        "run" => {
            let c = [Cmd::NewTab, Cmd::CloseTab, Cmd::Reopen, Cmd::NextTab, Cmd::Tabs, Cmd::Back, Cmd::Forward, Cmd::Reload, Cmd::VerticalTabs, Cmd::Find, Cmd::Full, Cmd::Address, Cmd::NewPrivate, Cmd::ZoomIn, Cmd::ZoomReset, Cmd::Bookmark]
                .into_iter().find(|c| format!("{c:?}") == rest);
            let Some(c) = c else { return ok(false) };
            a.run(c);
        }
        // Into whatever has the keys, as from a keyboard.
        "type" => {
            let w = NSApplication::sharedApplication(a.mtm).keyWindow().or_else(|| a.menu.borrow().as_ref().map(|m| Retained::into_super(Retained::into_super(m.panel.clone())))).unwrap_or_else(|| a.window.clone());
            let Some(t) = w.firstResponder().and_then(|r| r.downcast::<NSTextView>().ok()) else { return ok(false) };
            let all = NSTextInputClient::selectedRange(&*t);
            // SAFETY: a string is what it takes.
            unsafe { t.insertText_replacementRange(&NSString::from_str(rest), all) };
        }
        "key" => {
            let (name, mods) = rest.split_once(' ').unwrap_or((rest, ""));
            key(a, name, mods);
        }
        "click" | "double" => {
            let n: Vec<f64> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
            click(a, *n.first()?, *n.get(1)?, if op == "double" { 2 } else { 1 });
        }
        // The first line of the tab menu that begins so.
        "pick" | "end" => {
            let i = a.menu.borrow().as_ref().and_then(|m| m.lines.iter().position(|l| l.words().starts_with(rest) && l.pick().is_some()));
            let Some(i) = i else { return ok(false) };
            a.menu_press(i, op == "end");
        }
        "answer" => {
            let n = a.alert.borrow().clone();
            let Some(b) = n.and_then(|n| n.buttons().iter().find(|b| b.title().to_string() == rest)) else { return ok(false) };
            // SAFETY: a plain press.
            unsafe { b.performClick(None) };
        }
        "act" => {
            use super::menus::Act;
            a.do_act(match rest {
                "clear" => Act::ClearData,
                "shields" => Act::Shields,
                "site" => Act::ShieldSite,
                "reading" => Act::Reading,
                _ => return ok(false),
            });
        }
        "look" => {
            // SAFETY: constants of AppKit.
            let n = NSAppearance::appearanceNamed(unsafe { if rest == "dark" { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } });
            NSApplication::sharedApplication(a.mtm).setAppearance(n.as_deref());
        }
        "scroll" => {
            let y: f64 = rest.parse().ok()?;
            a.press(a.active())?.by(y);
        }
        "notice" => a.notice(rest),
        "unload" => {
            // Every hidden tab has waited long enough.
            a.unload(std::time::Duration::ZERO);
        }
        "group" => {
            let id = a.active();
            let g = {
                let mut c = a.core.borrow_mut();
                let g = c.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
                c.groups.push(crate::store::Group { id: g, name: rest.into(), color: 1, collapsed: false });
                g
            };
            a.to_group(id, Some(g));
        }
        "shot" => return ok(shot(&a.window, rest)),
        "shotmenu" => {
            let p = a.menu.borrow().as_ref().map(|m| m.panel.clone());
            return ok(p.is_some_and(|p| shot(&p, rest)));
        }
        "js" => {
            let Some(w) = a.web(a.active()) else { return Some(json!({ "error": "not a page of WebKit" })) };
            w.ask(rest, |_, _, v: Option<Retained<AnyObject>>| {
                let s = v.map(|v| v.downcast::<NSString>().map_or_else(|v| format!("{v:?}"), |s| s.to_string()));
                println!("{}", json!({ "value": s }));
            });
            return None;
        }
        "quit" => {
            let _ = app();
            println!("{}", json!({ "ok": true }));
            NSApplication::sharedApplication(a.mtm).terminate(None);
        }
        _ => return ok(false),
    }
    ok(true)
}
