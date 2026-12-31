//! Ad and tracker blocking.
//!
//! Lists are compiled by a short-lived helper process (`--update-filters`), because parsing them
//! needs far more memory than using them. The browser only maps the compiled file.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
#[cfg(windows)]
use windows::core::HSTRING;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, HANDLE};
#[cfg(windows)]
use windows::Win32::System::Com::Urlmon::URLDownloadToFileW;
#[cfg(windows)]
use windows::Win32::System::Memory::*;

pub const LISTS: [&str; 2] = [
    "https://easylist.to/easylist/easylist.txt",
    "https://easylist.to/easylist/easyprivacy.txt",
];
const MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);

/// Used for the few seconds before the full lists arrive on the very first run.
pub const STARTER: &str = "||doubleclick.net^
||googlesyndication.com^
||googleadservices.com^
||google-analytics.com^
||googletagmanager.com^
||googletagservices.com^
||adservice.google.com^
||amazon-adsystem.com^
||adnxs.com^
||criteo.com^
||criteo.net^
||taboola.com^
||outbrain.com^
||scorecardresearch.com^
||quantserve.com^
||rubiconproject.com^
||pubmatic.com^
||openx.net^
||casalemedia.com^
||connect.facebook.net^$third-party
||facebook.com/tr^
||hotjar.com^$third-party
||segment.io^$third-party
||mixpanel.com^$third-party
||clarity.ms^
||bat.bing.com^
||moatads.com^
||adsrvr.org^
||demdex.net^
||bluekai.com^";

/// Everything the request handler needs. Kept apart from the window state so a request can be
/// answered at any moment.
pub struct Shields {
    /// Parts of pages the user has hidden, by site.
    pub hidden: RefCell<HashMap<String, Vec<String>>>,
    engine: RefCell<Engine>,
    pub on: Cell<bool>,
    /// Sites where the user switched blocking off.
    pub allow: RefCell<HashSet<String>>,
    pub total: Cell<u64>,
}

impl Shields {
    pub fn new() -> Self {
        let mut set = FilterSet::new(false);
        set.add_filter_list(STARTER.into(), ParseOptions::default());
        Self {
            hidden: RefCell::default(),
            engine: RefCell::new(Engine::new_with_filter_set(set)),
            on: Cell::new(true),
            allow: RefCell::default(),
            total: Cell::new(0),
        }
    }

    /// Switches to the newest compiled list. Returns false when there is none that loads.
    pub fn load(&self, dir: &Path) -> bool {
        let Some(path) = newest(dir) else { return false };
        let Some(map) = Mapped::open(&path) else { return false };
        let mut engine = Engine::default();
        // SAFETY: the mapping is read-only, and a compiled file is never rewritten: each update
        // gets a new name.
        if unsafe { engine.deserialize_from_owner(map) }.is_err() {
            let _ = fs::remove_file(&path);
            return false;
        }
        *self.engine.borrow_mut() = engine;
        true
    }

    pub fn active_for(&self, page: &str) -> bool {
        self.on.get() && !self.allow.borrow().contains(site(page))
    }

    pub fn blocks(&self, url: &str, page: &str, kind: &str) -> bool {
        if !url.starts_with("http") && !url.starts_with("ws") {
            return false;
        }
        let Ok(req) = Request::new(url, page, kind, "get") else { return false };
        let r = self.engine.borrow().check_network_request(&req);
        r.filter.is_some() && (r.important || r.exception.is_none())
    }

    /// A script that hides the ad slots known for this page and the parts the user has hidden, run as soon as it starts loading.
    pub fn page_css(&self, url: &str) -> Option<String> {
        let mut all: Vec<String> = self.hidden.borrow().get(site(url)).cloned().unwrap_or_default();
        if self.active_for(url) {
            all.extend(self.engine.borrow().url_cosmetic_resources(url).hide_selectors);
        }
        css_script(all)
    }

