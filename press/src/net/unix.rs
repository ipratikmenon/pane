//! Requests in HTTP/1.1 over the sockets of the system. Encryption is rustls; which certificates are
//! good is up to the system, and one that is not ends the request: there is no way around it.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection};
use rustls_platform_verifier::BuilderVerifierExt;

use super::{learn, safer, strict, Ask, Head, AGENT, MAX};
use crate::url;

const SLOW: &str = "the site does not answer";
const NOBODY: &str = "there is no such site";
const AWAY: &str = "the site cannot be reached";
const UNSAFE: &str = "the connection to the site is not secure";
const BROKEN: &str = "the connection to the site broke off";
const ODD: &str = "the site gave an answer that makes no sense";

/// What is handed on at once, as long as more keeps coming.
const PIECE: usize = 32 << 10;
/// How often a wait looks whether it was called off.
const TICK: Duration = Duration::from_millis(100);

pub fn begin() {
    crate::mem::few_heaps();
}

/// A worker leaves. With the last one the page is done: few connections are worth their memory then.
pub fn end(last: bool) {
    if last {
        let mut idle = idle();
        let n = idle.len().saturating_sub(2);
        idle.drain(..n);
    }
}

// The ciphers are those of `ring`, which is small. It is marked as old only because it does not
// guard against computers that do not exist yet.
#[allow(deprecated)]
fn config() -> Option<Arc<ClientConfig>> {
    static C: OnceLock<Option<Arc<ClientConfig>>> = OnceLock::new();
    C.get_or_init(|| {
        let mut c = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .ok()?
            .with_platform_verifier()
            .ok()?
            .with_no_client_auth();
        c.alpn_protocols = vec![b"http/1.1".to_vec()];
        c.resumption = rustls::client::Resumption::in_memory_sessions(32);
        Some(Arc::new(c))
    })
    .clone()
}

/// A connection to a site, and what it has said that was not read yet.
struct Conn {
    tcp: TcpStream,
    tls: Option<Box<ClientConnection>>,
    to: (String, u16, bool),
    buf: Vec<u8>,
    at: usize,
    ended: bool,
    used: Instant,
}

static IDLE: Mutex<Vec<Conn>> = Mutex::new(Vec::new());

fn idle() -> std::sync::MutexGuard<'static, Vec<Conn>> {
    let mut v = IDLE.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|c| c.used.elapsed() < Duration::from_secs(60));
    v
}

/// How long to wait for a connection, and for the next bytes.
#[derive(Clone, Copy)]
struct Patience {
    connect: Duration,
    answer: Duration,
}

/// Something between here and the site.
struct Proxy {
    socks: bool,
    host: String,
    port: u16,
}

/// What the environment says, and on a Mac the settings of the system.
fn proxy(host: &str, tls: bool) -> Option<Proxy> {
    let own = host == "localhost" || host.ends_with(".localhost") || host.starts_with("127.") || host == "[::1]";
    if own {
        return None;
    }
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let all = || var("all_proxy").or_else(|| var("ALL_PROXY"));
    let Some(p) = if tls { var("https_proxy").or_else(|| var("HTTPS_PROXY")) } else { var("http_proxy") }.or_else(all) else {
        #[cfg(target_os = "macos")]
        return settings::proxy(host, tls);
        #[cfg(not(target_os = "macos"))]
        return None;
    };
    let not = var("no_proxy").or_else(|| var("NO_PROXY")).unwrap_or_default();
    if not.split(',').any(|n| excepted(host, n)) {
        return None;
    }
    let (kind, rest) = p.split_once("://").unwrap_or(("http", &p));
    // A kind that is not known here leads nowhere: going around a proxy would tell the network what
    // it was set up to hide.
    let to = if ["http", "socks5", "socks5h"].contains(&kind) { url::target(&format!("http://{rest}")) } else { None };
    let (host, port, _, _) = to.unwrap_or(("invalid".into(), 80, String::new(), false));
    Some(Proxy { socks: kind != "http", host, port })
}

