//! What WebKit does not load. WebKit asks nobody while a page loads, so the filter lists are turned into its own
//! kind of rules. WebKit compiles these to a file and maps it, and needs much memory to do so: a helper process does
//! it (`--update-rules`), as with the filters for the reading engine.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use adblock::content_blocking::{CbRule, CbType};
use adblock::lists::{FilterSet, ParseOptions, RuleTypes};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::*;
use objc2_web_kit::*;

use super::{later, App};
use crate::shields;

/// The name of the few rules used until the full lists are there.
const FIRST: &str = "starter";

pub struct Rules {
    dir: PathBuf,
    store: Option<Retained<WKContentRuleListStore>>,
    list: RefCell<Option<Retained<WKContentRuleList>>>,
    ready: Cell<bool>,
    waiting: RefCell<Vec<Box<dyn FnOnce()>>>,
}

fn folder(data: &Path) -> PathBuf {
    data.join("filters").join("webkit")
}

fn store(dir: &Path, mtm: MainThreadMarker) -> Option<Retained<WKContentRuleListStore>> {
    // SAFETY: on the main thread.
    unsafe { WKContentRuleListStore::storeWithURL(Some(&NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&dir.to_string_lossy()), true)), mtm) }
}

fn json(text: &str) -> String {
    let mut set = FilterSet::new(true);
    set.add_filter_list(text.into(), ParseOptions { rule_types: RuleTypes::NetworkOnly, ..ParseOptions::default() });
    let rules: Vec<CbRule> = set.into_content_blocking().map(|r| r.0).unwrap_or_default();
    // What hides parts of a page comes from `shields`, by page.
    serde_json::to_string(&rules.into_iter().filter(|r| r.action.typ != CbType::CssDisplayNone).collect::<Vec<_>>()).unwrap_or_default()
}

impl Rules {
    pub fn new(a: &App) -> Self {
        let dir = folder(&a.data);
        // A folder that is not there yet is only made by the helper. Until then the few rules are kept elsewhere.
        let store = store(&dir, a.mtm).filter(|_| dir.is_dir());
        let r = Self { dir, store, list: RefCell::default(), ready: Cell::new(false), waiting: RefCell::default() };
        later(|a| a.engine().rules.reload(a));
        // WebKit must not keep a page waiting for ever.
        super::after(5.0, |a| a.engine().rules.done(None));
        r
    }

    pub fn list(&self) -> Option<Retained<WKContentRuleList>> {
        self.list.borrow().clone()
    }

    /// Runs `f` once the rules are there.
    pub fn ready(&self, f: impl FnOnce() + 'static) {
        if self.ready.get() {
            f();
        } else {
            self.waiting.borrow_mut().push(Box::new(f));
        }
    }

    fn done(&self, l: Option<Retained<WKContentRuleList>>) {
        if l.is_some() {
            *self.list.borrow_mut() = l;
        } else if self.ready.get() {
            return;
        }
        let first = !self.ready.replace(true);
        for f in self.waiting.take() {
            f();
        }
        if !first {
            later(|a| {
                let all: Vec<_> = a.webs.borrow().values().cloned().collect();
                for w in all {
                    w.refilter(a);
                }
            });
        }
    }

    /// Takes the newest rules that the helper has made.
    pub fn reload(&self, a: &App) {
        let Some(s) = self.store.clone().or_else(|| store(&self.dir, a.mtm).filter(|_| self.dir.is_dir())) else { return self.starter(a.mtm) };
        let of = s.clone();
        let b = RcBlock::new(move |names: *mut NSArray<NSString>| {
            // SAFETY: WebKit gives a list or null.
            let mut v: Vec<String> = unsafe { names.as_ref() }.map(|n| n.iter().map(|s| s.to_string()).filter(|s| s != FIRST).collect()).unwrap_or_default();
            v.sort();
            let Some(name) = v.pop() else { return later(|a| a.engine().rules.starter(a.mtm)) };
            let b = RcBlock::new(|l: *mut WKContentRuleList, _: *mut NSError| {
                // SAFETY: WebKit gives a list or null.
                let l = unsafe { Retained::retain(l) };
                later(move |a| match l {
                    Some(l) => a.engine().rules.done(Some(l)),
                    None => a.engine().rules.starter(a.mtm),
                });
            });
            // SAFETY: the block takes what WebKit gives.
            unsafe { of.lookUpContentRuleListForIdentifier_completionHandler(Some(&NSString::from_str(&name)), Some(&b)) };
        });
        // SAFETY: the block takes what WebKit gives.
        unsafe { s.getAvailableContentRuleListIdentifiers(Some(&b)) };
    }

