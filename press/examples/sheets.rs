//! What a site answers when its style sheets are asked for: `sheets URL`. For pages that look bare.

use press::compile::Blob;
use press::net::{get, What};
use std::sync::atomic::AtomicBool;

fn main() {
    let u = std::env::args().nth(1).expect("sheets URL");
    let stop = AtomicBool::new(false);
    let (h, b) = get(&u, What::Page, "", &stop).expect("no page");
    let t = Blob::new(b, h.gz, &h.ctype).text();
    for l in t.split("<link").skip(1).filter_map(|l| l.split('>').next()).filter(|l| l.contains("stylesheet")) {
        let Some(to) = l.split("href=\"").nth(1).and_then(|l| l.split('"').next()) else { continue };
        let to = press::url::join(&h.url, &to.replace("&amp;", "&"));
        match get(&to, What::Css, &h.url, &stop) {
            Ok((h, b)) => println!("{} {} bytes {} {}", h.status, b.len(), h.ctype, &to[..to.len().min(90)]),
            Err(e) => println!("FAILED {e}: {}", &to[..to.len().min(90)]),
        }
    }
}