/// Whether a site is one of those that need no proxy: `a.com`, `.a.com`, `*.a.com` or `*`.
fn excepted(host: &str, n: &str) -> bool {
    let n = n.trim().to_ascii_lowercase();
    let n = n.trim_start_matches("*.").trim_start_matches('.');
    n == "*" || !n.is_empty() && (host == n || host.strip_suffix(n).is_some_and(|r| r.ends_with('.')))
}

/// The network settings of the Mac.
#[cfg(target_os = "macos")]
mod settings {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;

    #[link(name = "CFNetwork", kind = "framework")]
    extern "C" {
        fn CFNetworkCopySystemProxySettings() -> CFDictionaryRef;
    }

    pub fn proxy(host: &str, tls: bool) -> Option<super::Proxy> {
        let d: CFDictionary<CFString, CFType> = unsafe {
            let d = CFNetworkCopySystemProxySettings();
            if d.is_null() {
                return None;
            }
            CFDictionary::wrap_under_create_rule(d)
        };
        let get = |k: String| d.find(&CFString::from(&k[..])).map(|v| v.clone());
        let num = |k: String| get(k)?.downcast::<CFNumber>()?.to_i64();
        let on = |k: &str| num(format!("{k}Enable")) == Some(1);
        let kind = [if tls { "HTTPS" } else { "HTTP" }, "SOCKS"].into_iter().find(|k| on(k))?;
        if let Some(l) = get("ExceptionsList".into()).and_then(|l| l.downcast::<CFArray>()) {
            for i in l.iter() {
                let n = unsafe { CFType::wrap_under_get_rule(*i) };
                if n.downcast::<CFString>().is_some_and(|n| super::excepted(host, &n.to_string())) {
                    return None;
                }
            }
        }
        let to = get(format!("{kind}Proxy"))?.downcast::<CFString>()?.to_string();
        let port = num(format!("{kind}Port")).and_then(|p| u16::try_from(p).ok()).unwrap_or(if kind == "SOCKS" { 1080 } else { 8080 });
        Some(super::Proxy { socks: kind == "SOCKS", host: to, port })
    }
}

fn dial(host: &str, port: u16, wait: Duration, stop: &AtomicBool) -> Result<TcpStream, String> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let all: Vec<_> = (bare, port).to_socket_addrs().map_err(|_| NOBODY)?.take(6).collect();
    let end = Instant::now() + wait;
    let mut why = NOBODY;
    for (i, a) in all.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // An address that does not answer leaves time for the next: many networks promise IPv6
        // and do not have it.
        let t = if i + 1 < all.len() { left / 3 } else { left };
        match TcpStream::connect_timeout(a, t.max(Duration::from_millis(1))) {
            Ok(c) => {
                let _ = c.set_nodelay(true);
                let _ = c.set_write_timeout(Some(Duration::from_secs(10)));
                return Ok(c);
            }
            Err(e) => why = if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) { SLOW } else { AWAY },
        }
    }
    Err(why.into())
}

