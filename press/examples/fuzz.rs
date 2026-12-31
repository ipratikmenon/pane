//! `fuzz SEED SECONDS [ROUND]`: feeds broken pages, style sheets, pictures and addresses to the engine.
//! It fails on a panic, on a page that takes more than five seconds, and on an address that means two
//! things. Every round follows from its seed and number, so ROUND plays one again and writes it down.
//!
//! `fuzz SEED SECONDS --guided` keeps the pages that reach code no page has reached before, and goes on
//! from those. The program has to be built so that it can tell; see `tests/guided.ps1`. The page in work
//! is in `press-guided-SEED.html` in the folder for temporary files, and stays there after a crash.
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

use press::compile::{compile, Blob, Input};
use press::css::Env;
use press::html::Map;
use press::paint::{Printer, Scene, Surface};

/// Counts the places in the code that are passed. Written by hand, because it is called from everywhere.
#[cfg(guided)]
mod seen {
    pub const N: usize = 1 << 20;
    pub static mut MAP: [u8; N] = [0; N];
    std::arch::global_asm!(
        ".globl __sanitizer_cov_trace_pc",
        "__sanitizer_cov_trace_pc:",
        "mov rax, [rsp]",
        "lea r10, [rip + {map}]",
        "and eax, 0xfffff",
        "inc byte ptr [r10 + rax]",
        "ret",
        map = sym MAP,
    );
    /// Adds what was passed since the last call to what is known. True when some of it is new. How
    /// often a place was passed counts in steps: once, a few times, often.
    pub fn new(known: &mut [u8]) -> bool {
        let map = unsafe { &mut *(&raw mut MAP) };
        let mut any = false;
        for (m, k) in map.chunks_exact_mut(8).zip(known.chunks_exact_mut(8)) {
            if m == [0; 8] {
                continue;
            }
            for (m, k) in m.iter_mut().zip(k) {
                let bit = match *m { 0 => 0, 1 => 1, 2..=7 => 2, 8..=63 => 4, _ => 8 };
                any |= bit & !*k != 0;
                *k |= bit;
                *m = 0;
            }
        }
        any
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
    fn to(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn of<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.to(v.len())]
    }
}

const TAGS: &[&str] = &["div", "p", "span", "a", "table", "tr", "td", "th", "tbody", "caption", "col", "colgroup", "ul", "ol", "li", "dl", "dd", "h1", "img", "svg", "path", "picture", "source", "video", "iframe",
    "details", "summary", "form", "input", "select", "option", "textarea", "button", "pre", "br", "hr", "b", "i", "template", "slot", "noscript", "style", "script", "title", "body", "html", "head", "frameset", "math", "ruby", "rt", "figure", "center", "font", "wbr", "base", "link", "meta", "section", "x-y"];
const ATTRS: &[&str] = &["class", "id", "style", "href", "src", "srcset", "sizes", "width", "height", "colspan", "rowspan", "span", "start", "value", "type", "open", "hidden", "dir", "align", "bgcolor", "border", "cellpadding", "lang", "media", "rel", "viewBox", "d", "size", "color", "background", "alt", "loading"];
const VALUES: &[&str] = &["", "a", "b", "a b c", "0", "1", "-1", "65535", "4294967296", "99999999999999999999", "1e308", "NaN", "100%", "-100%", "#", "//", "\\\\h\\s", "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'/>", "a.png 1x, b.png 2x", "(min-width:0) 1px, 100vw", "rtl", "M0 0L1 1", "0 0 0 0", "stylesheet", "disc", "\u{202e}\u{0}\u{feff}", "\u{1f468}\u{200d}\u{1f469}"];
const PROPS: &[&str] = &["display", "position", "float", "clear", "width", "height", "min-width", "max-width", "min-height", "max-height", "margin", "margin-left", "padding", "border", "border-width", "border-radius", "inset", "top", "left", "font-size", "line-height", "font", "font-family", "letter-spacing",
    "text-indent", "text-align", "white-space", "word-break", "overflow", "z-index", "flex", "flex-direction", "flex-wrap", "flex-basis", "gap", "grid-template-columns", "grid-template-rows", "grid-template-areas", "grid-area", "grid-column", "grid-row", "grid-auto-flow", "columns", "column-count", "column-width", "order", "transform",
    "background", "background-image", "background-size", "background-position", "color", "opacity", "content", "counter-reset", "counter-increment", "aspect-ratio", "vertical-align", "table-layout", "border-collapse", "border-spacing", "box-sizing", "list-style", "visibility", "clip-path", "object-fit", "--x", "--y", "all", "justify-content", "align-items", "-webkit-line-clamp", "writing-mode", "direction"];
