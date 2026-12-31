//! Just enough of web addresses: joining a link to the page it is on.

/// `scheme`, `//host:port`, `/path`, `?query` of an address, without the `#part`.
fn split(u: &str) -> (&str, &str, &str, &str) {
    let u = u.split('#').next().unwrap_or("");
    let n = u.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))).unwrap_or(u.len());
    let (scheme, rest) = if n > 0 && u.as_bytes().get(n) == Some(&b':') { (&u[..n], &u[n + 1..]) } else { ("", u) };
    let (host, rest) = if rest.starts_with("//") {
        let e = rest[2..].find(['/', '?']).map_or(rest.len(), |x| x + 2);
        rest.split_at(e)
    } else {
        ("", rest)
    };
    let q = rest.find('?').unwrap_or(rest.len());
    (scheme, host, &rest[..q], &rest[q..])
}

/// A web address as every browser reads it, whatever tricks it was written with: `\` counts as `/`,
/// no name or password before the site, and letters from other alphabets that look like ours are
/// spelled out (`xn--...`). Others are given back unchanged.
pub fn plain(u: &str) -> String {
    let u: String = u.trim().chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    let u = u.trim();
    let n = u.find(':').unwrap_or(0);
    let scheme = u[..n].to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return u.into();
    }
    let rest = &u[n + 1..];
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let front = rest[..end].replace('\\', "/");
    let front = front.trim_start_matches('/');
    let (auth, path) = front.split_at(front.find('/').unwrap_or(front.len()));
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let auth = host_of(auth);
    let path = if path.is_empty() { "/" } else { path };
    format!("{scheme}://{auth}{path}{}", &rest[end..])
}

/// The site and its port. One that no browser would take becomes `invalid`, a name that never leads
/// anywhere, so that nothing else in the address can be taken for the site.
fn host_of(auth: &str) -> String {
    let (name, port) = auth.rsplit_once(':').filter(|p| p.1.bytes().all(|b| b.is_ascii_digit())).unwrap_or((auth, ""));
    let mut name = name.to_ascii_lowercase();
    if !name.is_ascii() {
        name = ascii(&name);
    }
    let six = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).is_some_and(|n| n.parse::<std::net::Ipv6Addr>().is_ok());
    let good = six || !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic() && !b"\"#%/:<>?@[\\]^`{|}".contains(&b));
    if !good || !port.is_empty() && port.parse::<u16>().is_err() {
        return "invalid".into();
    }
    if port.is_empty() { name } else { format!("{name}:{port}") }
}

/// A name in letters of other alphabets as the network knows it. Empty when it cannot be one.
#[cfg(windows)]
fn ascii(name: &str) -> String {
    use windows::core::HSTRING;
    use windows::Win32::Globalization::{IdnToAscii, IDN_USE_STD3_ASCII_RULES};
    let mut b = [0u16; 256];
    let n = unsafe { IdnToAscii(IDN_USE_STD3_ASCII_RULES, &HSTRING::from(name), Some(&mut b)) };
    String::from_utf16_lossy(&b[..n.max(0) as usize]).trim_end_matches('\0').to_ascii_lowercase()
}

#[cfg(unix)]
fn ascii(name: &str) -> String {
    idna::domain_to_ascii_strict(name).unwrap_or_default()
}

pub fn join(base: &str, link: &str) -> String {
    plain(&joined(base, link))
}