impl Conn {
    fn open(host: &str, port: u16, tls: bool, p: Patience, stop: &AtomicBool) -> Result<Self, String> {
        let by = proxy(host, tls);
        let tcp = match &by {
            Some(b) => dial(&b.host, b.port, p.connect, stop)?,
            None => dial(host, port, p.connect, stop)?,
        };
        let mut c = Conn { tcp, tls: None, to: (host.into(), port, tls), buf: Vec::new(), at: 0, ended: false, used: Instant::now() };
        if by.as_ref().is_some_and(|b| b.socks) {
            c.socks(host, port, p, stop)?;
        }
        if !tls {
            return Ok(c);
        }
        if by.is_some_and(|b| !b.socks) {
            c.send(format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n").as_bytes(), p, stop)?;
            let end = c.head(p, stop)?;
            let ok = c.buf[c.at..end].split(|b| *b == b' ').nth(1).is_some_and(|s| s.starts_with(b"2"));
            // Nothing may stand between the proxy's answer and the first bytes of the site.
            if !ok || end != c.buf.len() {
                return Err(AWAY.into());
            }
            c.at = end;
        }
        let name = ServerName::try_from(host.trim_start_matches('[').trim_end_matches(']').to_string()).map_err(|_| UNSAFE)?;
        let t = ClientConnection::new(config().ok_or(UNSAFE)?, name).map_err(|_| UNSAFE)?;
        c.tls = Some(Box::new(t));
        // Done here, so that a bad certificate shows before anything is asked.
        c.settle(p, stop)?;
        Ok(c)
    }

    /// Asks a SOCKS proxy to go on to the site, which it also looks up: no names are asked here.
    fn socks(&mut self, host: &str, port: u16, p: Patience, stop: &AtomicBool) -> Result<(), String> {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let mut ask = vec![5, 1, 0, 3, u8::try_from(bare.len()).map_err(|_| NOBODY)?];
        ask.extend_from_slice(bare.as_bytes());
        ask.extend_from_slice(&port.to_be_bytes());
        let need = |me: &mut Self, n: usize| {
            while me.buf.len() - me.at < n {
                if me.ended {
                    return Err(BROKEN.to_string());
                }
                me.wait(p, stop)?;
            }
            Ok(me.buf[me.at..me.at + n].to_vec())
        };
        self.send(&[5, 1, 0], p, stop)?;
        if need(self, 2)? != [5, 0] {
            return Err(AWAY.into());
        }
        self.at += 2;
        self.send(&ask, p, stop)?;
        let r = need(self, 5)?;
        if r[1] != 0 {
            return Err(AWAY.into());
        }
        let n = match r[3] {
            1 => 10,
            4 => 22,
            3 => 7 + r[4] as usize,
            _ => return Err(AWAY.into()),
        };
        need(self, n)?;
        self.at += n;
        Ok(())
    }

    /// Sends what is waiting to be sent, and finishes the greeting of an encrypted connection.
    fn settle(&mut self, p: Patience, stop: &AtomicBool) -> Result<(), String> {
        loop {
            let Some(t) = &mut self.tls else { return Ok(()) };
            if t.wants_write() {
                t.write_tls(&mut self.tcp).map_err(|_| BROKEN)?;
            } else if t.is_handshaking() {
                if self.ended {
                    return Err(BROKEN.into());
                }
                self.wait(p, stop)?;
            } else {
                return Ok(());
            }
        }
    }

    fn send(&mut self, b: &[u8], p: Patience, stop: &AtomicBool) -> Result<(), String> {
        match &mut self.tls {
            Some(t) => t.writer().write_all(b).map_err(|_| BROKEN)?,
            None => self.tcp.write_all(b).map_err(|_| BROKEN)?,
        }
        self.settle(p, stop)
    }

    /// Reads once. False when nothing came in that time.
    fn more(&mut self, wait: Duration) -> Result<bool, String> {
        if self.at > 0 {
            self.buf.drain(..self.at);
            self.at = 0;
        }
        let _ = self.tcp.set_read_timeout(Some(wait));
        let had = self.buf.len();
        let n = match &mut self.tls {
            None => {
                self.buf.resize(had + (16 << 10), 0);
                let r = self.tcp.read(&mut self.buf[had..]);
                self.buf.truncate(had + *r.as_ref().unwrap_or(&0));
                r
            }
            Some(t) => t.read_tls(&mut self.tcp),
        };
        match n {
            Ok(0) => self.ended = true,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => return Ok(false),
            Err(_) => return Err(BROKEN.into()),
        }
        if let Some(t) = &mut self.tls {
            let state = match t.process_new_packets() {
                Ok(s) => s,
                Err(_) => {
                    // The site is told why, as the protocol wants it.
                    let _ = t.write_tls(&mut self.tcp);
                    return Err(UNSAFE.into());
                }
            };
            let n = state.plaintext_bytes_to_read();
            self.buf.resize(had + n, 0);
            t.reader().read_exact(&mut self.buf[had..]).map_err(|_| BROKEN)?;
            if t.wants_write() {
                let _ = t.write_tls(&mut self.tcp);
            }
        }
        Ok(true)
    }

    /// Reads once, however long it takes the site, within limits.
    fn wait(&mut self, p: Patience, stop: &AtomicBool) -> Result<(), String> {
        let end = Instant::now() + p.answer;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            if self.more(TICK)? {
                return Ok(());
            }
            if Instant::now() > end {
                return Err(SLOW.into());
            }
        }
    }