const SETS: &[&str] = &["0", "auto", "none", "1px", "-1px", "1e9px", "-1e9px", "1e38px", "1e-30px", "100%", "9999%", "-50%", "50vw", "3em", "1e6em", "calc(1px + 2em)", "calc(100% / 0)", "calc(1px * (2 + (3 - (4))))", "min(1px,max(2px,3%))", "clamp(1px,2vw,3em)", "var(--x)", "var(--y, var(--x))", "inherit", "initial", "unset", "block", "inline", "inline-block", "flex", "inline-flex", "grid",
    "table", "table-cell", "table-row", "contents", "list-item", "flow-root", "absolute", "fixed", "sticky", "relative", "left", "right", "both", "nowrap", "wrap", "pre", "pre-wrap", "break-all", "hidden", "scroll", "column", "column-reverse", "row", "1 1 0", "0 0 auto", "repeat(3, 1fr)", "repeat(99999, 1px)", "repeat(auto-fit, minmax(1px, 1fr))", "repeat(auto-fill, minmax(0, 0))", "1fr min-content auto",
    "span 9999 / -1", "1 / 99999", "\"a b\" \"a c\"", "red", "#12345678", "rgb(1 2 3 / 4%)", "color-mix(in srgb, red, blue)", "linear-gradient(red, blue)", "radial-gradient(red 0 0)", "url(a.png)", "url(", "\"x\"", "attr(id)", "counter(c)", "counters(c, '.')", "1 / 0", "16/9", "collapse", "border-box", "rtl", "vertical-rl", "99999", "-2147483648", "2147483647", "4294967295", "bold 12px/1 a, b", "0px 0px", "translate(1e9px)", "scale(0)"];
const PICKS: &[&str] = &["*", "div", ".a", "#b", "p > .b", "a:hover", "td + td", "li ~ li", ":not(.a)", ":is(div, p) :where(.a)", ":nth-child(2n+1)", ":nth-child(-n - 3)", ":nth-of-type(99999999999)", "::before", "::after", "[class~=a]", "[id^='b' i]", ":root", ":has(> img)", ".a.b.c", "& .x", ":first-child:last-child", "::marker", ">", ":not(", "[", "\\31 a"];
const ATS: &[&str] = &["@media (min-width: 1px)", "@media not all and (max-width: -1px)", "@media print", "@supports (display: grid)", "@supports not (", "@layer a", "@layer a, b;", "@container (min-width: 1px)", "@import url(x.css);", "@font-face", "@keyframes k", "@scope (.a)", "@media", "@"];

fn css(r: &mut Rng, s: &mut String, deep: usize) {
    for _ in 0..1 + r.to(6) {
        if r.to(5) == 0 && deep < 60 {
            *s += r.of(ATS);
            s.push('{');
            css(r, s, deep + 1);
        } else {
            *s += r.of(PICKS);
            s.push('{');
            sets(r, s);
            if r.to(8) == 0 && deep < 60 {
                css(r, s, deep + 1);
            }
        }
        if r.to(20) > 0 {
            s.push('}');
        }
    }
}

