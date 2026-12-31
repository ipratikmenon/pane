//! `press [--shot FILE] [--stats] ADDRESS`: the engine in a window of its own.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use press::mem;
use press::paint;
use press::tape::Kind;
use press::view::{Event, Options, View};

#[cfg(windows)]
mod window;
#[cfg(windows)]
use window::{lcd, since_start, window};

const USAGE: &str = "press [options] ADDRESS
  --shot FILE    write a PNG instead of opening a window
  --stats        print times and memory
  --tour         with a window: wait, scroll to the end, print the numbers, close
  --size WxH     size of the view in device pixels (1280x900)
  --scale N      device pixels per CSS pixel, for --shot
  --at N         scroll down first, in CSS pixels, for --shot
  --tall N       height of the shot, when it should show more than one screen
  --dark         prefer dark pages
  --tape         with --shot: print what the page was compiled to
  --force        show the page even when the full engine should have it";

#[derive(Default)]
struct Args {
    url: String,
    shot: Option<String>,
    stats: bool,
    tour: bool,
    force: bool,
    tape: bool,
    dark: bool,
    size: (usize, usize),
    scale: f32,
    at: f32,
    tall: Option<usize>,
}

fn main() {
    let mut a = Args { size: (1280, 900), scale: 1.0, ..Default::default() };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        let mut val = || it.next().unwrap_or_default();
        match &x[..] {
            "--shot" => a.shot = Some(val()),
            "--stats" => a.stats = true,
            "--tour" => a.tour = true,
            "--force" => a.force = true,
            "--tape" => a.tape = true,
            "--dark" => a.dark = true,
            "--scale" => a.scale = val().parse().unwrap_or(1.0),
            "--at" => a.at = val().parse().unwrap_or(0.0),
            "--tall" => a.tall = val().parse().ok(),
            "--size" => {
                let v = val();
                let (w, h) = v.split_once('x').unwrap_or(("1280", "900"));
                a.size = (w.parse().unwrap_or(1280), h.parse().unwrap_or(900));
            }
            _ => a.url = x,
        }
    }
    if a.url.is_empty() {
        println!("{USAGE}");
        return;
    }
    let local = std::path::Path::new(&a.url);
    if local.is_file() {
        a.url = format!("file:///{}", std::path::absolute(local).unwrap_or(local.into()).display()).replace('\\', "/");
    } else if !a.url.contains("://") {
        a.url = format!("https://{}", a.url);
    }
    match a.shot.clone() {
        Some(f) => std::process::exit(shot(&a, &f)),
        None => window(a),
    }
}

#[cfg(unix)]
fn since_start() -> f32 {
    0.0
}

#[cfg(unix)]
fn lcd() -> bool {
    false
}

/// The windows of the other systems are in `desktop`.
#[cfg(unix)]
fn window(_: Args) {
    println!("{USAGE}\n\nOnly --shot works here: there is no window.");
    std::process::exit(2);
}

fn report(v: &View, went: f32) {
    let t = &v.times;
    let r = &v.report;
    let f = &r.facts;
    println!("times ms from process start: asked {went:.1}, first byte {:.1}, page here {:.1}, sheets here {:.1}, first tape {:.1}, first print {:.1}, full tape {:.1}, full print {:.1}",
        went + t.first_byte, went + t.html_done, went + t.css_done, went + t.first_tape, went + t.first_print, went + t.full_tape, went + t.full_print);
    println!("first byte to first print {:.1} ms; sheets here to full tape {:.1} ms", t.first_print - t.first_byte, t.full_tape - t.css_done);
    println!("last make ms: parse {:.1}, link {:.1}, cascade {:.1}, layout {:.1}; nodes {}, styles {}, selectors {} kept {}", r.parse_ms, r.link_ms, r.cascade_ms, r.layout_ms, r.nodes, r.styles, r.selectors, r.kept);
    println!("{f:?}");
    let k = |b: usize| b as f32 / 1024.0;
    println!("held KB: {}", v.held().iter().map(|(n, b)| format!("{n} {:.0}", k(*b))).collect::<Vec<_>>().join(", "));
    if let Some(t) = v.tape() {
        println!("tape: {} ops, {} bytes of text, {} pictures, page {:.0} x {:.0}", t.ops.len(), t.text.len(), t.pics.len(), t.w, t.h);
    }
    let (p, top, com) = mem::now();
    println!("memory MB: private working set {:.1}, peak working set {:.1}, committed {:.1}", p as f32 / 1048576.0, top as f32 / 1048576.0, com as f32 / 1048576.0);
}

/// Without a window: 0 = shown, 3 = handed over, 1 = failed.
fn shot(a: &Args, file: &str) -> i32 {
    let bell = Arc::new((Mutex::new(()), Condvar::new()));
    let b = bell.clone();
    let mut v = View::new(Options { wake: Arc::new(move || b.1.notify_all()), block: None, hide: None, force: a.force, lcd: lcd(), dark: a.dark });
    let (w, h) = a.size;
    v.fold = Some(h as f32 / a.scale);
    v.resize(w, a.tall.unwrap_or(h), a.scale);
    let went = since_start();
    v.go(&a.url);
    let end = Instant::now() + Duration::from_secs(40);
    let mut quiet = Instant::now();
    loop {
        for e in v.pump() {
            match e {
                Event::HandOver { why, .. } => {
                    println!("HAND OVER {}: {why}", a.url);
                    if a.stats {
                        println!("{:?}", v.report.facts);
                    }
                    return 3;
                }
                Event::Failed(why) => {
                    println!("FAILED {}: {why}", a.url);
                    return 1;
                }
                _ => {}
            }
        }
        if v.tape().is_some() {
            v.scroll_to((a.at * a.scale) as i32);
            v.print();
        }
        if v.busy() {
            quiet = Instant::now();
        }
        if quiet.elapsed() > Duration::from_millis(150) || Instant::now() > end {
            break;
        }
        let _ = bell.1.wait_timeout(bell.0.lock().unwrap(), Duration::from_millis(30));
    }
    println!("SHOWN {}: {}", a.url, v.tape().map_or("", |t| &t.title));
    if a.stats {
        mem::tidy();
        report(&v, went);
    }
    if let Some(t) = v.tape().filter(|_| a.tape) {
        for o in &t.ops {
            let what = match o.kind {
                Kind::Text => t.text_of(o).to_string(),
                Kind::Box => format!("{:?}", t.decos.get(o.a as usize)),
                Kind::Pic => format!("{:.200?}", t.pics[o.a as usize].src),
            };
            println!("{:?} {:.0},{:.0} {:.0}x{:.0} layer {} clip {} {what}", o.kind, o.x, o.y, o.w, o.h, o.layer, o.clip);
        }
    }
    let _ = std::fs::write(file, paint::png(v.print()));
    0
}
