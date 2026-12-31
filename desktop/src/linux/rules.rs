//! The ad filter for WebKit. A program cannot answer for each request there, so WebKit gets the lists as
//! rules that it compiles. That takes much memory, so a short-lived helper does it (see `HELPER`), and the
//! browser only maps the compiled file.

use std::path::{Path, PathBuf};
use std::{fs, io};

use adblock::content_blocking::{CbRule, CbType};
use adblock::lists::{FilterSet, ParseOptions, RuleTypes};
use gtk::{gio, glib};
use webkit6::UserContentFilterStore;

/// Set for the helper: the folder with the lists.
pub const HELPER: &str = "PANE_MAKE_RULES";
/// WebKit takes no more than this in one list.
const MAX: usize = 150_000;
const NAME: &str = "pane";

/// Where compiled rules are, and how much of the lists is in them.
fn folder(filters: &Path) -> PathBuf {
    filters.join("webkit")
}

fn mark(filters: &Path) -> PathBuf {
    filters.join("webkit.txt")
}

/// Whether there are lists that the rules have to be made from. The helper takes them away when it is done.
pub fn missing(filters: &Path) -> bool {
    filters.join("list0.txt").exists()
}

/// The rules as WebKit reads them, and how many. `full` is for everything that it can express; else only
/// whole hosts, which cannot fail.
pub fn json(lists: &[String], full: bool) -> (String, usize) {
    let mut set = FilterSet::new(true);
    for l in lists {
        let text = if full { l.clone() } else { l.lines().filter(|l| is_host(l)).collect::<Vec<_>>().join("\n") };
        set.add_filter_list(text, ParseOptions { rule_types: RuleTypes::NetworkOnly, ..ParseOptions::default() });
    }
    let Ok((rules, _)) = set.into_content_blocking() else { return ("[]".into(), 0) };
    // Exceptions come last and must not be lost.
    let (mut block, keep): (Vec<CbRule>, Vec<CbRule>) = rules.into_iter().filter(sound).partition(|r| r.action.typ == CbType::Block);
    block.truncate(MAX.saturating_sub(keep.len()));
    block.extend(keep);
    (serde_json::to_string(&block).unwrap_or_else(|_| "[]".into()), block.len())
}

/// One bad rule makes WebKit refuse them all.
fn sound(r: &CbRule) -> bool {
    let u = &r.trigger.url_filter;
    !u.is_empty() && !u.starts_with('*') && !u.contains("(?") && !r.trigger.resource_type.as_ref().is_some_and(|t| t.is_empty())
}

/// `||host^`, with nothing more to it than `$third-party`.
fn is_host(l: &str) -> bool {
    let Some(rest) = l.strip_prefix("||") else { return false };
    let Some((host, more)) = rest.split_once('^') else { return false };
    (more.is_empty() || more == "$third-party") && host.contains('.') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn open(dir: &Path) -> UserContentFilterStore {
    let _ = fs::create_dir_all(dir);
    UserContentFilterStore::new(&dir.to_string_lossy())
}

/// The helper process. Tries all the lists first.
pub fn make(filters: &Path) -> io::Result<()> {
    // No window is opened here, but WebKit's functions want it.
    gtk::init().map_err(io::Error::other)?;
    let lists: Vec<String> = (0..2).filter_map(|i| fs::read_to_string(filters.join(format!("list{i}.txt"))).ok()).collect();
    let store = open(&folder(filters));
    let _ = fs::remove_file(mark(filters));
    for full in [true, false] {
        let (rules, n) = json(&lists, full);
        match glib::MainContext::default().block_on(store.save_future(NAME, &glib::Bytes::from_owned(rules.into_bytes()))) {
            Ok(_) => {
                for i in 0..2 {
                    let _ = fs::remove_file(filters.join(format!("list{i}.txt")));
                }
                return fs::write(mark(filters), format!("{} {n}", if full { "full" } else { "hosts" }));
            }
            Err(e) => eprintln!("pane: WebKit refused {n} rules: {e}"),
        }
    }
    Err(io::Error::other("no rules"))
}

/// Gives the rules made by the helper, or a few of the worst hosts until there are any.
pub fn load(filters: &Path, private: bool, done: impl FnOnce(Option<webkit6::UserContentFilter>) + 'static) {
    let made = mark(filters).exists();
    // A private window leaves nothing: what it has to write goes to memory, and away again at once.
    let scrap = glib::user_runtime_dir().join(format!("pane-rules-{}", std::process::id()));
    let dir = if made { folder(filters) } else if private { scrap.clone() } else { filters.join("starter") };
    let store = open(&dir);
    let starter = move |store: UserContentFilterStore, done: Box<dyn FnOnce(Option<webkit6::UserContentFilter>)>| {
        let (rules, _) = json(&[crate::shields::STARTER.into()], true);
        store.save(NAME, &glib::Bytes::from_owned(rules.into_bytes()), None::<&gio::Cancellable>, move |r| {
            let _ = fs::remove_dir_all(&scrap);
            done(r.ok());
        });
    };
    if !made {
        return starter(store, Box::new(done));
    }
    store.load(NAME, None::<&gio::Cancellable>, move |r| done(r.ok()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_become_rules() {
        let list = "[Adblock Plus 2.0]\n||ads.example^\n||track.example^$third-party\n/banner/ad.js$script\n@@||ads.example/ok.js\n##.ad\nnews.example##.promo\n||x.example^$csp=script-src\n".to_string();
        let (j, n) = json(&[list.clone()], true);
        assert!(j.contains("ads\\\\.example") && j.contains("third-party") && j.contains("ignore-previous-rules"), "{j}");
        assert!(!j.contains("css-display-none"), "hiding is done by the browser: {j}");
        assert!(j.rfind("\"block\"") < j.find("\"ignore-previous-rules\""));
        assert!(n >= 4);
        let (j, _) = json(&[list], false);
        assert!(j.contains("track\\\\.example") && !j.contains("banner"));
        assert!(json(&[crate::shields::STARTER.into()], true).1 >= 30);
    }
}