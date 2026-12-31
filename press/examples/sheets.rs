//! What a site answers when its style sheets are asked for: `sheets URL`. For pages that look bare.
//! They are asked for all at once and while the page comes a second time, as the engine does.

use press::compile::Blob;
use press::net::{get, What};
use std::sync::atomic::AtomicBool;

fn main() {
    let u = std::env::args().nth(1).expect("sheets URL");
    let (h, b) = get(&u, What::Page, "", &AtomicBool::new(false)).expect("no page");
    let t = Blob::new(b, h.gz, &h.ctype).text();
    let links = t.split("<link").skip(1).filter_map(|l| l.split('>').next()).filter(|l| l.contains("stylesheet"));
    let mut all: Vec<(String, What)> = links.filter_map(|l| Some((press::url::join(&h.url, &l.split("href=\"").nth(1)?.split('"').next()?.replace("&amp;", "&")), What::Css))).collect();
    all.push((u, What::Page));
    let jobs: Vec<_> = all.into_iter().map(|(to, what)| {
        let page = h.url.clone();
        std::thread::spawn(move || {
            let r = get(&to, what, &page, &AtomicBool::new(false)).map(|(h, b)| format!("{} {} bytes {}", h.status, b.len(), h.ctype));
            println!("{} {}", r.unwrap_or_else(|e| format!("FAILED {e}:")), &to[..to.len().min(90)]);
        })
    }).collect();
    for j in jobs {
        let _ = j.join();
    }
}