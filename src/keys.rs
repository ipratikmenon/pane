//! Commands and the keys that run them. Both the window and the page engines use this table.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    NewTab,
    NewPrivate,
    CloseTab,
    Reopen,
    NextTab,
    PrevTab,
    /// 1 to 8; 9 is the last tab.
    TabNumber(u8),
    Back,
    Forward,
    Reload,
    Address,
    Find,
    Print,
    DevTools,
    Bookmark,
    Expand,
    VerticalTabs,
    Reader,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Esc: leaves full screen. Not in `command`, because Esc has other uses in a page or field.
    Leave,
    /// Moves the site to Servo, or back.
    Engine,
    /// Moves the site from the reading engine to WebView2, or back.
    Full,
    /// Point at part of a page to hide it.
    Pick,
    /// A QR code of the address, to carry the page to a phone.
    Qr,
    Source,
    Translate,
    /// The menu, for those without a mouse.
    Menu,
    /// The tab menu: search, closed tabs, workspaces.
    Tabs,
}

pub fn command(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Cmd> {
    use Cmd::*;
    Some(match (ctrl, shift, alt, vk) {
        (true, false, false, 0x54) => NewTab,                // T
        (true, true, false, 0x4e) => NewPrivate,             // Shift N
        (true, false, false, 0x57 | 0x73) => CloseTab,       // W, F4
        (true, true, false, 0x54) => Reopen,                 // Shift T
        (true, false, false, 0x09 | 0x22) => NextTab,        // Tab, PgDn
        (true, true, false, 0x09) | (true, false, false, 0x21) => PrevTab,
        (true, false, false, 0x31..=0x39) => TabNumber((vk - 0x30) as u8),
        (false, false, true, 0x25) => Back,                  // Alt Left
        (false, false, true, 0x27) => Forward,               // Alt Right
        (true, _, false, 0x52) | (false, false, false, 0x74) => Reload, // R, F5
        (true, false, false, 0x4c) | (false, false, true, 0x44) | (false, false, false, 0x75) => Address, // L, Alt D, F6
        (true, false, false, 0x46) => Find,                  // F
        (true, false, false, 0x50) => Print,                 // P
        (false, false, false, 0x7b) | (true, true, false, 0x49) => DevTools, // F12, Shift I
        (true, false, false, 0x44) => Bookmark,              // D
        (false, false, false, 0x7a) => Expand,               // F11
        (false, false, false, 0x79) | (false, false, true, 0x45) => Menu, // F10, Alt E
        (true, true, false, 0x45) => VerticalTabs,           // Shift E
        (true, true, false, 0x41) => Tabs,                   // Shift A
        (false, false, false, 0x78) | (false, true, true, 0x52) => Reader, // F9, Alt Shift R
        (true, false, false, 0x55) => Source,                // U
        (false, false, false, 0x77) => Full,                 // F8
        (true, _, false, 0xbb | 0x6b) => ZoomIn,
        (true, _, false, 0xbd | 0x6d) => ZoomOut,
        (true, false, false, 0x30 | 0x60) => ZoomReset,
        _ => return None,
    })
}

/// Text made safe to put in an address.
pub fn encode(t: &str) -> String {
    let mut q = String::with_capacity(t.len());
    for b in t.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => q.push(b as char),
            b' ' => q.push('+'),
            _ => q.push_str(&format!("%{b:02X}")),
        }
    }
    q
}

/// Where searches can go: the name and the address up to the words. The first is the default.
pub const SEARCHES: [(&str, &str); 5] = [
    ("DuckDuckGo", "https://duckduckgo.com/?q="),
    ("Google", "https://www.google.com/search?q="),
    ("Bing", "https://www.bing.com/search?q="),
    ("Brave", "https://search.brave.com/search?q="),
    ("Startpage", "https://www.startpage.com/do/search?q="),
];
static CHOSEN: AtomicUsize = AtomicUsize::new(0);