    /// Waits for the whole head of an answer and gives where it ends in `buf`.
    fn head(&mut self, p: Patience, stop: &AtomicBool) -> Result<usize, String> {
        loop {
            let b = &self.buf[self.at..];
            if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).or_else(|| b.windows(2).position(|w| w == b"\n\n").map(|i| i + 2)) {
                return Ok(self.at + i);
            }
            if b.len() > 256 << 10 {
                return Err(ODD.into());
            }
            if self.ended {
                return Err(BROKEN.into());
            }
            self.wait(p, stop)?;
        }
    }

    /// Whether the site has hung up in the meantime.
    fn alive(&self) -> bool {
        let mut b = [0u8; 1];
        let _ = self.tcp.set_nonblocking(true);
        let r = self.tcp.peek(&mut b);
        let _ = self.tcp.set_nonblocking(false);
        match r {
            Ok(n) => n > 0 && self.tls.is_some(),
            Err(e) => e.kind() == ErrorKind::WouldBlock,
        }
    }
}

/// What is left of the body of an answer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Body {
    /// So many bytes.
    Len(u64),
    /// All there is until the connection ends.
    Rest,
    /// In pieces: the size of the next one comes first.
    Size,
    Piece(u64),
    /// The end of the line behind a piece.
    Gap,
    /// Lines behind the last piece, up to an empty one.
    Tail,
}

impl Body {
    /// Moves what is here into `out`. True when that was the end.
    fn take(&mut self, buf: &[u8], at: &mut usize, ended: bool, out: &mut Vec<u8>) -> Result<bool, String> {
        loop {
            let b = &buf[*at..];
            let room = PIECE.saturating_sub(out.len());
            match *self {
                Body::Len(0) => return Ok(true),
                Body::Len(n) | Body::Piece(n) => {
                    let m = n.min(b.len().min(room) as u64) as usize;
                    out.extend_from_slice(&b[..m]);
                    *at += m;
                    let left = n - m as u64;
                    *self = match *self {
                        Body::Len(_) => Body::Len(left),
                        _ if left == 0 => Body::Gap,
                        _ => Body::Piece(left),
                    };
                    if left > 0 {
                        return if ended && *at == buf.len() { Err(BROKEN.into()) } else { Ok(false) };
                    }
                }
                Body::Rest => {
                    let m = b.len().min(room);
                    out.extend_from_slice(&b[..m]);
                    *at += m;
                    return Ok(ended && *at == buf.len());
                }
                Body::Size | Body::Gap | Body::Tail => {
                    let Some(n) = b.iter().position(|c| *c == b'\n') else {
                        return if ended || b.len() > 8192 { Err(BROKEN.into()) } else { Ok(false) };
                    };
                    let line = std::str::from_utf8(&b[..n]).map_err(|_| ODD)?.trim_end_matches('\r');
                    *at += n + 1;
                    *self = match *self {
                        Body::Size => {
                            let s = line.split(';').next().unwrap_or("").trim();
                            if s.is_empty() || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
                                return Err(ODD.into());
                            }
                            match u64::from_str_radix(s, 16).map_err(|_| ODD)? {
                                0 => Body::Tail,
                                n => Body::Piece(n),
                            }
                        }
                        Body::Gap if line.is_empty() => Body::Size,
                        Body::Gap => return Err(ODD.into()),
                        _ if line.is_empty() => return Ok(true),
                        _ => Body::Tail,
                    };
                }
            }
        }
    }
}

/// The parts of an answer's head that matter here.
#[derive(Default)]
struct Said {
    status: u32,
    ctype: String,
    gz: bool,
    to: Option<String>,
    strict: Option<String>,
    keep: bool,
    pieces: bool,
    coded: bool,
    len: Option<u64>,
}

