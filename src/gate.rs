//! The only way out of a disposable browser: a small proxy that looks up every name itself and lets
//! nothing through to this computer, the local network or the places where cloud computers keep keys.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use crate::agent::{place, place_of, Place};

const WAIT: Duration = Duration::from_secs(20);
/// A page cannot use up the computer's threads.
const MOST: usize = 400;

/// Starts the proxy and gives its port. `allow` is one `host:port` that may be reached all the same.
pub fn start(allow: Option<String>) -> io::Result<u16> {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = l.local_addr()?.port();
    let (allow, open) = (Arc::new(allow), Arc::new(AtomicUsize::new(0)));
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (allow, open) = (allow.clone(), open.clone());
            if open.fetch_add(1, SeqCst) >= MOST {
                open.fetch_sub(1, SeqCst);
                continue;
            }
            std::thread::spawn(move || {
                let _ = serve(c, allow.as_deref());
                open.fetch_sub(1, SeqCst);
            });
        }
    });
    Ok(port)
}

/// Where a request may go: the addresses themselves, so that a name cannot mean another place a
/// moment later.
fn target(host: &str, port: u16, allow: Option<&str>) -> Result<Vec<SocketAddr>, ()> {
    if allow.is_some_and(|a| a.eq_ignore_ascii_case(&format!("{host}:{port}"))) {
        let local = host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost");
        return if local { Ok(vec![(Ipv4Addr::LOCALHOST, port).into()]) } else { (host, port).to_socket_addrs().map(Iterator::collect).map_err(|_| ()) };
    }
    if place(host) != Place::Web {
        return Err(());
    }
    let plain = host.trim_matches(['[', ']']);
    let all: Vec<SocketAddr> = match plain.parse::<IpAddr>() {
        Ok(a) => vec![(a, port).into()],
        Err(_) => (plain, port).to_socket_addrs().map_err(|_| ())?.collect(),
    };
    // One bad address among them is enough: that is how a name is made to change its meaning.
    if all.is_empty() || all.iter().any(|a| place_of(a.ip()) != Place::Web) { Err(()) } else { Ok(all) }
}

fn head(s: &mut TcpStream) -> io::Result<(String, Vec<u8>)> {
    let mut b = Vec::new();
    let mut part = [0u8; 4096];
    loop {
        if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = b.split_off(i + 4);
            return Ok((String::from_utf8_lossy(&b).into_owned(), rest));
        }
        let n = s.read(&mut part)?;
        if n == 0 || b.len() > 256 << 10 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        b.extend_from_slice(&part[..n]);
    }
}

fn authority(a: &str, port: u16) -> Option<(&str, u16)> {
    let a = a.rsplit('@').next()?;
    match a.rsplit_once(':').filter(|(_, p)| !p.contains(']')) {
        Some((h, p)) => Some((h, p.parse().ok()?)),
        None => Some((a, port)),
    }
}

/// The head with the connection ending after this one answer: the next request may be for another site.
fn once(first: &str, head: &str) -> String {
    let keep = head.split("\r\n").skip(1).filter(|l| {
        let k = l.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        !l.is_empty() && !matches!(k.as_str(), "connection" | "proxy-connection" | "keep-alive" | "proxy-authorization")
    });
    let mut s = format!("{first}\r\n");
    keep.for_each(|l| s += &format!("{l}\r\n"));
    s + "Connection: close\r\n\r\n"
}