fn sets(r: &mut Rng, s: &mut String) {
    for _ in 0..r.to(7) {
        *s += r.of(PROPS);
        s.push(':');
        for _ in 0..1 + r.to(2) {
            *s += r.of(SETS);
            s.push(' ');
        }
        *s += r.of(&[";", ";", ";", "!important;", "", "/*"]);
    }
}

fn page(r: &mut Rng) -> String {
    let mut s = String::from("<!doctype html><style>");
    css(r, &mut s, 0);
    s += "</style>";
    let many = if r.to(12) == 0 { 6000 } else { 5 + r.to(150) };
    // Now and then only opened, never closed: as deep as it gets.
    let deep = r.to(10) == 0;
    let mut open = Vec::new();
    for _ in 0..many {
        match if deep { 0 } else { r.to(10) } {
            0..=4 => {
                let t = r.of(TAGS);
                s += &format!("<{t}");
                for _ in 0..r.to(4) {
                    let (a, q) = (r.of(ATTRS), r.of(&["\"", "\"", "'", ""]));
                    s += &format!(" {a}={q}");
                    if a == "style" {
                        sets(r, &mut s);
                    } else {
                        s += r.of(VALUES);
                    }
                    s += q;
                }
                s += r.of(&[">", ">", ">", ">", "/>", " ", "<"]);
                open.push(t);
            }
            5..=6 => {
                let t = if r.to(4) == 0 { r.of(TAGS) } else { open.pop().unwrap_or("p") };
                s += &format!("</{t}>");
            }
            7 => s += r.of(&["&amp;", "&#x110000;", "&#0;", "&notin", "&#99999999999;", "<!--", "-->", "<![CDATA[", "]]>", "</", "<!", "<?", "\0", "&"]),
            _ => {
                for _ in 0..r.to(30) {
                    s += r.of(&["word ", "a", " ", "\n", "\u{5b57}", "\u{5d0}\u{5d1}", "\u{301}", "\u{200b}", "\u{ad}", "supercalifragilisticexpialidocious", "\t", "\u{1f600}", "\u{e000}"]);
                }
            }
        }
    }
    s
}

/// Changes a few bytes, takes some out, or repeats some.
fn spoil(r: &mut Rng, b: &mut Vec<u8>) {
    for _ in 0..1 + r.to(8) {
        if b.is_empty() {
            return;
        }
        let i = r.to(b.len());
        match r.to(5) {
            0 => b[i] ^= 1 << r.to(8),
            1 => b[i] = [0, 0xff, 0x7f, 0x80][r.to(4)],
            2 => b.truncate(i),
            3 => {
                let n = r.to(40).min(b.len() - i);
                b.drain(i..i + n);
            }
            _ => {
                let part = b[i..(i + 1 + r.to(60)).min(b.len())].to_vec();
                b.splice(i..i, part);
            }
        }
    }
}