    /// All that hides parts of a page, as one style sheet: for an engine without scripts.
    #[allow(dead_code)]
    pub fn sheet(&self, url: &str, classes: Vec<String>, ids: Vec<String>) -> String {
        let mut all: Vec<String> = self.hidden.borrow().get(site(url)).cloned().unwrap_or_default();
        if self.active_for(url) {
            let engine = self.engine.borrow();
            let r = engine.url_cosmetic_resources(url);
            if !r.generichide {
                all.extend(engine.hidden_class_id_selectors(classes, ids, &r.exceptions));
            }
            all.extend(r.hide_selectors);
        }
        rules(all)
    }

    /// Hides ad slots by the class names and ids actually present in the page.
    pub fn class_css(&self, url: &str, found: &str) -> Option<String> {
        let (classes, ids): (Vec<String>, Vec<String>) = serde_json::from_str(found).ok()?;
        let engine = self.engine.borrow();
        let r = engine.url_cosmetic_resources(url);
        if r.generichide {
            return None;
        }
        css_script(engine.hidden_class_id_selectors(classes, ids, &r.exceptions))
    }
}

/// Tells pages that the user does not want to be tracked or sold.
pub const GPC: &str = "Object.defineProperty(Navigator.prototype,'globalPrivacyControl',{get:()=>true,configurable:true})";

/// Collects class names and ids; the answer goes to [`Shields::class_css`].
pub const COLLECT: &str = "(()=>{const c=new Set,i=new Set;for(const e of document.querySelectorAll('[class],[id]')){\
if(e.id&&typeof e.id==='string')i.add(e.id);for(const k of e.classList)c.add(k);if(c.size+i.size>20000)break}\
return[[...c],[...i]]})()";

/// One rule each: a selector the engine does not know must not take the others with it.
fn rules(selectors: impl IntoIterator<Item = String>) -> String {
    let mut css = String::new();
    for s in selectors {
        css.push_str(&s);
        css.push_str("{display:none!important}\n");
    }
    css
}

fn css_script(selectors: impl IntoIterator<Item = String>) -> Option<String> {
    let css = rules(selectors);
    if css.is_empty() {
        return None;
    }
    let css = serde_json::to_string(&css).ok()?;
    Some(format!(
        "(()=>{{const s=new CSSStyleSheet;s.replaceSync({css});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}})()"
    ))
}

/// Host name of a page without `www.`: the key for per-site settings.
pub fn site(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |x| x.1);
    // A browser takes `\` for `/`: without it here, `https://evil.com\@good.com` would pass for good.com.
    let host = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = if host.starts_with('[') {
        host.split_inclusive(']').next().unwrap_or(host)
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host.strip_prefix("www.").unwrap_or(host)
}

/// The part of a site's name that its sign-in is likely shared by: `a.com` for `www.shop.a.com`.
#[allow(dead_code)]
pub fn family(site: &str) -> &str {
    if site.starts_with('[') || site.parse::<std::net::Ipv4Addr>().is_ok() {
        return site;
    }
    let mut dots = site.rmatch_indices('.').map(|d| d.0);
    let (Some(last), second, third) = (dots.next(), dots.next(), dots.next()) else { return site };
    let Some(second) = second else { return site };
    // `co.uk` and the like.
    if site.len() - last == 3 && last - second <= 4 {
        return third.map_or(site, |t| &site[t + 1..]);
    }
    &site[second + 1..]
}

/// Whether a site is known to be an application or a player, so that trying the reading engine first
/// would only cost time. Whole hosts: the help pages of such a site are often good to read.
#[allow(dead_code)]
pub fn is_app(url: &str) -> bool {
    const HOSTS: [&str; 28] = [
        "youtube.com", "music.youtube.com", "instagram.com", "facebook.com", "messenger.com", "x.com", "twitter.com", "tiktok.com",
        "netflix.com", "primevideo.com", "disneyplus.com", "twitch.tv", "open.spotify.com", "web.whatsapp.com", "web.telegram.org",
        "discord.com", "mail.google.com", "docs.google.com", "drive.google.com", "calendar.google.com", "meet.google.com",
        "maps.google.com", "photos.google.com", "outlook.live.com", "outlook.office.com", "teams.microsoft.com", "figma.com", "canva.com",
    ];
    let host = site(url).to_ascii_lowercase();
    HOSTS.contains(&host.strip_prefix("m.").unwrap_or(&host))
}