fn read_head(b: &[u8]) -> Result<Said, String> {
    let mut room = vec![httparse::EMPTY_HEADER; 256];
    let mut r = httparse::Response::new(&mut room);
    let mut p = httparse::ParserConfig::default();
    p.allow_obsolete_multiline_headers_in_responses(true);
    p.ignore_invalid_headers_in_responses(true);
    p.parse_response(&mut r, b).map_err(|_| ODD)?;
    let mut s = Said { status: r.code.unwrap_or(0) as u32, keep: r.version == Some(1), ..Default::default() };
    for h in r.headers.iter() {
        let v = String::from_utf8_lossy(h.value).trim().to_string();
        let low = v.to_ascii_lowercase();
        match &h.name.to_ascii_lowercase()[..] {
            "content-type" if s.ctype.is_empty() => s.ctype = v,
            "content-encoding" => s.gz |= low.contains("gzip"),
            "location" if s.to.is_none() => s.to = Some(v),
            "strict-transport-security" if s.strict.is_none() => s.strict = Some(v),
            "connection" => s.keep = !low.contains("close") && (s.keep || low.contains("keep-alive")),
            "transfer-encoding" => {
                s.coded = true;
                s.pieces = low.rsplit(',').next().is_some_and(|l| l.trim() == "chunked");
            }
            "content-length" => {
                let n = v.parse().map_err(|_| ODD)?;
                if s.len.is_some_and(|l| l != n) {
                    return Err(ODD.into());
                }
                s.len = Some(n);
            }
            _ => {}
        }
    }
    Ok(s)
}

/// Sends a request and waits for the head of the answer, on an old connection if there is one.
fn ask(host: &str, port: u16, path: &str, tls: bool, lines: &str, p: Patience, stop: &AtomicBool) -> Result<(Conn, Said), String> {
    let own = if port == if tls { 443 } else { 80 } { host.to_string() } else { format!("{host}:{port}") };
    // Without encryption a proxy wants the whole address.
    let to = if !tls && proxy(host, tls).is_some_and(|b| !b.socks) { format!("http://{own}{path}") } else { path.to_string() };
    let text = format!("GET {to} HTTP/1.1\r\nHost: {own}\r\nConnection: keep-alive\r\nUser-Agent: {AGENT}\r\n{lines}\r\n");
    loop {
        let old = {
            let mut v = idle();
            let i = v.iter().rposition(|c| c.to.0 == host && c.to.1 == port && c.to.2 == tls);
            i.map(|i| v.remove(i))
        };
        let was = old.is_some();
        let mut c = match old {
            Some(c) if c.alive() => c,
            Some(_) => continue,
            None => Conn::open(host, port, tls, p, stop)?,
        };
        let r = c.send(text.as_bytes(), p, stop).and_then(|()| c.head(p, stop));
        let end = match r {
            Ok(n) => n,
            // The site hung up just as it was asked again: that is no answer yet.
            Err(e) if was && e == BROKEN && c.buf.len() == c.at => continue,
            Err(e) => return Err(e),
        };
        let mut end = end;
        loop {
            let s = read_head(&c.buf[c.at..end])?;
            c.at = end;
            // `Early hints` and the like come before the answer.
            if !(100..200).contains(&s.status) {
                return Ok((c, s));
            }
            end = c.head(p, stop)?;
        }
    }
}