/// The name of the search engine in use.
pub fn search_name() -> &'static str {
    SEARCHES[CHOSEN.load(Relaxed)].0
}

/// Sends searches to another engine from now on. A name that is not known changes nothing.
pub fn choose_search(name: &str) {
    if let Some(i) = named(name) {
        CHOSEN.store(i, Relaxed);
    }
}

fn named(name: &str) -> Option<usize> {
    SEARCHES.iter().position(|s| s.0 == name)
}

fn search_at(i: usize, t: &str) -> String {
    format!("{}{}", SEARCHES[i].1, encode(t))
}

pub fn search(t: &str) -> String {
    search_at(CHOSEN.load(Relaxed), t)
}

/// Whether an address belongs to one of the search engines.
#[allow(dead_code)]
pub fn is_search(url: &str) -> bool {
    let host = |u: &str| u.split('/').nth(2).unwrap_or("").to_string();
    let h = host(url);
    SEARCHES.iter().any(|s| host(s.1) == h)
}

/// What was typed in the address field, as an address to open.
pub fn to_url(typed: &str) -> String {
    let t = typed.trim();
    let lower = t.to_ascii_lowercase();
    if lower.contains("://") && !lower.starts_with("javascript:") || lower.starts_with("about:") {
        return t.into();
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let (name, port) = host.rsplit_once(':').unwrap_or((host, ""));
    let port_ok = port.bytes().all(|b| b.is_ascii_digit());
    let local = name == "localhost" || name == "127.0.0.1" || name == "[::1]";
    // A real ending such as `.com`, or an IP address; "3.14" and "e.g." are searches.
    let ip = name.split('.').count() == 4 && name.split('.').all(|p| p.parse::<u8>().is_ok());
    let dotted = name.rsplit_once('.').is_some_and(|(a, b)| {
        !a.is_empty() && b.len() >= 2 && b.chars().all(char::is_alphabetic)
    });
    if !t.contains(char::is_whitespace) && port_ok && !t.contains('@') && (local || ip || dotted) {
        return format!("{}://{t}", if local || ip { "http" } else { "https" });
    }
    search(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_searches() {
        for (typed, url) in [
            ("example.com", "https://example.com"),
            (" example.com/a b".trim_end_matches(" b"), "https://example.com/a"),
            ("localhost:3000/x", "http://localhost:3000/x"),
            ("192.168.1.1", "http://192.168.1.1"),
            ("http://a.com", "http://a.com"),
            ("about:blank", "about:blank"),
            ("3.14", "https://duckduckgo.com/?q=3.14"),
            ("c++ & rust", "https://duckduckgo.com/?q=c%2B%2B+%26+rust"),
            ("javascript:alert(1)", "https://duckduckgo.com/?q=javascript%3Aalert%281%29"),
            ("me@example.com", "https://duckduckgo.com/?q=me%40example.com"),
            ("what is example.com", "https://duckduckgo.com/?q=what+is+example.com"),
        ] {
            assert_eq!(to_url(typed), url);
        }
    }

    /// Does not touch the choice itself: the other tests search at the same time.
    #[test]
    fn search_engines() {
        assert_eq!((named("DuckDuckGo"), named("Nobody"), named("")), (Some(0), None, None));
        assert_eq!(search_at(named("Google").unwrap(), "c++ & rust"), "https://www.google.com/search?q=c%2B%2B+%26+rust");
        assert!(SEARCHES.iter().all(|s| s.1.starts_with("https://") && s.1.ends_with("?q=")));
        assert!(is_search("https://www.google.com/search?q=a") && !is_search("https://accounts.google.com/") && !is_search("about:blank"));
    }

    #[test]
    fn shortcuts() {
        assert_eq!(command(0x54, true, false, false), Some(Cmd::NewTab));
        assert_eq!(command(0x54, true, true, false), Some(Cmd::Reopen));
        assert_eq!(command(0x54, false, false, false), None);
        assert_eq!(command(0x39, true, false, false), Some(Cmd::TabNumber(9)));
    }
}