    fn starter(&self, mtm: MainThreadMarker) {
        let dir = std::env::temp_dir().join(format!("pane-rules-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let Some(s) = store(&dir, mtm) else { return self.done(None) };
        let b = RcBlock::new(move |l: *mut WKContentRuleList, _: *mut NSError| {
            // It is mapped by now, so the file may go.
            let _ = std::fs::remove_dir_all(&dir);
            // SAFETY: WebKit gives a list or null.
            let l = unsafe { Retained::retain(l) };
            later(move |a| a.engine().rules.done(l));
        });
        // SAFETY: the block takes what WebKit gives.
        unsafe { s.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(Some(&NSString::from_str(FIRST)), Some(&NSString::from_str(&json(shields::STARTER))), Some(&b)) };
    }
}

/// Whether the helper has work to do.
pub fn stale(data: &Path) -> bool {
    shields::is_stale(&data.join("filters")) || std::fs::read_dir(folder(data)).map_or(true, |mut d| d.next().is_none())
}

/// The helper process: both kinds of filters, then exit.
pub fn make(data: &Path) -> Result<usize, String> {
    let mtm = MainThreadMarker::new().ok_or("not the main thread")?;
    let filters = data.join("filters");
    if shields::is_stale(&filters) {
        shields::update(&filters)?;
    }
    let mut text = String::new();
    for url in shields::LISTS {
        let url = NSURL::URLWithString(&NSString::from_str(url)).ok_or("bad address")?;
        // SAFETY: this process has nothing else to do while it waits.
        let d = NSData::dataWithContentsOfURL_options_error(&url, NSDataReadingOptions::empty()).map_err(|e| e.localizedDescription().to_string())?;
        let t = String::from_utf8_lossy(&d.to_vec()).into_owned();
        // A captive portal or error page is not a filter list.
        if !t.starts_with("[Adblock") {
            return Err("not a filter list".into());
        }
        text.push_str(&t);
        text.push('\n');
    }
    let rules = json(&text);
    let n = rules.matches("\"trigger\"").count();
    let dir = folder(data);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let s = store(&dir, mtm).ok_or("WebKit gives no place for rules")?;
    let stamp = format!("{:012}", crate::core::now());
    wait(|done| {
        let done = RcBlock::new(move |l: *mut WKContentRuleList, e: *mut NSError| {
            // SAFETY: WebKit gives an error or null.
            done(if l.is_null() { Err(unsafe { e.as_ref() }.map_or_else(|| "no rules".into(), |e| format!("{e:?}"))) } else { Ok(()) });
        });
        // SAFETY: the block takes what WebKit gives.
        unsafe { s.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(Some(&NSString::from_str(&stamp)), Some(&NSString::from_str(&rules)), Some(&done)) };
    })?;
    // Older ones go. A browser that has one open keeps it until it takes the new one.
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if !f.file_name().to_string_lossy().contains(&stamp) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    Ok(n)
}

type Done = Box<dyn Fn(Result<(), String>)>;

/// Starts something and lets the system work until it is done.
fn wait(start: impl FnOnce(Done)) -> Result<(), String> {
    let got = std::rc::Rc::new(RefCell::new(None));
    let to = got.clone();
    start(Box::new(move |r| *to.borrow_mut() = Some(r)));
    let began = Instant::now();
    while got.borrow().is_none() {
        if began.elapsed() > Duration::from_secs(300) {
            return Err("WebKit took too long".into());
        }
        // SAFETY: a constant of the system.
        NSRunLoop::mainRunLoop().runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &NSDate::dateWithTimeIntervalSinceNow(0.2));
    }
    got.take().unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_become_rules_of_webkit() {
        let j = json("||ads.example^$third-party\n@@||ads.example/ok.js\n##.ad\n! a comment\n");
        assert!(j.contains("third-party") && j.contains("ignore-previous-rules") && !j.contains("css-display-none"), "{j}");
        assert!(json(shields::STARTER).matches("\"trigger\"").count() >= 25);
    }
}