pub fn request(a: Ask, stop: &AtomicBool, each: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, String> {
    let Ask { mut host, mut port, mut path, mut tls, head, quick } = a;
    let p = if quick { Patience { connect: Duration::from_secs(3), answer: Duration::from_secs(10) } } else { Patience { connect: Duration::from_secs(8), answer: Duration::from_secs(15) } };
    for _ in 0..=10 {
        let (mut c, s) = ask(&host, port, &path, tls, &head, p, stop)?;
        if let (true, Some(said)) = (tls, &s.strict) {
            learn(&host, said);
        }
        let own = if port == if tls { 443 } else { 80 } { host.clone() } else { format!("{host}:{port}") };
        let here = format!("http{}://{own}{path}", if tls { "s" } else { "" });
        let mut body = if matches!(s.status, 204 | 304) {
            Body::Len(0)
        } else if s.pieces {
            Body::Size
        } else if let (false, Some(n)) = (s.coded, s.len) {
            Body::Len(n)
        } else {
            Body::Rest
        };
        let keep = s.keep && body != Body::Rest;
        let next = s.to.as_ref().filter(|_| matches!(s.status, 301 | 302 | 303 | 307 | 308)).map(|to| url::join(&here, to)).and_then(|to| {
            // From a safe address it never goes on to an unsafe one, and never to one that is no
            // web address: then the answer stays what it is.
            let up = safer(&to).filter(|u| tls || strict(url::host(u)));
            url::target(up.as_deref().unwrap_or(&to)).filter(|t| t.3 || !tls)
        });
        let mut out = Vec::with_capacity(PIECE);
        if let Some(t) = next {
            // The connection is likely wanted again at once, if it costs little to read it empty.
            while keep && c.buf.len() - c.at < 64 << 10 {
                out.clear();
                match body.take(&c.buf, &mut c.at, c.ended, &mut out) {
                    Ok(true) => {
                        c.used = Instant::now();
                        idle().push(c);
                        break;
                    }
                    Ok(false) if out.is_empty() && c.wait(Patience { answer: Duration::from_millis(300), ..p }, stop).is_ok() => {}
                    Ok(false) if !out.is_empty() => {}
                    _ => break,
                }
            }
            (host, port, path, tls) = t;
            continue;
        }
        let h = Head { status: s.status, url: here, ctype: s.ctype, gz: s.gz };
        let mut total = 0;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            let done = body.take(&c.buf, &mut c.at, c.ended, &mut out)?;
            if !done && out.is_empty() {
                c.wait(p, stop)?;
                continue;
            }
            // Handed on in large pieces while more keeps coming, and at once when it does not.
            if !done && out.len() < PIECE && !c.ended && c.more(Duration::from_millis(20))? {
                continue;
            }
            total += out.len();
            let on = out.is_empty() || each(&h, &out);
            out.clear();
            if done {
                if keep && c.at == c.buf.len() {
                    c.buf = Vec::new();
                    c.at = 0;
                    c.used = Instant::now();
                    let mut v = idle();
                    if v.len() >= 12 {
                        v.remove(0);
                    }
                    v.push(c);
                }
                return Ok(h);
            }
            if !on || total > MAX {
                return Ok(h);
            }
        }
    }
    Err("the site sends one around in circles".into())
}

#[cfg(test)]
mod tests {
    use super::super::{fetch, get, What};
    use super::*;
    use std::net::TcpListener;