fn joined(base: &str, link: &str) -> String {
    let link: String = link.trim().chars().filter(|c| !matches!(c, '\n' | '\r' | '\t')).collect();
    let (s, h, p, q) = split(&link);
    let frag = link.find('#').map_or("", |i| &link[i..]);
    if !s.is_empty() {
        // `C:\page.html` is a file, not a scheme.
        return if s.len() == 1 { format!("file:///{}", link.replace('\\', "/")) } else { link.clone() };
    }
    let (bs, bh, bp, bq) = split(base);
    if !h.is_empty() {
        return format!("{bs}:{link}");
    }
    if p.is_empty() {
        let q = if q.is_empty() { bq } else { q };
        return format!("{bs}:{bh}{bp}{q}{frag}");
    }
    let full = if p.starts_with('/') { p.to_string() } else { format!("{}/{p}", bp.rsplit_once('/').map_or("", |x| x.0)) };
    let mut out: Vec<&str> = Vec::new();
    let last = full.rsplit('/').next().unwrap_or("");
    for seg in full.split('/').skip(1) {
        match seg {
            "." => {}
            ".." => {
                out.pop();
            }
            _ => out.push(seg),
        }
    }
    if matches!(last, "." | "..") {
        out.push("");
    }
    format!("{bs}:{bh}/{}{q}{frag}", out.join("/"))
}

pub fn origin(u: &str) -> String {
    let (s, h, _, _) = split(u);
    format!("{s}:{h}")
}

pub fn host(u: &str) -> &str {
    let h = split(u).1.trim_start_matches('/');
    let h = h.rsplit('@').next().unwrap_or(h);
    if h.starts_with('[') { h.split_inclusive(']').next().unwrap_or(h) } else { h.split(':').next().unwrap_or(h) }
}

/// Host, port, path with query, and whether it is encrypted: what a request needs.
pub fn target(u: &str) -> Option<(String, u16, String, bool)> {
    let u = &plain(u);
    let (s, h, p, q) = split(u);
    let tls = match s.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let auth = h.trim_start_matches('/');
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let name = host(u);
    let port = auth[name.len()..].strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(if tls { 443 } else { 80 });
    if name.is_empty() {
        return None;
    }
    let mut path = String::new();
    for b in (if p.is_empty() { "/" } else { p }).bytes().chain(q.bytes()) {
        // Already escaped parts stay as they are.
        if b <= b' ' || b >= 0x7F || matches!(b, b'"' | b'<' | b'>' | b'`' | b'{' | b'}' | b'\\' | b'^' | b'|') {
            path.push_str(&format!("%{b:02X}"));
        } else {
            path.push(b as char);
        }
    }
    Some((name.into(), port, path, tls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins() {
        let b = "https://a.com/x/y?q=1#z";
        for (l, w) in [
            ("b.html", "https://a.com/x/b.html"),
            ("../b", "https://a.com/b"),
            ("../../../b/", "https://a.com/b/"),
            ("/c?d#e", "https://a.com/c?d#e"),
            ("//o.org/p", "https://o.org/p"),
            ("?n=2", "https://a.com/x/y?n=2"),
            ("#t", "https://a.com/x/y?q=1#t"),
            ("mailto:a@b", "mailto:a@b"),
            (" h\nttp://q.w ", "http://q.w/"),
            (".", "https://a.com/x/"),
            ("a:b", "file:///a:b"),
            (r"https://evil.com\@good.com/x", "https://evil.com/@good.com/x"),
            (r"https:\\evil.com\x?a=\b", r"https://evil.com/x?a=\b"),
            ("https:///o.org/p", "https://o.org/p"),
            ("https://good.com@evil.com/", "https://evil.com/"),
            ("HTTPS://O.ORG", "https://o.org/"),
            ("https://good.com@//evil.com/", "https://invalid//evil.com/"),
            ("https://a%2ecom/", "https://invalid/"),
            ("https://[::1]:8/", "https://[::1]:8/"),
            ("ht\ntps://o.\torg/a", "https://o.org/a"),
            // The first letter is Cyrillic.
            ("https://\u{430}pple.com:8/", "https://xn--pple-43d.com:8/"),
        ] {
            assert_eq!(join(b, l), w, "{l}");
        }
        assert_eq!(join("https://a.com", "b"), "https://a.com/b");
        assert_eq!(target("https://u@a.com:81/é b?x=%20"), Some(("a.com".into(), 81, "/%C3%A9%20b?x=%20".into(), true)));
        assert_eq!(target("ftp://a"), None);
        assert_eq!(target(r"https://evil.com\@good.com/").unwrap().0, "evil.com");
        assert_eq!(origin(b), "https://a.com");
    }
}