/// Whether an address is part of signing in.
#[allow(dead_code)]
pub fn signs_in(url: &str) -> bool {
    const HOSTS: [&str; 8] = ["accounts", "account", "login", "signin", "auth", "sso", "id", "idp"];
    const STEPS: [&str; 19] = [
        "login", "log-in", "log_in", "signin", "sign-in", "sign_in", "signup", "sign-up", "register", "logout", "oauth", "oauth2", "authorize",
        "sso", "saml", "auth", "session", "sessions", "servicelogin",
    ];
    let host = site(url);
    let rest = url.split('#').next().unwrap_or("").to_ascii_lowercase();
    let rest = rest.split_once("://").map_or("", |x| x.1);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    host.contains('.') && HOSTS.contains(&host.split('.').next().unwrap_or(""))
        || path.split('/').skip(1).any(|p| {
            let p = p.split('.').next().unwrap_or(p);
            // An encyclopedia has an article about it.
            STEPS.contains(&p) && !path.contains("/wiki/") || p.ends_with("userlogin")
        })
        || query.split('&').any(|p| p.ends_with("userlogin"))
}

/// Whether an address is part of signing in, or may work only once. Such a page has to be asked
/// for once only, and by the engine that keeps cookies.
#[allow(dead_code)]
pub fn delicate(url: &str) -> bool {
    let rest = url.split('#').next().unwrap_or("").to_ascii_lowercase();
    let rest = rest.split_once("://").map_or("", |x| x.1);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    const KEYS: [&str; 15] = [
        "token", "access_token", "code", "ticket", "otp", "auth", "auth_token", "login_token", "magic", "nonce", "sig", "signature", "confirm", "verify", "key",
    ];
    signs_in(url)
        || path.split('/').skip(1).any(|p| ["verify", "confirm", "unsubscribe"].iter().any(|w| p.starts_with(w)))
        || query.split('&').any(|p| {
            let k = p.split('=').next().unwrap_or("");
            KEYS.contains(&k) || k.ends_with("token")
        })
}

/// The address without click-tracking parameters, or `None` when it has none.
pub fn strip_tracking(url: &str) -> Option<String> {
    const EXACT: [&str; 19] = [
        "gclid", "dclid", "gbraid", "wbraid", "gclsrc", "fbclid", "msclkid", "yclid", "twclid",
        "ttclid", "igshid", "mc_eid", "mc_cid", "_hsenc", "_hsmi", "vero_id", "oly_enc_id",
        "oly_anon_id", "mkt_tok",
    ];
    let (rest, frag) = match url.split_once('#') {
        Some((a, b)) => (a, Some(b)),
        None => (url, None),
    };
    let (base, query) = rest.split_once('?')?;
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| {
            let key = p.split('=').next().unwrap_or("");
            !(key.starts_with("utm_") || EXACT.contains(&key))
        })
        .collect();
    if kept.len() == query.split('&').count() {
        return None;
    }
    let mut out = base.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    Some(out)
}

fn compiled(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "filters"))
        .collect();
    v.sort();
    v
}

fn newest(dir: &Path) -> Option<PathBuf> {
    compiled(dir).pop()
}

pub fn is_stale(dir: &Path) -> bool {
    let age = newest(dir)
        .and_then(|p| fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| SystemTime::now().duration_since(t).ok());
    age.is_none_or(|a| a > MAX_AGE)
}