fn serve(mut c: TcpStream, allow: Option<&str>) -> io::Result<()> {
    c.set_read_timeout(Some(WAIT))?;
    let (h, rest) = head(&mut c)?;
    let first = h.lines().next().unwrap_or("").to_string();
    let mut w = first.split(' ');
    let (method, to) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    let tunnel = method == "CONNECT";
    let (auth, path) = if tunnel {
        (to, "")
    } else {
        let Some(r) = to.strip_prefix("http://") else { return write!(c, "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n") };
        r.split_at(r.find(['/', '?']).unwrap_or(r.len()))
    };
    let found = authority(auth, if tunnel { 443 } else { 80 }).ok_or(()).and_then(|(host, port)| target(host, port, allow));
    let Ok(found) = found else {
        let why = "EGRESS_BLOCKED: a disposable browser reaches only the public web.";
        return write!(c, "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}", why.len());
    };
    let Some(mut s) = found.iter().find_map(|a| TcpStream::connect_timeout(a, WAIT).ok()) else {
        return write!(c, "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    c.set_read_timeout(None)?;
    let (mut c2, mut s2) = (c.try_clone()?, s.try_clone()?);
    if tunnel {
        c.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
        s.write_all(&rest)?;
        std::thread::spawn(move || {
            let _ = io::copy(&mut c2, &mut s2);
            let _ = s2.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut s, &mut c);
    } else {
        let length: u64 = h.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse().ok()).unwrap_or(0);
        let slash = if path.starts_with('/') { "" } else { "/" };
        s.write_all(once(&format!("{method} {slash}{path} HTTP/1.1"), &h).as_bytes())?;
        s.write_all(&rest[..rest.len().min(length as usize)])?;
        let left = length.saturating_sub(rest.len() as u64);
        std::thread::spawn(move || {
            let _ = io::copy(&mut c2.take(left), &mut s2);
        });
        let (h, rest) = head(&mut s)?;
        c.write_all(once(h.lines().next().unwrap_or(""), &h).as_bytes())?;
        c.write_all(&rest)?;
        let _ = io::copy(&mut s, &mut c);
    }
    let _ = c.shutdown(Shutdown::Both);
    let _ = s.shutdown(Shutdown::Both);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(port: u16, what: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(what.as_bytes()).unwrap();
        let mut r = String::new();
        let _ = s.read_to_string(&mut r);
        r
    }

    #[test]
    fn nothing_local_is_reached() {
        let home = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        home.set_nonblocking(true).unwrap();
        let there = home.local_addr().unwrap().port();
        let port = start(None).unwrap();
        for host in ["127.0.0.1", "localhost", "app.localhost", "[::1]", "[::ffff:127.0.0.1]", "2130706433", "0x7f.0.0.1", "0.0.0.0", "169.254.169.254", "10.0.0.1", "a@127.0.0.1"] {
            for ask_for in [format!("GET http://{host}:{there}/ HTTP/1.1\r\nHost: a.com\r\n\r\n"), format!("CONNECT {host}:{there} HTTP/1.1\r\n\r\n")] {
                assert!(ask(port, &ask_for).starts_with("HTTP/1.1 403"), "{ask_for}");
            }
        }
        // Asked as if it were a site of its own, as a page of another site would.
        assert!(ask(port, "GET / HTTP/1.1\r\nHost: a.com\r\n\r\n").starts_with("HTTP/1.1 400"));
        assert!(home.accept().is_err());
    }

    #[test]
    fn the_allowed_address_is_reached_once_per_connection() {
        let home = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let there = home.local_addr().unwrap().port();
        let got = std::thread::spawn(move || {
            let (mut c, _) = home.accept().unwrap();
            let (h, body) = head(&mut c).unwrap();
            if body.is_empty() {
                // Ending with something unread would throw the answer away.
                c.read_exact(&mut [0]).unwrap();
            }
            c.write_all(b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Length: 2\r\n\r\nhi").unwrap();
            h
        });
        let port = start(Some(format!("app.localhost:{there}"))).unwrap();
        let r = ask(port, &format!("POST http://app.localhost:{there}/x?y HTTP/1.1\r\nHost: app.localhost\r\nProxy-Connection: keep-alive\r\nContent-Length: 1\r\n\r\nzGET http://b.com/ HTTP/1.1\r\n\r\n"));
        let h = got.join().unwrap();
        assert!(h.starts_with("POST /x?y HTTP/1.1\r\n") && !h.contains("Proxy-") && h.contains("Connection: close"), "{h}");
        assert!(r.contains("Connection: close") && !r.contains("keep-alive") && r.ends_with("hi"), "{r}");
        assert!(ask(port, &format!("GET http://localhost:{there}/ HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 403"));
    }
}