fn pictures() -> Vec<Vec<u8>> {
    let mut s = Surface::default();
    s.resize(31, 17);
    for (i, p) in s.px.iter_mut().enumerate() {
        *p = 0xff00_0000 | i as u32 * 7919;
    }
    let mut v = vec![press::paint::png(&s)];
    for t in ["<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><defs><linearGradient id='g'><stop offset='0' stop-color='red'/></linearGradient><g id='u'><path d='M0 0C1 2 3 4 5 6Z' fill='url(#g)'/></g></defs><use href='#u' transform='scale(3)'/><text x='1' y='5'>t</text><circle r='4' stroke-dasharray='1 .5'/></svg>",
        "<svg xmlns='http://www.w3.org/2000/svg' width='1e9' height='1e9'><filter id='f'><feGaussianBlur stdDeviation='999'/></filter><mask id='m'><rect width='9' height='9' mask='url(#m)'/></mask><rect width='9' height='9' filter='url(#f)' mask='url(#m)'/></svg>"] {
        v.push(t.as_bytes().to_vec());
    }
    // The smallest GIF, and a BMP that says it is 60000 x 60000.
    v.push(b"GIF89a\x02\0\x02\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x02\0\x02\0\0\x02\x02\x84Q\0;".to_vec());
    let mut bmp = b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
    bmp.extend_from_slice(&60000u32.to_le_bytes());
    bmp.extend_from_slice(&60000u32.to_le_bytes());
    bmp.extend_from_slice(b"\x01\0\x18\0\0\0\0\0\x10\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
    bmp.extend_from_slice(&[7; 16]);
    v.push(bmp);
    v
}

fn address(r: &mut Rng, tell: bool) {
    const BITS: &[&str] = &["http:", "https:", "HTTP:", "file:", "javascript:", "data:", "/", "//", "\\", "\\\\", "a.com", "b.com", "@", ":", "80", "99999", "?", "#", "..", ".", "%2e", "%00", "[::1]", "[", "]", " ", "\t", "\n", "\u{430}.com", "\u{3002}", "xn--", "x=/\\@", "\u{0}", "\u{ff0f}"];
    let s: String = (0..1 + r.to(9)).map(|_| r.of(BITS)).collect();
    if tell {
        println!("{s:?}");
    }
    let base = r.of(&["https://o.org/a/b?c#d", "http://o.org", "https://o.org:8/\\x"]);
    for u in [press::url::plain(&s), press::url::join(base, &s)] {
        assert_eq!(press::url::plain(&u), u, "from {s:?}");
        if u.starts_with("http://") || u.starts_with("https://") {
            let host = u.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
            assert!(!host.contains(['\\', '@']) && host.is_ascii(), "{u:?} from {s:?}");
        }
    }
}

fn round(seed: u64, n: u64, pics: &[Vec<u8>], printer: &mut Printer, tell: bool) {
    let r = &mut Rng(seed.wrapping_mul(1_000_003).wrapping_add(n));
    match r.to(8) {
        0 => {
            let mut b = pics[r.to(pics.len())].clone();
            spoil(r, &mut b);
            if tell {
                let _ = std::fs::write("round.bin", &b);
            }
            let _ = press::image::size(&b);
            let _ = press::image::decode(&b, 1 + r.to(300) as u32, 1 + r.to(300) as u32);
        }
        1 => address(r, tell),
        _ => {
            let mut s = page(r);
            if r.to(3) == 0 {
                let mut b = s.into_bytes();
                spoil(r, &mut b);
                s = Blob::new(b, false, "text/html").text();
            }
            if tell {
                let _ = std::fs::write("round.html", &s);
            }
            show(r, &s, printer);
        }
    }
}

fn show(r: &mut Rng, s: &str, printer: &mut Printer) {
    let env = Env { w: [1.0, 320.0, 1280.0, 4000.0][r.to(4)], h: 700.0, scale: [1.0, 1.5, 3.0][r.to(3)], dark: r.to(2) == 0 };
    let scale = env.scale;
    let mut sizes: Map<String, (f32, f32)> = Map::default();
    sizes.insert("https://o.org/a.png".into(), [(0.0, 0.0), (1.0, 1e9), (640.0, 480.0)][r.to(3)]);
    let (css, toggled) = (Map::default(), HashSet::new());
    let (tape, ..) = compile(s, &Input { url: "https://o.org/", css: &css, env, sizes: &sizes, toggled: &toggled, status: 200, partial: r.to(4) == 0 });
    let mut surface = Surface::default();
    surface.resize(400, 300);
    let top = [0, 100, 1 << 20][r.to(3)];
    printer.print(&mut surface, &Scene { tape: &tape, scale, top, lit: &[], lcd: r.to(2) == 0, pics: &|_, _| None, nat: &|_| None }, 0, 300);
    let _ = (tape.find("word"), tape.link_at(5.0, 5.0), tape.text_at(50.0, 50.0));
}

/// Pages that reached something new are changed again.
#[cfg(guided)]
fn guided(seed: u64, seconds: u64, at: &AtomicU64, printer: &mut Printer) {
    let r = &mut Rng(seed);
    let file = std::env::temp_dir().join(format!("press-guided-{seed}.html"));
    let (mut known, mut kept, began, mut n) = (vec![0u8; seen::N], Vec::<Vec<u8>>::new(), Instant::now(), 0u64);
    while began.elapsed().as_secs() < seconds {
        let mut b = if kept.is_empty() || r.to(8) == 0 { page(r).into_bytes() } else { kept[r.to(kept.len())].clone() };
        match r.to(4) {
            0 => {
                // A part of one page in the middle of another.
                if let Some(o) = (!kept.is_empty()).then(|| kept[r.to(kept.len())].clone()) {
                    let (i, j) = (r.to(b.len() + 1), r.to(o.len() + 1));
                    let part = o[j..(j + r.to(400)).min(o.len())].to_vec();
                    b.splice(i..i, part);
                }
            }
            1 => {
                let (mut s, i) = (String::new(), r.to(b.len() + 1));
                if r.to(2) == 0 {
                    sets(r, &mut s);
                } else {
                    let from = [SETS, PROPS, TAGS, ATTRS, VALUES, PICKS, ATS][r.to(7)];
                    s += r.of(from);
                }
                b.splice(i..i, s.into_bytes());
            }
            _ => spoil(r, &mut b),
        }
        b.truncate(60_000);
        let _ = std::fs::write(&file, &b);
        n += 1;
        at.store(n, SeqCst);
        let s = Blob::new(b.clone(), false, "text/html").text();
        seen::new(&mut known);
        show(r, &s, printer);
        if seen::new(&mut known) {
            if kept.len() < 5000 {
                kept.push(b);
            } else {
                let i = r.to(5000);
                kept[i] = b;
            }
        }
    }
    let _ = std::fs::remove_file(&file);
    println!("seed {seed}, guided: {n} rounds, {} pages kept, {} places in the code reached", kept.len(), known.iter().filter(|k| **k != 0).count());
}
fn main() {
    let mut a = std::env::args().skip(1).filter_map(|x| x.parse::<u64>().ok());
    let (seed, seconds, only) = (a.next().unwrap_or(1), a.next().unwrap_or(30), a.next());
    // Pictures are read by Windows, which wants this.
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let at = Arc::new(AtomicU64::new(only.unwrap_or(0)));
    let watch = at.clone();
    std::thread::spawn(move || {
        let (mut last, mut since) = (u64::MAX, Instant::now());
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let n = watch.load(SeqCst);
            if n != last {
                (last, since) = (n, Instant::now());
            } else if since.elapsed() > Duration::from_secs(5) {
                println!("HANGS: seed {seed} round {n}");
                std::process::exit(3);
            }
        }
    });
    let (pics, mut printer, began) = (pictures(), Printer::default(), Instant::now());
    if std::env::args().any(|a| a == "--guided") {
        #[cfg(guided)]
        guided(seed, seconds, &at, &mut printer);
        #[cfg(not(guided))]
        panic!("not built for --guided: see tests/guided.ps1");
        #[cfg(guided)]
        return;
    }
    if let Some(n) = only {
        return round(seed, n, &pics, &mut printer, true);
    }
    let file = std::env::temp_dir().join(format!("press-fuzz-{seed}.txt"));
    let (mut n, mut worst) = (0, (Duration::ZERO, 0));
    while began.elapsed().as_secs() < seconds {
        // Kept in a file, because a stack that runs over ends the program without a word.
        let _ = std::fs::write(&file, n.to_string());
        at.store(n, SeqCst);
        let t = Instant::now();
        round(seed, n, &pics, &mut printer, false);
        if t.elapsed() > worst.0 {
            worst = (t.elapsed(), n);
        }
        n += 1;
    }
    let _ = std::fs::remove_file(&file);
    println!("seed {seed}: {n} rounds, slowest {} ms (round {})", worst.0.as_millis(), worst.1);
}