/// The helper process: download, compile, store, exit.
pub fn update(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut set = FilterSet::new(false);
    for (i, url) in LISTS.iter().enumerate() {
        let text = download(url, &dir.join(format!("list{i}.tmp"))).map_err(|e| format!("{url}: {e}"))?;
        // A captive portal or error page is not a filter list.
        if !text.starts_with("[Adblock") {
            return Err(format!("{url}: not a filter list"));
        }
        // WebKit wants the rules in a form of its own, which the window makes from the list.
        #[cfg(unix)]
        fs::write(dir.join(format!("list{i}.txt")), &text).map_err(|e| e.to_string())?;
        set.add_filter_list(text, ParseOptions::default());
    }
    let data = Engine::new_with_filter_set(set).serialize();
    let old = compiled(dir);
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let tmp = dir.join("compiled.tmp");
    fs::write(&tmp, data).map_err(|e| e.to_string())?;
    fs::rename(&tmp, dir.join(format!("{stamp:012}.filters"))).map_err(|e| e.to_string())?;
    // The one the browser is using now is locked; the next update removes it.
    for p in old {
        let _ = fs::remove_file(p);
    }
    Ok(())
}

#[cfg(windows)]
fn download(url: &str, tmp: &Path) -> Result<String, String> {
    unsafe { URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(tmp), 0, None) }.map_err(|e| e.to_string())?;
    let text = fs::read_to_string(tmp).map_err(|e| e.to_string());
    let _ = fs::remove_file(tmp);
    text
}

#[cfg(unix)]
fn download(url: &str, _: &Path) -> Result<String, String> {
    use press::net::{get, What};
    let (h, b) = get(url, What::Page, "", &std::sync::atomic::AtomicBool::new(false))?;
    String::from_utf8(if h.gz { press::compile::unpack(&b) } else { b }).map_err(|e| e.to_string())
}

#[cfg(windows)]
struct Mapped {
    ptr: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

#[cfg(unix)]
struct Mapped {
    ptr: *mut std::ffi::c_void,
    len: usize,
}

#[cfg(unix)]
extern "C" {
    fn mmap(at: *mut std::ffi::c_void, len: usize, prot: i32, flags: i32, fd: i32, from: i64) -> *mut std::ffi::c_void;
    fn munmap(at: *mut std::ffi::c_void, len: usize) -> i32;
}

// SAFETY: a read-only mapping has no thread affinity.
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}

#[cfg(unix)]
impl Mapped {
    fn open(path: &Path) -> Option<Self> {
        use std::os::fd::AsRawFd;
        let file = fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        // Read only (1), and private to this process (2). The mapping outlives the open file.
        let ptr = unsafe { mmap(std::ptr::null_mut(), len, 1, 2, file.as_raw_fd(), 0) };
        (ptr as isize != -1).then_some(Self { ptr, len })
    }
}

