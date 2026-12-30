//! Can this page be shown here? Decided from the page itself, twice: from its source, and then from
//! the tape, where text that ended up hidden, cut off or on top of other text gives a bad layout
//! away. Showing a broken page is worse than handing over a good one, so doubt means no.

use crate::cascade::Styled;
use crate::compile::Input;
use crate::html::{a, Doc, HTML, NIL};
use crate::tape::{Kind, Src, Tape};

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Yes,
    /// The full engine should take it, for this reason.
    No(String),
}

/// What the decision is made from.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    /// Characters of text on the tape, not counting spaces.
    pub shown: usize,
    pub hidden: usize,
    /// Text cut off by its frame.
    pub lost: usize,
    /// Characters in source text, shown or not.
    pub source: usize,
    /// Text that lies on other text, in characters.
    pub piled: usize,
    pub scripts: usize,
    pub script_bytes: usize,
    /// Things to press or type in.
    pub controls: usize,
    /// Different elements that only a script gives meaning to, and how many there are.
    pub custom_kinds: usize,
    pub custom: usize,
    pub shadows: u32,
    pub password: bool,
    pub typing: usize,
    pub frames: usize,
    pub videos: usize,
    pub canvases: usize,
    /// Grey bars that stand in for text a script will bring.
    pub waiting: usize,
    /// Letters of scripts that join or reorder.
    pub complex: usize,
    /// Characters that can hardly be told from the box behind them.
    pub faint: usize,
    /// Characters written inside drawings, which are not printed.
    pub lettered: usize,
    /// Lines of one or two letters under one another: a column that came out far too narrow.
    pub shreds: usize,
    /// The main heading is there but not to be seen.
    pub veiled: bool,
    pub links: usize,
}

impl Facts {
    pub fn gather(doc: &Doc, st: &Styled, tape: &Tape, shown: usize, hidden: usize, lost: usize) -> Self {
        let mut f = Facts { shown, hidden, lost, script_bytes: doc.script_bytes, shadows: doc.shadows, links: tape.links.len(), ..Default::default() };
        let mut kinds = Vec::new();
        // What is under a hidden element does not count as something to use.
        let seen = |n: u32| {
            let mut p = n;
            while p != NIL {
                if st.list[st.of[p as usize] as usize].display == crate::style::Display::None {
                    return false;
                }
                p = doc.n(p).parent;
            }
            true
        };
        for n in doc.below(HTML) {
            let tag = doc.n(n).tag;
            match tag {
                a::TEXT if doc.n(doc.n(n).parent).tag == a::OPTION => continue,
                a::TEXT => {
                    f.source += doc.text(n).chars().filter(|c| !c.is_whitespace()).count();
                    continue;
                }
                a::SCRIPT => {
                    f.scripts += 1;
                    continue;
                }
                a::BUTTON | a::SELECT => f.controls += usize::from(seen(n)),
                a::TEXTAREA => {
                    f.controls += 1;
                    f.typing += usize::from(seen(n));
                }
                a::INPUT => match doc.attr(n, a::TYPE).unwrap_or("text") {
                    "hidden" => {}
                    "password" => f.password |= seen(n),
                    "text" | "search" | "email" | "tel" | "number" | "url" => {
                        f.typing += usize::from(seen(n));
                        f.controls += usize::from(seen(n));
                    }
                    _ => f.controls += usize::from(seen(n)),
                },
                a::IFRAME | a::EMBED | a::OBJECT => {
                    let small = |k| doc.attr(n, k).and_then(|v| v.parse::<f32>().ok()).is_some_and(|v| v < 60.0);
                    f.frames += usize::from(!small(a::WIDTH) && !small(a::HEIGHT) && seen(n));
                }
                a::SVG if seen(n) => f.lettered += svg_words(doc.text(n)),
                a::VIDEO => f.videos += usize::from(seen(n)),
                a::CANVAS => f.canvases += usize::from(seen(n)),
                a::FRAMESET => f.frames += 100,
                _ => {
                    let name = doc.name(tag);
                    if name.contains('-') {
                        f.custom += 1;
                        if !kinds.contains(&tag) {
                            kinds.push(tag);
                        }
                    }
                }
            }
            if waits(doc, n) && seen(n) {
                f.waiting += 1;
            }
            if doc.attr(n, a::CONTENTEDITABLE).is_some_and(|v| v != "false") && seen(n) {
                f.typing += 5;
            }
        }
        f.custom_kinds = kinds.len();
        f.complex = tape.text.chars().filter(|c| is_complex(*c)).count();
        if let Some(h) = doc.below(HTML).find(|n| doc.n(*n).tag == a::H1 && seen(*n)) {
            let s = &st.list[st.of[h as usize] as usize];
            f.veiled = !crate::layout::Lay::seen(s) && doc.all_text(h).trim().len() > 3;
        }
        f.shreds = shreds(tape);
        f.faint = faint(tape);
        let (piled, buried) = piled(tape);
        f.piled = piled;
        f.lost += buried;
        f
    }
}