    /// A site on this computer that gives these answers, one for each request. Tells what it was asked.
    fn site(answers: Vec<Vec<&'static str>>) -> (String, std::sync::mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut answers = answers.into_iter().peekable();
            while answers.peek().is_some() {
                let Ok((mut c, _)) = l.accept() else { return };
                loop {
                    let mut b = Vec::new();
                    let mut one = [0];
                    while !b.ends_with(b"\r\n\r\n") {
                        if c.read(&mut one).unwrap_or(0) == 0 {
                            break;
                        }
                        b.push(one[0]);
                    }
                    if b.is_empty() {
                        break;
                    }
                    let _ = tx.send(String::from_utf8_lossy(&b).into_owned());
                    let Some(a) = answers.next() else { return };
                    let close = a[0].contains("Connection: close");
                    for part in a {
                        let _ = c.write_all(part.as_bytes());
                        std::thread::sleep(Duration::from_millis(40));
                    }
                    if close || answers.peek().is_none() {
                        break;
                    }
                }
            }
        });
        (at, rx)
    }

    #[test]
    fn answers_in_every_form() {
        let stop = AtomicBool::new(false);
        let (at, asked) = site(vec![
            vec!["HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nSet-Cookie: a=b\r\n\r\n4;x=y\r\nab", "cd\r\n1", "0\r\n0123456789abcdef\r\n0\r\nT: x\r\n", "\r\n"],
            vec!["HTTP/1.1 302 Found\r\nLocation: /two?x#y\r\nContent-Length: 4\r\n\r\ngone"],
            vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"],
            vec!["HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nall", " of it"],
        ]);
        assert_eq!(get(&at, What::Page, "", &stop).unwrap().1, b"abcd0123456789abcdef");
        let (h, b) = get(&at, What::Image, "http://p.com/q?r", &stop).unwrap();
        assert_eq!((h.url, &b[..]), (format!("{at}two?x"), &b"ok"[..]));
        assert_eq!(get(&at, What::Page, "", &stop).unwrap().1, b"all of it");
        let asked: Vec<String> = asked.iter().take(4).collect();
        assert!(asked.iter().all(|a| !a.contains("Cookie") && a.contains("User-Agent: Mozilla")));
        assert!(asked[2].starts_with("GET /two?x HTTP/1.1\r\n") && asked[2].contains("Referer: http://p.com/\r\n"));
        assert!(!asked[0].contains("Referer"));
    }

    #[test]
    fn a_proxy_is_asked_for_the_site() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0; 4096];
            c.read_exact(&mut b[..3]).unwrap();
            assert_eq!(b[..3], [5, 1, 0]);
            c.write_all(&[5, 0]).unwrap();
            c.read_exact(&mut b[..16]).unwrap();
            assert_eq!(&b[..16], b"\x05\x01\x00\x03\x09site.test\x00\x50");
            c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let n = c.read(&mut b).unwrap();
            assert!(b[..n].starts_with(b"GET /a HTTP/1.1\r\nHost: site.test\r\n"));
            c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\ns").unwrap();
            let (mut c, _) = l.accept().unwrap();
            let n = c.read(&mut b).unwrap();
            assert!(b[..n].starts_with(b"GET http://site.test/b HTTP/1.1\r\nHost: site.test\r\n"));
            c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\nh").unwrap();
        });
        let stop = AtomicBool::new(false);
        std::env::set_var("all_proxy", format!("socks5h://127.0.0.1:{port}"));
        assert_eq!(get("http://site.test/a", What::Page, "", &stop).unwrap().1, b"s");
        std::env::set_var("all_proxy", format!("http://127.0.0.1:{port}"));
        assert_eq!(get("http://site.test/b", What::Page, "", &stop).unwrap().1, b"h");
        std::env::set_var("all_proxy", "odd://127.0.0.1:1");
        assert!(get("http://site.test/c", What::Page, "", &stop).is_err());
        std::env::remove_var("all_proxy");
        t.join().unwrap();
        assert!(excepted("a.b.com", ".b.com") && excepted("b.com", "*.b.com") && excepted("x", "*") && !excepted("ab.com", "b.com") && !excepted("b.com", ""));
    }

    #[test]
    fn what_is_cut_short_is_no_page() {
        let stop = AtomicBool::new(false);
        for a in ["Content-Length: 9\r\n\r\nab", "Transfer-Encoding: chunked\r\n\r\n9\r\nab", "Transfer-Encoding: chunked\r\n\r\nzz\r\nab", "Content-Length: 1\r\nContent-Length: 2\r\n\r\nab"] {
            let (at, _asked) = site(vec![vec!["HTTP/1.1 200 OK\r\nConnection: close\r\n", a]]);
            assert!(get(&at, What::Page, "", &stop).is_err(), "{a}");
        }
        assert!(get("http://127.0.0.1:1/", What::Page, "", &stop).is_err());
    }

    #[test]
    fn comes_as_it_arrives_and_stops_at_once() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let _ = c.read(&mut [0; 4096]);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\nfirst");
            std::thread::sleep(Duration::from_secs(5));
        });
        let stop = Arc::new(AtomicBool::new(false));
        let began = Instant::now();
        let mut got = Vec::new();
        let s = stop.clone();
        let r = fetch(&at, What::Page, "", &stop, &mut |_, b| {
            got.extend_from_slice(b);
            s.store(true, Ordering::Relaxed);
            true
        });
        assert_eq!((&got[..], r.err().as_deref()), (&b"first"[..], Some("stopped")));
        assert!(began.elapsed() < Duration::from_secs(2));
    }
}