#[cfg(windows)]
impl Mapped {
    fn open(path: &Path) -> Option<Self> {
        let file = fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        unsafe {
            let map = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).ok()?;
            let ptr = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
            let _ = CloseHandle(map);
            (!ptr.Value.is_null()).then_some(Self { ptr, len })
        }
    }
}

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        #[cfg(windows)]
        let ptr = self.ptr.Value;
        #[cfg(unix)]
        let ptr = self.ptr;
        unsafe { std::slice::from_raw_parts(ptr.cast(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe {
            #[cfg(windows)]
            let _ = UnmapViewOfFile(self.ptr);
            #[cfg(unix)]
            munmap(self.ptr, self.len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_only_tracking() {
        assert_eq!(strip_tracking("https://a.com/?utm_source=x&id=1&fbclid=2#s").as_deref(), Some("https://a.com/?id=1#s"));
        assert_eq!(strip_tracking("https://a.com/p?gclid=1").as_deref(), Some("https://a.com/p"));
        assert_eq!(strip_tracking("https://a.com/?id=1&q=utm_x"), None);
        assert_eq!(strip_tracking("https://a.com/#?utm_source=x"), None);
    }

    #[test]
    fn site_key() {
        assert_eq!(site("https://www.a.com:80/x"), "a.com");
        assert_eq!(site("https://u:p@a.com/@b"), "a.com");
        assert_eq!(site(r"https://evil.com\@good.com/"), "evil.com");
        assert_eq!(site("http://[::1]:80/"), "[::1]");
        assert_eq!(site("about:blank"), "");
    }

    #[test]
    fn applications_are_known() {
        for u in ["https://www.youtube.com/", "https://m.youtube.com/watch?v=1", "https://YouTube.com", "https://docs.google.com/document/d/1"] {
            assert!(is_app(u), "{u}");
        }
        for u in ["https://www.google.com/search?q=youtube.com", "https://notyoutube.com/", "https://youtube.com.evil.net/", "https://support.discord.com/a", "https://evil.net/@youtube.com", ""] {
            assert!(!is_app(u), "{u}");
        }
    }

    #[test]
    fn families_and_delicate_addresses() {
        for (s, f) in [("a.com", "a.com"), ("shop.a.com", "a.com"), ("x.shop.a.co.uk", "a.co.uk"), ("a.co.uk", "a.co.uk"), ("localhost", "localhost"), ("192.168.1.1", "192.168.1.1"), ("en.wikipedia.org", "wikipedia.org"), ("bbc.de", "bbc.de")] {
            assert_eq!(family(s), f);
        }
        for u in ["https://accounts.google.com/x", "https://a.com/login", "https://a.com/users/sign_in?x=1", "https://a.com/x?code=1", "https://a.com/session.php", "https://a.com/w/index.php?title=Special:UserLogin", "https://a.com/x?reset_token=1"] {
            assert!(delicate(u), "{u}");
        }
        for u in ["https://a.com/", "https://en.wikipedia.org/wiki/Login", "https://a.com/search?q=login", "https://a.com/authors/x", "https://id/x"] {
            assert!(!delicate(u), "{u}");
        }
        assert!(delicate("https://a.com/unsubscribe/12") && !signs_in("https://a.com/unsubscribe/12"));
    }

    #[test]
    fn a_sheet_for_the_reading_engine() {
        let s = Shields::new();
        s.hidden.borrow_mut().insert("a.com".into(), vec!["#promo".into()]);
        assert_eq!(s.sheet("https://www.a.com/x", vec!["y".into()], vec![]), "#promo{display:none!important}\n");
        assert_eq!(s.sheet("https://b.com/", vec![], vec![]), "");
    }

    #[test]
    fn starter_blocks_ads_not_pages() {
        let s = Shields::new();
        assert!(s.blocks("https://stats.g.doubleclick.net/x.js", "https://news.com/", "script"));
        assert!(!s.blocks("https://news.com/app.js", "https://news.com/", "script"));
        s.allow.borrow_mut().insert("news.com".into());
        assert!(!s.active_for("https://www.news.com/a"));
        assert!(s.active_for("https://other.com/"));
    }
}

/// Against the real lists: `PANE_FILTERS=folder cargo test real_lists -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn real_lists() {
    let s = Shields::new();
    let t = std::time::Instant::now();
    assert!(s.load(Path::new(&std::env::var("PANE_FILTERS").unwrap())));
    println!("loaded in {:?}", t.elapsed());
    let page = "https://news.example/";
    for u in ["https://securepubads.g.doubleclick.net/tag/js/gpt.js", "https://cdn.taboola.com/libtrc/x/loader.js", "https://www.google-analytics.com/analytics.js"] {
        assert!(s.blocks(u, page, "script"), "{u}");
    }
    assert!(!s.blocks("https://code.jquery.com/jquery-3.7.1.min.js", page, "script"));
    for round in 1..=1 {
        let t = std::time::Instant::now();
        for i in 0..20 {
            s.blocks(&format!("https://cdn{i}.example.net/assets/app-{i}.js"), page, "script");
        }
        println!("round {round}: {:?} per request", t.elapsed() / 20);
    }
    println!("page css {:?} bytes", s.page_css(page).map(|c| c.len()));
    for p in ["http://127.0.0.1:8123/", "http://pane.test:8123/", "https://news.example/"] {
        println!("hides at {p}: {}", s.class_css(p, "[[\"ad-slot\"],[]]").is_some());
    }
    for c in ["adsbygoogle", "ad-banner", "banner-ad", "ad-slot", "ad_container", "sponsored-ad", "article"] {
        println!("{c}: {}", s.class_css(page, &format!("[[\"{c}\"],[]]")).is_some());
    }
}
