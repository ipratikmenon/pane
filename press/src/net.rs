//! Requests through WinHTTP, which is part of Windows: its TLS, proxy settings and HTTP/2, at no
//! cost to the program. Nothing is stored: no cookies, no cache, and sites are told at most the
//! origin of the page that asked.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

use crate::url;

/// The commonest one there is, so that it tells nothing.
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
const MAX: usize = 48 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Page,
    Css,
    Image,
}

impl What {
    /// As ad filters call them.
    pub fn name(self) -> &'static str {
        match self {
            What::Page => "document",
            What::Css => "stylesheet",
            What::Image => "image",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Head {
    pub status: u32,
    /// After redirects.
    pub url: String,
    pub ctype: String,
    pub gz: bool,
}

struct H(*mut c_void);
unsafe impl Send for H {}
unsafe impl Sync for H {}
impl Drop for H {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn session() -> &'static H {
    static S: OnceLock<H> = OnceLock::new();
    S.get_or_init(|| unsafe {
        let h = WinHttpOpen(&HSTRING::from(AGENT), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        let _ = WinHttpSetOption(Some(h), WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, Some(&WINHTTP_PROTOCOL_FLAG_HTTP2.to_le_bytes()));
        let _ = WinHttpSetTimeouts(h, 8000, 8000, 10000, 15000);
        H(h)
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn header(r: &H, what: u32) -> String {
    let mut b = [0u16; 512];
    let mut n = (b.len() * 2) as u32;
    let ok = unsafe { WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some(b.as_mut_ptr().cast()), &mut n, std::ptr::null_mut()) };
    if ok.is_ok() { String::from_utf16_lossy(&b[..n as usize / 2]) } else { String::new() }
}

fn learn_from(r: &H) {
    let mut b = [0u16; 256];
    let mut n = (b.len() * 2) as u32;
    let ok = unsafe { WinHttpQueryHeaders(r.0, WINHTTP_QUERY_CUSTOM, w!("Strict-Transport-Security"), Some(b.as_mut_ptr().cast()), &mut n, std::ptr::null_mut()) };
    // After a redirect the header is that of another site.
    let mut a = vec![0u16; 4096];
    let mut m = (a.len() * 2) as u32;
    let at = unsafe { WinHttpQueryOption(r.0, WINHTTP_OPTION_URL, Some(a.as_mut_ptr().cast()), &mut m) };
    let at = if at.is_ok() { String::from_utf16_lossy(&a[..m as usize / 2]) } else { String::new() };
    if ok.is_ok() && at.starts_with("https:") {
        learn(url::host(&at), &String::from_utf16_lossy(&b[..n as usize / 2]));
    }
}

/// Parts of an encrypted page have to be encrypted too: a style sheet that is not is refused, and a
/// picture is asked for the safe way instead. Gives the address to use when it is another one.
fn secure_part(u: &str, what: What, page: &str) -> Result<Option<String>, String> {
    let is = |a: &str, s: &str| a.get(..s.len()).is_some_and(|x| x.eq_ignore_ascii_case(s));
    if what == What::Page || !is(page, "https:") || !is(u, "http:") {
        return Ok(None);
    }
    if what == What::Css { Err("blocked".into()) } else { Ok(Some(format!("https:{}", &u[5..]))) }
}

/// Sites that asked to be reached the safe way only (HSTS), for as long as this process runs.
static STRICT: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn strict(host: &str) -> bool {
    let s = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    s.iter().any(|h| match h.strip_prefix('.') {
        Some(h) => host.strip_suffix(h).is_some_and(|r| r.is_empty() || r.ends_with('.')),
        None => h == host,
    })
}

/// Reads what a site says about that: `max-age=N; includeSubDomains`.
fn learn(host: &str, said: &str) {
    let said = said.to_ascii_lowercase();
    let Some(age) = said.split(';').find_map(|p| p.trim().strip_prefix("max-age=")?.trim_matches('"').parse::<u64>().ok()) else { return };
    let mut s = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    s.retain(|h| h.trim_start_matches('.') != host);
    if age > 0 && s.len() < 1000 {
        s.push(if said.contains("includesubdomains") { format!(".{host}") } else { host.into() });
    }
}

/// The safe address for an unsafe one, if its site may have one: not on one's own computer or network,
/// and not on a port of its own.
fn safer(u: &str) -> Option<String> {
    let (host, port, _, tls) = url::target(u)?;
    let last = host.rsplit('.').next().unwrap_or("");
    let own = ["localhost", "local", "internal", "lan", "home", "arpa", "corp", "intranet", "test"].contains(&last);
    if tls || port != 80 || own || !host.contains('.') || last.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(format!("https:{}", url::plain(u).split_once(':')?.1.replacen(":80/", "/", 1)))
}

/// Fetches an address and hands over its bytes as they come. `each` returns false to stop. A page is
/// asked for the safe way first, even when its address does not say so.
pub fn fetch(u: &str, what: What, page: &str, stop: &AtomicBool, each: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, String> {
    let Some(s) = safer(u) else { return fetch_as(u, what, page, stop, false, each) };
    if strict(url::host(&s)) {
        return fetch_as(&s, what, page, stop, false, each);
    }
    if what != What::Page {
        return fetch_as(u, what, page, stop, false, each);
    }
    let mut good = false;
    let r = fetch_as(&s, what, page, stop, true, &mut |h, b| {
        good |= h.status < 300;
        good && each(h, b)
    });
    match r {
        Ok(h) if h.status < 300 => Ok(h),
        r if good || stop.load(Ordering::Relaxed) => r,
        _ => fetch_as(u, what, page, stop, false, each),
    }
}

/// `quick`: does not wait long for a site that may not be there.
fn fetch_as(u: &str, what: What, page: &str, stop: &AtomicBool, quick: bool, each: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, String> {
    if let Some(d) = u.strip_prefix("data:") {
        let (kind, body) = d.split_once(',').ok_or("bad data address")?;
        let raw = percent(body.split('#').next().unwrap_or(""));
        let bytes = if kind.ends_with(";base64") { base64(&raw) } else { raw };
        let h = Head { status: 200, url: String::new(), ctype: kind.into(), gz: false };
        each(&h, &bytes);
        return Ok(h);
    }
    if let Some(p) = u.strip_prefix("file:///") {
        // Only a local page may read local files.
        if what != What::Page && !page.starts_with("file:") {
            return Err("blocked".into());
        }
        let p = String::from_utf8_lossy(&percent(p.split(['?', '#']).next().unwrap_or(p))).into_owned();
        let b = std::fs::read(&p).map_err(|e| e.to_string())?;
        let ctype = if p.ends_with(".txt") { "text/plain" } else { "text/html" };
        let h = Head { status: 200, url: u.into(), ctype: ctype.into(), gz: false };
        each(&h, &b);
        return Ok(h);
    }
    let safer = secure_part(u, what, page)?;
    let u = safer.as_deref().unwrap_or(u);
    let (host, port, path, tls) = url::target(u).ok_or("not a web address")?;
    let why = |e: windows::core::Error| match e.code().0 as u32 & 0xFFFF {
        12002 => "the site does not answer".to_string(),
        12007 => "there is no such site".to_string(),
        12029 | 12030 => "the site cannot be reached".to_string(),
        12175 | 12037 | 12038 | 12044 | 12045 | 12057 | 12157 | 12169 | 12170 | 12179 => "the connection to the site is not secure".to_string(),
        _ => e.message(),
    };
    unsafe {
        let c = H(WinHttpConnect(session().0, &HSTRING::from(host), port, 0));
        let flags = if tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = H(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if r.0.is_null() {
            return Err(why(windows::core::Error::from_thread()));
        }
        let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_COOKIES.to_le_bytes()));
        if quick {
            let _ = WinHttpSetTimeouts(r.0, 3000, 3000, 5000, 10000);
        }
        // Whether a certificate was taken back is not asked: that costs about a second on the first
        // visit to each site, and nothing of the user's is ever sent from here.
        let accept = match what {
            What::Page => "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8",
            What::Css => "text/css,*/*;q=0.1",
            What::Image => "image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5",
        };
        let mut head = format!("Accept: {accept}\r\nAccept-Language: en-US,en;q=0.9\r\nAccept-Encoding: gzip\r\nDNT: 1\r\nSec-GPC: 1\r\n");
        if what != What::Page && page.starts_with("http") {
            head.push_str(&format!("Referer: {}/\r\n", url::origin(page)));
        }
        WinHttpSendRequest(r.0, Some(&wide(&head)), None, 0, 0, 0).map_err(why)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(why)?;
        let mut h = Head { ctype: header(&r, WINHTTP_QUERY_CONTENT_TYPE), gz: header(&r, WINHTTP_QUERY_CONTENT_ENCODING).contains("gzip"), ..Default::default() };
        h.status = header(&r, WINHTTP_QUERY_STATUS_CODE).parse().unwrap_or(0);
        if tls {
            learn_from(&r);
        }
        let mut b = vec![0u16; 4096];
        let mut n = (b.len() * 2) as u32;
        h.url = match WinHttpQueryOption(r.0, WINHTTP_OPTION_URL, Some(b.as_mut_ptr().cast()), &mut n) {
            Ok(()) => String::from_utf16_lossy(&b[..n as usize / 2]).trim_end_matches('\0').to_string(),
            Err(_) => u.to_string(),
        };
        let mut buf = vec![0u8; 32 << 10];
        let mut total = 0;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            let mut n = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).map_err(why)?;
            total += n as usize;
            if n == 0 || !each(&h, &buf[..n as usize]) || total > MAX {
                return Ok(h);
            }
        }
    }
}

/// All of it at once.
pub fn get(u: &str, what: What, page: &str, stop: &AtomicBool) -> Result<(Head, Vec<u8>), String> {
    let mut v = Vec::new();
    let h = fetch(u, what, page, stop, &mut |_, b| {
        v.extend_from_slice(b);
        true
    })?;
    if h.status >= 400 {
        return Err(format!("status {}", h.status));
    }
    if h.gz && what == What::Image {
        v = crate::compile::unpack(&v);
    }
    Ok((h, v))
}

fn percent(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
            (b'%', Some(a), Some(c)) => {
                o.push((a * 16 + c) as u8);
                i += 3;
            }
            _ => {
                o.push(b[i]);
                i += 1;
            }
        }
    }
    o
}

fn base64(s: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            o.push((acc >> n) as u8);
        }
    }
    o
}