/// Characters of text printed over other text, and of text under a picture or a box.
fn piled(t: &Tape) -> (usize, usize) {
    let mut list = Vec::new();
    let (mut n, mut under) = (0, 0);
    let mut y = 0.0;
    while y < t.h {
        t.within(y, y + 256.0, &mut list);
        let ops: Vec<_> = list
            .iter()
            .map(|i| &t.ops[*i as usize])
            .filter(|o| o.kind == Kind::Text && o.b > 1 && o.y >= y && o.y < y + 256.0)
            .map(|o| {
                let c = t.clips[o.clip as usize];
                let (l, r) = if o.clip == 0 { (o.x, o.x + o.w) } else { (o.x.max(c.x0), (o.x + o.w).min(c.x1)) };
                (l, r, o.y - o.h * 0.55, o.y, o.b as usize)
            })
            .filter(|o| o.1 > o.0)
            .collect();
        let lids: Vec<_> = list.iter().filter(|i| lid(t, **i)).copied().collect();
        for i in list.iter().filter(|i| lids.last().is_some_and(|l| *l > **i)) {
            let o = &t.ops[*i as usize];
            let (x, m) = (o.x + o.w / 2.0, o.y - o.h * 0.3);
            if o.kind == Kind::Text && o.y >= y && o.y < y + 256.0 && lids.iter().any(|l| {
                let p = &t.ops[*l as usize];
                l > i && x > p.x && x < p.x + p.w && m > p.y && m < p.y + p.h
            }) {
                under += o.b as usize;
            }
        }
        // Bands hold a few hundred pieces at most; beyond that a sample is enough.
        for (i, a) in ops.iter().enumerate().take(600) {
            for b in ops[i + 1..].iter().take(600) {
                let w = a.1.min(b.1) - a.0.max(b.0);
                let h = a.3.min(b.3) - a.2.max(b.2);
                if w > 4.0 && h > 3.0 {
                    n += a.4.min(b.4);
                    break;
                }
            }
        }
        y += 256.0;
    }
    (n, under)
}

/// Whether nothing shows through it.
fn lid(t: &Tape, i: u32) -> bool {
    let o = &t.ops[i as usize];
    match o.kind {
        Kind::Pic => o.c == 0 && matches!(&t.pics[o.a as usize].src, Src::Url(_)) && t.pics[o.a as usize].tint.is_none() && o.w > 60.0 && o.h > 30.0,
        Kind::Box => t.decos.get(o.a as usize).is_some_and(|d| d.bg >> 24 == 255 && !d.grad),
        Kind::Text => false,
    }
}

fn is_complex(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0x0900..=0x109F | 0x1780..=0x17FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC)
}

