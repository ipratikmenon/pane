//! `wpt ROOT PART OF FOLDER...`: runs reference tests of the Web Platform Tests, which say that two pages
//! have to look the same, or not the same. ROOT is a checkout of the tests; PART OF splits the work, as
//! in `0 4`. Prints a line for each test. Tests that need scripts or a font of their own
//! are left out: the engine has neither.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use press::view::{Event, Options, View};

const W: usize = 800;
const H: usize = 600;

fn serve(root: PathBuf) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = l.local_addr().map_or(0, |a| a.port());
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let root = root.clone();
            std::thread::spawn(move || {
                let mut b = [0; 4096];
                let n = c.read(&mut b).unwrap_or(0);
                let ask = String::from_utf8_lossy(&b[..n]).into_owned();
                let path = ask.split(' ').nth(1).unwrap_or("/").split(['?', '#']).next().unwrap_or("/").trim_start_matches('/').to_string();
                let body = if path.contains("..") { None } else { std::fs::read(root.join(&path)).ok() };
                let kind = match path.rsplit('.').next().unwrap_or("") {
                    "css" => "text/css",
                    "png" => "image/png",
                    "svg" => "image/svg+xml",
                    "gif" => "image/gif",
                    "jpg" => "image/jpeg",
                    "xht" | "xhtml" => "application/xhtml+xml",
                    _ => "text/html",
                };
                let (state, body) = body.map_or(("404 Not Found", Vec::new()), |b| ("200 OK", b));
                let _ = write!(c, "HTTP/1.1 {state}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = c.write_all(&body);
            });
        }
    });
    port
}

fn files(at: &Path, v: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, v);
        } else if matches!(p.extension().and_then(|x| x.to_str()), Some("html" | "htm" | "xht" | "xhtml")) {
            v.push(p);
        }
    }
}

/// The value of an attribute in a tag.
fn value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let i = tag.find(&format!("{name}="))? + name.len() + 1;
    let q = tag[i..].chars().next()?;
    if q == '"' || q == '\'' { tag[i + 1..].split(q).next() } else { tag[i..].split([' ', '>', '/']).next() }
}

/// What a page has to look like, and whether it has to look like that or must not.
fn refs(s: &str) -> Vec<(String, bool)> {
    s.split("<link").skip(1).filter_map(|t| {
        let t = t.split('>').next()?;
        let same = match value(t, "rel")? {
            "match" => true,
            "mismatch" => false,
            _ => return None,
        };
        Some((value(t, "href")?.to_string(), same))
    }).collect()
}

fn picture(url: &str) -> Result<Vec<u32>, String> {
    let mut v = View::new(Options { wake: Arc::new(|| {}), block: None, hide: None, force: true, lcd: false, dark: false });
    v.resize(W, H, 1.0);
    v.go(url);
    let (end, mut quiet) = (Instant::now() + Duration::from_secs(10), Instant::now());
    loop {
        for e in v.pump() {
            match e {
                Event::HandOver { why, .. } => return Err(format!("handed over: {why}")),
                Event::Failed(why) => return Err(why),
                _ => {}
            }
        }
        if v.tape().is_some() {
            v.print();
        }
        if v.busy() || v.tape().is_none() {
            quiet = Instant::now();
        }
        if quiet.elapsed() > Duration::from_millis(40) {
            break;
        }
        if Instant::now() > end {
            return Err("too slow".into());
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    Ok(v.print().px.clone())
}

fn main() {
    let mut a = std::env::args().skip(1);
    let root = PathBuf::from(a.next().expect("ROOT"));
    let part: usize = a.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let of: usize = a.next().and_then(|x| x.parse().ok()).unwrap_or(1);
    let mut all = Vec::new();
    for f in a {
        files(&root.join(f), &mut all);
    }
    all.sort();
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let base = format!("http://127.0.0.1:{}/", serve(root.clone()));
    for p in all.iter().skip(part).step_by(of) {
        let name = p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let s = String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned();
        let refs = refs(&s);
        if refs.is_empty() {
            continue;
        }
        if s.contains("<script") || s.contains("reftest-wait") {
            println!("SCRIPT {name}");
            continue;
        }
        // The engine loads no fonts from pages, on purpose, so these cannot come out right.
        if s.contains("Ahem") || s.contains("/fonts/") {
            println!("FONT {name}");
            continue;
        }
        let there = |r: &str| std::fs::exists(root.join(if let Some(r) = r.strip_prefix('/') { r.into() } else { format!("{}/{r}", name.rsplit_once('/').map_or("", |x| x.0)) }).with_extension(r.rsplit('.').next().unwrap_or(""))).unwrap_or(false);
        if !refs.iter().all(|r| there(r.0.split(['?', '#']).next().unwrap_or(""))) {
            println!("NOREF {name}");
            continue;
        }
        let url = format!("{base}{name}");
        let shown = picture(&url);
        let is = match &shown {
            Err(e) => format!("ERROR {name} {e}"),
            Ok(x) => {
                // One of the pages that it may match is enough; it must not match any of the others.
                let look: Vec<(bool, bool)> = refs.iter().map(|(r, same)| (picture(&press::url::join(&url, r)).is_ok_and(|y| y == *x), *same)).collect();
                let good = look.iter().filter(|l| !l.1).all(|l| !l.0) && (look.iter().all(|l| !l.1) || look.iter().any(|l| l.0 && l.1));
                // Two empty pages look the same, which shows nothing.
                let empty = x.iter().all(|p| *p == x[0]);
                format!("{} {name}", if !good { "FAIL" } else if empty { "EMPTY" } else { "PASS" })
            }
        };
        println!("{is}");
    }
}