// ---- workers ----

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Line {
    jobs: VecDeque<Job>,
    threads: usize,
    idle: usize,
}

static LINE: Mutex<Line> = Mutex::new(Line { jobs: VecDeque::new(), threads: 0, idle: 0 });
static BELL: Condvar = Condvar::new();

/// Runs a job on one of a few threads. They leave when there has been nothing to do for a while.
pub fn spawn(first: bool, job: impl FnOnce() + Send + 'static) {
    let mut l = LINE.lock().unwrap_or_else(|e| e.into_inner());
    if first { l.jobs.push_front(Box::new(job)) } else { l.jobs.push_back(Box::new(job)) }
    if l.idle >= l.jobs.len() || l.threads >= 8 {
        BELL.notify_one();
        return;
    }
    l.threads += 1;
    drop(l);
    let made = std::thread::Builder::new().stack_size(2 << 20).spawn(|| {
        unsafe {
            use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut l = LINE.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(j) = l.jobs.pop_front() {
                drop(l);
                j();
                l = LINE.lock().unwrap_or_else(|e| e.into_inner());
                continue;
            }
            l.idle += 1;
            let (g, t) = BELL.wait_timeout(l, Duration::from_secs(2)).unwrap_or_else(|e| e.into_inner());
            l = g;
            l.idle -= 1;
            if t.timed_out() && l.jobs.is_empty() {
                l.threads -= 1;
                break;
            }
        }
        drop(l);
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    });
    if made.is_err() {
        LINE.lock().unwrap_or_else(|e| e.into_inner()).threads -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_encrypted_page_gets_encrypted_parts() {
        assert!(secure_part("http://a.com/s.css", What::Css, "https://a.com/").is_err());
        assert_eq!(secure_part("HTTP://a.com/p.png", What::Image, "https://a.com/"), Ok(Some("https://a.com/p.png".into())));
        for (u, w, p) in [("http://a.com/p.png", What::Image, "http://a.com/"), ("https://a.com/s.css", What::Css, "https://a.com/"), ("http://b.com/", What::Page, "https://a.com/")] {
            assert_eq!(secure_part(u, w, p), Ok(None));
        }
    }

    #[test]
    fn the_safe_way_first() {
        assert_eq!(safer("http://a.com/x?y").as_deref(), Some("https://a.com/x?y"));
        assert_eq!(safer("http://A.com:80/x").as_deref(), Some("https://a.com/x"));
        for u in ["https://a.com/", "http://a.com:8080/", "http://localhost/", "http://a.localhost/", "http://nas/", "http://nas.lan/", "http://192.168.0.1/", "http://[::1]/"] {
            assert_eq!(safer(u), None, "{u}");
        }
        learn("strict.example", "max-age=31536000");
        learn("wide.example", "includeSubDomains; max-age=\"100\"");
        assert!(strict("strict.example") && !strict("a.strict.example"));
        assert!(strict("wide.example") && strict("a.wide.example") && !strict("notwide.example"));
        learn("wide.example", "max-age=0");
        assert!(!strict("wide.example"));
    }

    #[test]
    fn data_addresses() {
        let stop = AtomicBool::new(false);
        assert_eq!(get("data:image/png;base64,aGk+Pw==", What::Image, "", &stop).unwrap().1, b"hi>?");
        assert_eq!(get("data:image/svg+xml,%3Csvg a='b'/%3E", What::Image, "", &stop).unwrap().1, b"<svg a='b'/>");
        assert!(get("file:///C:/Windows/win.ini", What::Image, "https://a.com", &stop).is_err());
    }
}