pub fn judge(doc: &Doc, f: &Facts, i: &Input) -> Verdict {
    let no = |s: &str| Verdict::No(s.into());
    let meta = |k: u32, name: &str| doc.kids(doc.head).find(|n| doc.n(*n).tag == a::META && doc.attr(*n, k) == Some(name)).and_then(|n| doc.attr(n, a::CONTENT));

    // Told by the source alone.
    if f.password {
        return no("it asks for a password");
    }
    if f.frames >= 100 {
        return no("it is made of frames");
    }
    if matches!(i.status, 401 | 403 | 429 | 503) {
        return no("the site refused or checks for a full browser");
    }
    if let Some(k) = meta(a::PROPERTY, "og:type").filter(|t| t.starts_with("video")) {
        let _ = k;
        return no("it is a video page");
    }
    if f.shadows > 3 && !i.partial && f.shown < 2500 {
        return no("its parts are built with shadow roots");
    }
    let sign_in = |n: u32| doc.n(n).tag == a::INPUT && doc.attr(n, a::TYPE) == Some("email");
    if f.typing > 0 && f.shown < 500 && doc.below(doc.body).any(sign_in) {
        return no("it asks to sign in");
    }
    // A long article with a comment form under it is still an article.
    if f.typing >= 6 && f.shown < f.typing * 600 {
        return no("it is a form to fill in");
    }
    if f.complex * 25 > f.shown {
        return no("its script needs letters that join or change order");
    }
    if i.partial {
        // Too early to miss what may still come.
        return Verdict::Yes;
    }
    let shell = ["root", "app", "__next", "__nuxt", "app-root", "main-app", "react-root", "svelte"].iter().any(|s| {
        doc.atom(s).is_some_and(|k| doc.below(doc.body).any(|n| (doc.n(n).id == k || doc.n(n).tag == k) && doc.n(n).first == NIL))
    });
    if shell && f.shown < 600 {
        return no("a script has to fill it first");
    }
    let has_script = f.scripts > 0 && (f.script_bytes > 2000 || f.scripts > 2);
    // A page that sends itself on has nothing to read.
    if f.shown < 160 && doc.attrs(doc.body).any(|(k, _)| doc.name(k) == "onload") {
        return no("it only leads on to another page");
    }
    if has_script && f.shown < 400 || f.scripts > 0 && f.shown < 160 {
        return no("there is almost nothing on it without its scripts");
    }
    if f.shown < 2500 && f.scripts > 0 && doc.below(HTML).any(|n| doc.n(n).tag == a::TEXT && asks_for_scripts(doc.text(n))) {
        return no("it says it needs scripts");
    }
    // What the usual start of an application says, however much came with it.
    if f.scripts > 0 && doc.below(HTML).any(|n| doc.n(n).tag == a::TEXT && (doc.text(n).contains("enable JavaScript to run this app") || doc.text(n).len() < 300 && doc.text(n).to_ascii_lowercase().contains("must enable javascript"))) {
        return no("it says it needs scripts");
    }
    if f.waiting >= 4 {
        return no("parts of it are still empty until a script fills them");
    }
    if f.script_bytes > 600_000 && f.shown < 6000 {
        return no("it is an application, not a page to read");
    }
    if f.canvases > 0 && f.shown < 3000 {
        return no("it is drawn by a script");
    }
    if f.videos >= 4 && f.shown < f.videos * 2500 {
        return no("it is mostly videos");
    }
    if (f.videos > 0 || f.frames > 0) && f.shown < 1000 {
        return no("its main part is a player or another page");
    }
    if f.custom_kinds >= 12 && f.custom > 60 {
        return no("it is built from script components");
    }
    // An application is mostly things to press.
    if f.controls > 25 && f.shown < f.controls * 160 {
        return no("it is an application, not a page to read");
    }

    // Told by the result.
    if f.source > 400 && f.shown * 4 < f.source && f.scripts > 0 {
        return no("most of its text stays hidden without its scripts");
    }
    if f.veiled {
        return no("its heading stays hidden without its scripts");
    }
    if f.lettered > 60 {
        return no("its drawings have words in them");
    }
    if f.shreds > 30 && f.shreds * 40 > f.shown {
        return no("the layout did not come out right: columns are too narrow");
    }
    if f.faint > 60 && f.faint * 12 > f.shown {
        return no("the layout did not come out right: text does not stand out from its background");
    }
    if f.piled > 60 && f.piled * 25 > f.shown {
        return no("the layout did not come out right: text lies on text");
    }
    if f.lost > 200 && f.lost * 4 > f.shown {
        return no("the layout did not come out right: text is cut off");
    }
    Verdict::Yes
}

/// "Please enable JavaScript to continue" and the like.
fn asks_for_scripts(t: &str) -> bool {
    if t.len() > 600 {
        return false;
    }
    let t = t.to_ascii_lowercase();
    t.contains("javascript") && ["enable", "require", "need", "disabled", "not available", "turn on", "without"].iter().any(|w| t.contains(w))
}

fn waits(doc: &Doc, n: u32) -> bool {
    let c = doc.attr(n, a::CLASS).unwrap_or("");
    doc.n(n).first == NIL && ["skeleton", "Skeleton", "shimmer", "placeholder-glow", "animate-pulse"].iter().any(|w| c.contains(w)) || doc.name(doc.n(n).tag) == "include-fragment"
}

fn shreds(t: &Tape) -> usize {
    let mut n = 0;
    let mut run = 0;
    let mut last = (0.0, 0.0);
    for o in t.ops.iter().filter(|o| o.kind == Kind::Text && o.w > 0.0) {
        let s = t.text_of(o).trim();
        let small = s.chars().count() <= 2 && s.chars().all(char::is_alphabetic) && s.is_ascii();
        run = if small && o.x == last.0 && o.y > last.1 { run + 1 } else { 0 };
        n += usize::from(run > 3);
        last = (o.x, o.y);
    }
    n
}

/// Characters in the `<text>` parts of a drawing.
fn svg_words(s: &str) -> usize {
    let mut n = 0;
    let mut rest = s;
    while let Some(i) = rest.find("<text") {
        rest = &rest[i + 5..];
        let e = rest.find("</text").unwrap_or(rest.len());
        // The first `>` closes the opening tag itself.
        let mut tag = true;
        for c in rest[..e].chars() {
            match c {
                '<' => tag = true,
                '>' => tag = false,
                c => n += usize::from(!tag && !c.is_whitespace()),
            }
        }
        rest = &rest[e..];
    }
    n
}

/// Characters of text on a box of nearly the same colour.
fn faint(t: &Tape) -> usize {
    let light = |c: u32| {
        let p = |s: u32| ((c >> s & 255) as f32 / 255.0).powf(2.2);
        p(16) * 0.2126 + p(8) * 0.7152 + p(0) * 0.0722
    };
    let mut list = Vec::new();
    let mut n = 0;
    let mut y = 0.0;
    while y < t.h {
        t.within(y, y + 256.0, &mut list);
        // Only large boxes: a button that came out wrong does not spoil a page.
        let mut big: Vec<&crate::tape::Op> = Vec::new();
        for i in &list {
            let o = &t.ops[*i as usize];
            if o.kind != Kind::Text {
                if o.w > 60.0 && o.h > 14.0 && (o.kind == Kind::Pic || lid(t, *i)) {
                    big.push(o);
                }
                continue;
            }
            if o.y < y || o.y >= y + 256.0 || o.b < 2 {
                continue;
            }
            let (x, m) = (o.x + o.w / 2.0, o.y - o.h * 0.3);
            let under = big.iter().rev().find(|p| x > p.x && x < p.x + p.w && m > p.y && m < p.y + p.h);
            let Some(b) = under.filter(|b| b.kind == Kind::Box) else { continue };
            let (a, b) = (light(t.looks[o.c as usize].color), light(t.decos[b.a as usize].bg));
            if (a.max(b) + 0.05) / (a.min(b) + 0.05) < 1.25 {
                n += o.b as usize;
            }
        }
        y += 256.0;
    }
    n
}
