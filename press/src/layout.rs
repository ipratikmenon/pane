//! Layout writes straight to the tape. There is no tree of boxes in between: a part is laid out at
//! some place, and when its real place is known the slice of tape it wrote is moved there.

mod boxes;

use crate::css::Env;
use crate::html::{a, Doc, Map, NIL};
use crate::cascade::Styled;
use crate::style::*;
use crate::tape::*;
use crate::text::{self, FontId};
use crate::url;

/// Positive and negative margins that are collapsing together.
#[derive(Clone, Copy, Default, Debug)]
pub struct Mg(f32, f32);
impl Mg {
    fn add(self, m: f32) -> Self {
        Mg(self.0.max(m), self.1.min(m))
    }
    fn with(self, o: Mg) -> Self {
        Mg(self.0.max(o.0), self.1.min(o.1))
    }
    fn sum(self) -> f32 {
        self.0 + self.1
    }
}

/// A place on every list the layout writes, to move or drop what came after it.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    ops: usize,
    text: usize,
    clips: usize,
    abs: usize,
    marks: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Out {
    pub h: f32,
    /// First baseline, from the top.
    pub base: Option<f32>,
    /// Baseline of the last line, for blocks inside a line.
    pub last: Option<f32>,
    mb: Mg,
    /// How many ops at the start are the box's own background.
    deco: usize,
}

#[derive(Clone, Copy, Debug)]
struct Flt {
    left: bool,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
}

/// Floats that push lines aside.
#[derive(Default)]
pub struct Flow(Vec<Flt>);

impl Flow {
    fn room(&self, y: f32, h: f32, x0: f32, x1: f32) -> (f32, f32) {
        let (mut l, mut r) = (x0, x1);
        for f in &self.0 {
            if f.y0 < y + h.max(0.1) && f.y1 > y + 0.01 && f.x1 > x0 && f.x0 < x1 {
                if f.left { l = l.max(f.x1) } else { r = r.min(f.x0) }
            }
        }
        (l, r.max(l))
    }
    /// The next lower edge of a float.
    fn next(&self, y: f32) -> Option<f32> {
        self.0.iter().map(|f| f.y1).filter(|b| *b > y + 0.01).min_by(f32::total_cmp)
    }
    fn below(&self, c: Clear, y: f32) -> f32 {
        self.0.iter().filter(|f| c == Clear::Both || f.left == (c == Clear::Left)).fold(y, |y, f| y.max(f.y1))
    }
}

/// A block, or a run of text and inline elements.
#[derive(Debug, Clone)]
pub(crate) enum Kid {
    Box(u32),
    Run(Vec<u32>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sk {
    Text,
    Atom,
    Open,
    Close,
    Br,
    Float,
    Abs,
}

/// A piece of a line that is never broken inside.
#[derive(Clone, Copy, Debug)]
struct Seg {
    k: Sk,
    st: u32,
    node: u32,
    /// Range in the run's text.
    a: u32,
    b: u32,
    w: f32,
    /// The narrowest it can be.
    min: f32,
    /// Space before it, dropped at the start of a line.
    pre: f32,
    /// A line may start here.
    brk: bool,
    font: FontId,
    link: u16,
    raise: f32,
}

struct Pend {
    node: u32,
    x: f32,
    y: f32,
    link: u16,
}

pub struct Lay<'a> {
    pub doc: &'a Doc<'a>,
    pub st: &'a Styled,
    pub env: &'a Env,
    pub base: &'a str,
    /// Natural sizes of the pictures known so far.
    pub sizes: &'a Map<String, (f32, f32)>,
    pub tape: Tape,
    link: u16,
    fonts: Vec<Option<FontId>>,
    mm: Vec<(f32, f32)>,
    blocky: Vec<u8>,
    abs: Vec<Pend>,
    marks: Vec<(u32, f32)>,
    looks: Map<(u32, FontId), u16>,
    decos: Map<(u32, u8), u32>,
    link_no: Map<u32, u16>,
    nums: Map<u32, i32>,
    /// Borders of the next box that a neighbour already draws.
    pub(crate) shared_edges: u8,
    pub(crate) redo: u32,
    /// First-line space for a list mark inside the text.
    lead: f32,
    depth: u32,
    /// Characters the page has but does not show, for the check afterwards.
    pub hidden_chars: usize,
    pub shown_chars: usize,
    pub lost_chars: usize,
}

const NAN2: (f32, f32) = (f32::NAN, f32::NAN);

impl<'a> Lay<'a> {
    pub fn new(doc: &'a Doc<'a>, st: &'a Styled, env: &'a Env, base: &'a str, sizes: &'a Map<String, (f32, f32)>) -> Self {
        let mut tape = Tape::default();
        tape.clips.push(Clip { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0, up: 0 });
        Lay {
            doc,
            st,
            env,
            base,
            sizes,
            tape,
            link: 0,
            fonts: vec![None; st.list.len()],
            mm: vec![NAN2; doc.nodes.len()],
            blocky: vec![0; doc.nodes.len()],
            abs: Vec::new(),
            marks: Vec::new(),
            looks: Map::default(),
            decos: Map::default(),
            link_no: Map::default(),
            nums: Map::default(),
            shared_edges: 0,
            redo: 0,
            lead: 0.0,
            depth: 0,
            hidden_chars: 0,
            shown_chars: 0,
            lost_chars: 0,
        }
    }

    pub fn page(&mut self) {
        let html = self.style(crate::html::HTML);
        let body = self.style(self.doc.body);
        let w = self.env.w;
        let mut flow = Flow::default();
        let o = self.boxed(crate::html::HTML, 0.0, 0.0, w, None, Some(self.env.h), &mut flow);
        let end = flow.0.iter().fold(o.h, |h, f| h.max(f.y1));
        // The first background of the two covers the whole view.
        let bg = if html.bg >> 24 != 0 { html.bg } else { body.bg };
        self.tape.bg = if bg >> 24 == 255 { bg } else { over(bg, if self.st.dark { 0xFF12_1212 } else { 0xFFFF_FFFF }) };
        self.tape.w = w;
        let pend = std::mem::take(&mut self.abs);
        let vh = self.env.h;
        let mut low = end;
        for p in pend {
            if p.node == u32::MAX {
                continue;
            }
            let fixed = self.style(p.node).pos == Position::Fixed;
            let m = self.mark();
            self.place_abs(&p, [0.0, 0.0, w, if fixed { vh } else { end.max(vh) }]);
            let (mut t, mut b) = (f32::MAX, 0f32);
            for o in &self.tape.ops[m.ops..] {
                t = t.min(o.y - if o.kind == Kind::Text { o.h } else { 0.0 });
                b = b.max(o.y + if o.kind == Kind::Text { 0.0 } else { o.h });
            }
            // A bar at the top belongs to the page. Anything else fixed over it is a notice whose
            // close button needs a script.
            if fixed && !(t < 40.0 && b - t < 220.0) {
                self.rewind(m);
            } else {
                low = low.max(b);
            }
        }
        let low = self.tape.ops.iter().filter(|o| o.clip == 0 && o.kind != Kind::Box).fold(low, |l, o| l.max(o.y + if o.kind == Kind::Pic { o.h } else { 0.0 }));
        self.tape.h = low.min(4_000_000.0);
        for (n, y) in std::mem::take(&mut self.marks) {
            if let Some(name) = self.doc.attr(n, a::ID).or(self.doc.attr(n, a::NAME)) {
                self.tape.marks.push((name.into(), y));
            }
        }
    }

    pub(crate) fn style(&self, n: u32) -> &'a Style {
        &self.st.list[self.st.of[n as usize] as usize]
    }

    fn sty(&self, i: u32) -> &'a Style {
        &self.st.list[i as usize]
    }

    fn font(&mut self, st: u32) -> FontId {
        if let Some(f) = self.fonts[st as usize] {
            return f;
        }
        let s = self.sty(st);
        let f = text::pick(self.st.strs.get(s.family), s.weight, s.italic);
        self.fonts[st as usize] = Some(f);
        f
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark { ops: self.tape.ops.len(), text: self.tape.text.len(), clips: self.tape.clips.len(), abs: self.abs.len(), marks: self.marks.len() }
    }

    /// Forgets everything written since the mark.
    fn rewind(&mut self, m: Mark) {
        self.tape.ops.truncate(m.ops);
        self.tape.text.truncate(m.text);
        self.tape.clips.truncate(m.clips);
        self.abs.truncate(m.abs);
        self.marks.truncate(m.marks);
    }

    pub(crate) fn shift(&mut self, m: Mark, dx: f32, dy: f32) {
        let end = self.mark();
        self.shift_part(m, end, dx, dy);
    }

    pub(crate) fn shift_part(&mut self, m: Mark, e: Mark, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for o in &mut self.tape.ops[m.ops..e.ops] {
            o.x += dx;
            o.y += dy;
        }
        for c in &mut self.tape.clips[m.clips..e.clips] {
            c.x0 += dx;
            c.x1 += dx;
            c.y0 += dy;
            c.y1 += dy;
        }
        for p in &mut self.abs[m.abs..e.abs] {
            p.x += dx;
            p.y += dy;
        }
        for k in &mut self.marks[m.marks..e.marks] {
            k.1 += dy;
        }
    }

    /// Takes back a part in the middle of the tape, when it has to be made again elsewhere.
    pub(crate) fn void(&mut self, m: Mark, e: Mark) {
        for o in &mut self.tape.ops[m.ops..e.ops] {
            o.kind = Kind::Box;
            o.h = 0.0;
            o.w = 0.0;
            o.a = u32::MAX;
            o.link = 0;
        }
        let blank = "\u{1}".repeat(e.text - m.text);
        self.tape.text.replace_range(m.text..e.text, &blank);
        for p in &mut self.abs[m.abs..e.abs] {
            p.node = NIL;
        }
    }

    pub(crate) fn stretch(&mut self, m: Mark, deco: usize, h: f32) {
        for o in &mut self.tape.ops[m.ops..m.ops + deco] {
            o.h = h;
        }
    }

    // ---- what kind of thing is it ----

    fn is_replaced(&self, n: u32) -> bool {
        match self.doc.n(n).tag {
            a::IMG | a::SVG | a::VIDEO | a::CANVAS | a::IFRAME | a::EMBED | a::TEXTAREA | a::SELECT | a::INPUT | a::AUDIO => true,
            a::OBJECT => self.doc.n(n).first == NIL,
            _ => false,
        }
    }

    fn is_out(&self, n: u32) -> bool {
        matches!(self.style(n).pos, Position::Absolute | Position::Fixed)
    }

    /// An inline element with a block inside behaves like a block here.
    fn is_blocky(&mut self, n: u32) -> bool {
        match self.style(n).display {
            Display::Inline => {}
            Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable => return false,
            _ => return true,
        }
        if self.blocky[n as usize] == 0 {
            let mut yes = false;
            for k in self.doc.kids(n) {
                let s = self.style(k);
                if self.doc.n(k).tag != a::TEXT && s.display != Display::None && s.float == Float::None && !self.is_out(k) && self.is_blocky(k) {
                    yes = true;
                    break;
                }
            }
            self.blocky[n as usize] = 1 + u8::from(yes);
        }
        self.blocky[n as usize] == 2
    }

    fn is_blank(&self, run: &[u32]) -> bool {
        run.iter().all(|k| self.doc.n(*k).tag == a::TEXT && !keeps_space(self.style(*k).white) && self.doc.text(*k).bytes().all(|c| c.is_ascii_whitespace()))
    }

    /// The children as blocks and runs. In flex and grid every element is an item of its own.
    pub(crate) fn kids(&mut self, n: u32, items: bool) -> Vec<Kid> {
        let mut out = Vec::new();
        let mut run = Vec::new();
        self.gather(n, items, &mut out, &mut run);
        if !run.is_empty() && !self.is_blank(&run) {
            out.push(Kid::Run(run));
        }
        out
    }

    fn gather(&mut self, n: u32, items: bool, out: &mut Vec<Kid>, run: &mut Vec<u32>) {
        let shut = self.doc.n(n).tag == a::DETAILS && !self.doc.has(n, a::OPEN);
        for k in self.doc.kids(n) {
            let s = self.style(k);
            if shut && self.doc.n(k).tag == a::TEXT {
                continue;
            }
            if self.doc.n(k).tag != a::TEXT {
                if s.display == Display::None {
                    self.hidden_chars += 1;
                    continue;
                }
                if s.display == Display::Contents {
                    self.gather(k, items, out, run);
                    continue;
                }
                let aside = s.float != Float::None || self.is_out(k);
                let real = !run.is_empty() && !self.is_blank(run);
                if items || (aside && !real) || (!aside && self.is_blocky(k)) {
                    if real {
                        out.push(Kid::Run(std::mem::take(run)));
                    } else if !aside || items {
                        run.clear();
                    }
                    out.push(Kid::Box(k));
                    continue;
                }
            }
            run.push(k);
        }
    }

    // ---- intrinsic widths ----

    fn edges(&self, s: &Style, cw: f32) -> f32 {
        s.p[1].px(cw) + s.p[3].px(cw) + s.border(1) + s.border(3)
    }

    /// Narrowest and widest useful width of the border box.
    pub(crate) fn min_max(&mut self, n: u32) -> (f32, f32) {
        let c = self.mm[n as usize];
        if !c.0.is_nan() {
            return c;
        }
        self.depth += 1;
        let s = self.style(n);
        let e = self.edges(s, 0.0);
        let add = if s.border_box { 0.0 } else { e };
        let mut r = match s.w {
            // A table is never narrower than what is in it, whatever it says.
            Len::Px(w) if matches!(s.display, Display::Table | Display::InlineTable) => {
                let w = (w + add).max(e).max(self.content_mm(n, s).0 + e);
                (w, w)
            }
            Len::Px(w) => ((w + add).max(e), (w + add).max(e)),
            _ if self.depth > 300 => (0.0, 0.0),
            w => {
                let (lo, hi) = if self.is_replaced(n) {
                    let (w2, h) = self.natural(n);
                    let w = match (s.h, s.w) {
                        // The height decides the width of a picture with a known shape.
                        (Len::Px(hh), Len::Auto) if h > 0.0 => w2 * hh / h,
                        _ => w2,
                    };
                    // A picture that takes a share of its box can shrink with it.
                    (if matches!(s.maxw, Len::Pct(_)) || matches!(w_kind(s.w), 1) { 0.0 } else { w }, w)
                } else {
                    self.content_mm(n, s)
                };
                if w == Len::MinC { (lo + e, lo + e) } else if w == Len::MaxC { (hi + e, hi + e) } else { (lo + e, hi + e) }
            }
        };
        if let Len::Px(m) = s.maxw {
            r = (r.0.min(m + add), r.1.min(m + add));
        }
        if let Len::Px(m) = s.minw {
            r = (r.0.max(m + add), r.1.max(m + add));
        }
        self.depth -= 1;
        self.mm[n as usize] = r;
        r
    }

    /// With margins.
    fn outer_mm(&mut self, n: u32) -> (f32, f32) {
        let s = self.style(n);
        let m = s.m[1].px(0.0) + s.m[3].px(0.0);
        let (a, b) = self.min_max(n);
        (a + m, b + m)
    }

    pub(crate) fn kid_mm(&mut self, k: &Kid, st: u32) -> (f32, f32) {
        match k {
            Kid::Box(n) => self.outer_mm(*n),
            Kid::Run(r) => self.run_mm(r, st),
        }
    }

    fn content_mm(&mut self, n: u32, s: &Style) -> (f32, f32) {
        let me = self.st.of[n as usize];
        match s.display {
            Display::Flex | Display::InlineFlex => {
                let kids = self.kids(n, true);
                let row = matches!(s.dir, Dir::Row | Dir::RowReverse);
                let gap = s.gap[1].px(0.0);
                let (mut lo, mut hi, mut c) = (0f32, 0f32, 0);
                for k in &kids {
                    if let Kid::Box(b) = k {
                        if self.is_out(*b) {
                            continue;
                        }
                    }
                    let (a, mut b) = self.kid_mm(k, me);
                    if let (Kid::Box(b2), true) = (k, row) {
                        if let Len::Px(p) = self.style(*b2).basis {
                            b = b.max(p).max(a);
                        }
                    }
                    if row {
                        lo = if s.wrap == Wrap::No { lo + a } else { lo.max(a) };
                        hi += b;
                        c += 1;
                    } else {
                        lo = lo.max(a);
                        hi = hi.max(b);
                    }
                }
                let g = (c as f32 - 1.0).max(0.0) * gap;
                (lo + if s.wrap == Wrap::No { g } else { 0.0 }, hi + g)
            }
            Display::Grid | Display::InlineGrid => self.grid_mm(n, s),
            Display::Table | Display::InlineTable => self.table_mm(n, s),
            _ => {
                let kids = self.kids(n, false);
                let (mut lo, mut hi, mut fl) = (0f32, 0f32, 0f32);
                for k in &kids {
                    let (mut a, mut b) = self.kid_mm(k, me);
                    if let Kid::Box(x) = k {
                        if self.is_out(*x) {
                            continue;
                        }
                        let ks = self.style(*x);
                        if ks.float != Float::None {
                            if ks.clear != Clear::None {
                                fl = 0.0;
                            }
                            fl += b;
                            b = fl;
                        } else if ks.clear != Clear::None {
                            fl = 0.0;
                        } else {
                            b += fl;
                        }
                    } else {
                        let i = s.indent.px(0.0).max(0.0);
                        a += i;
                        b += i + fl;
                    }
                    lo = lo.max(a);
                    hi = hi.max(b);
                }
                (lo, hi.max(lo))
            }
        }
    }

    fn run_mm(&mut self, run: &[u32], st: u32) -> (f32, f32) {
        let (_, segs) = self.segs(run, st, None);
        let (mut lo, mut hi, mut word, mut line) = (0f32, 0f32, 0f32, 0f32);
        for (i, s) in segs.iter().enumerate() {
            if s.brk || matches!(s.k, Sk::Br | Sk::Float) {
                lo = lo.max(word);
                word = 0.0;
            }
            match s.k {
                Sk::Br => {
                    hi = hi.max(line);
                    line = 0.0;
                }
                Sk::Abs => {}
                Sk::Float if self.style(s.node).clear != Clear::None => {
                    hi = hi.max(line);
                    line = s.w;
                    word = s.min;
                }
                _ => {
                    word += s.min + if s.brk { 0.0 } else { s.pre };
                    line += s.w + if i == 0 { 0.0 } else { s.pre };
                }
            }
        }
        // Rounded up a little: a sum of widths must still fit in itself.
        (lo.max(word) + 0.02, hi.max(line) + 0.02)
    }

    // ---- pictures ----

    /// Width and height of the content of a replaced element, before styles.
    fn natural(&mut self, n: u32) -> (f32, f32) {
        let d = self.doc;
        let em = self.style(n).size;
        let num = |k| d.attr(n, k).and_then(|v| {
            let v = v.trim();
            v.trim_end_matches("px").parse::<f32>().ok().or_else(|| v.strip_suffix("em").and_then(|v| v.parse::<f32>().ok()).map(|v| v * em))
        }).filter(|x| *x >= 0.0);
        match d.n(n).tag {
            a::IMG | a::INPUT if d.n(n).tag == a::IMG || d.attr(n, a::TYPE) == Some("image") => {
                let known = self.picture(n).and_then(|u| self.sizes.get(&u).copied()).filter(|s| s.0 > 0.0);
                match (num(a::WIDTH), num(a::HEIGHT), known) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some(k)) => (w, w * k.1 / k.0),
                    (None, Some(h), Some(k)) => (h * k.0 / k.1, h),
                    (_, _, Some(k)) => k,
                    (w, h, None) => (w.unwrap_or(0.0), h.unwrap_or(0.0)),
                }
            }
            a::SVG => {
                let vb = d.attrs(n).find(|x| d.name(x.0) == "viewbox").map(|x| x.1);
                let vb: Vec<f32> = vb.unwrap_or("").split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
                let r = if vb.len() == 4 && vb[3] > 0.0 { vb[2] / vb[3] } else { 2.0 };
                match (num(a::WIDTH), num(a::HEIGHT)) {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, w / r),
                    (None, Some(h)) => (h * r, h),
                    _ if vb.len() == 4 => (300.0, 300.0 / r),
                    _ => (300.0, 150.0),
                }
            }
            a::INPUT => {
                let s = self.style(n);
                match d.attr(n, a::TYPE).unwrap_or("text") {
                    "submit" | "button" | "reset" => {
                        let f = text::face(self.font(self.st.of[n as usize]));
                        (f.width(button_text(d, n), s.size, 0.0), f.line(s.size))
                    }
                    "checkbox" | "radio" => (13.0, 13.0),
                    _ => (num(a::SIZE).map_or(170.0, |c| c * s.size * 0.55), s.line_height((s.size * 1.2).max(15.0))),
                }
            }
            a::SELECT => {
                let s = self.style(n);
                let f = text::face(self.font(self.st.of[n as usize]));
                let w = d.below(n).filter(|o| d.n(*o).tag == a::OPTION).take(60).map(|o| f.width(d.all_text(o).trim(), s.size, 0.0)).fold(20.0, f32::max);
                (w, s.size * 1.2)
            }
            a::TEXTAREA => (num(a::COLS).map_or(182.0, |c| c * 7.3), num(a::ROWS).map_or(36.0, |r| r * 16.0)),
            a::AUDIO => (300.0, 54.0),
            _ => (num(a::WIDTH).unwrap_or(300.0), num(a::HEIGHT).unwrap_or(150.0)),
        }
    }

    /// The best address for an `<img>`.
    pub fn picture(&self, n: u32) -> Option<String> {
        let d = self.doc;
        let real = |s: &&str| !s.is_empty() && !s.starts_with("about:");
        // A placeholder that a script would replace: the real one waits in another attribute.
        let lazy = [a::DATA_SRC, a::DATA_LAZY_SRC, a::DATA_ORIGINAL].iter().find_map(|k| d.attr(n, *k)).filter(real);
        let src = d.attr(n, a::SRC).filter(real);
        let parent = d.n(n).parent;
        let mut set = None;
        if parent != NIL && d.n(parent).tag == a::PICTURE {
            for k in d.kids(parent) {
                if d.n(k).tag != a::SOURCE {
                    continue;
                }
                let ok = d.attr(k, a::MEDIA).is_none_or(|m| crate::css::media(m, self.env));
                let kind = d.attr(k, a::TYPE).is_none_or(|t| matches!(t, "image/webp" | "image/png" | "image/jpeg" | "image/gif" | "image/svg+xml" | "image/jpg"));
                if ok && kind {
                    set = d.attr(k, a::SRCSET).or(d.attr(k, a::DATA_SRCSET)).map(|s| (s, d.attr(k, a::SIZES)));
                    if set.is_some() {
                        break;
                    }
                }
            }
        }
        let set = set.or_else(|| d.attr(n, a::SRCSET).or(d.attr(n, a::DATA_SRCSET)).map(|s| (s, d.attr(n, a::SIZES))));
        let from_set = set.and_then(|(s, z)| self.best_of(s, z, n));
        let u = from_set.or_else(|| match (src, lazy) {
            (Some(s), Some(l)) if s.starts_with("data:") => Some(l.into()),
            (Some(s), _) => Some(s.into()),
            (None, l) => l.map(str::to_string),
        })?;
        Some(url::join(self.base, &u))
    }

    fn best_of(&self, set: &str, sizes: Option<&str>, n: u32) -> Option<String> {
        let u = Units { em: 16.0, rem: 16.0, vw: self.env.w, vh: self.env.h };
        let mut want = self.env.w;
        if let Some(z) = sizes {
            for one in commas(z) {
                let w = words(one).last().unwrap_or("");
                let q = one[..one.len() - w.len()].trim();
                if q.is_empty() || crate::css::media(q, self.env) {
                    want = len(w).map_or(want, |l| l.get(&u).px(self.env.w));
                    break;
                }
            }
        }
        if let Some(w) = self.doc.attr(n, a::WIDTH).and_then(|w| w.parse::<f32>().ok()).filter(|_| sizes.is_none_or(|s| s == "auto")) {
            want = w;
        }
        let want_px = want * self.env.scale;
        let mut best: Option<(f32, &str)> = None;
        let mut rest = set.trim();
        while !rest.is_empty() {
            // Addresses may hold commas: they end at a space.
            let e = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let u = rest[..e].trim_end_matches(',');
            let bare = rest[..e].ends_with(',');
            rest = rest[e..].trim_start();
            let mut d = "1x";
            if !bare {
                let e = rest.find(',').unwrap_or(rest.len());
                d = rest[..e].trim();
                rest = rest[e..].trim_start_matches(',').trim_start();
            }
            let k = d.split_whitespace().next().unwrap_or("1x");
            let v: f32 = k.trim_end_matches(['w', 'x', 'h']).parse().unwrap_or(1.0);
            let v = if k.ends_with('w') { v / want_px.max(1.0) } else { v / self.env.scale };
            // The smallest that is sharp enough, or else the largest.
            let better = match best {
                None => true,
                Some((b, _)) => if b < 0.95 { v > b } else { v >= 0.95 && v < b },
            };
            if better && !u.is_empty() {
                best = Some((v, u));
            }
        }
        best.map(|b| b.1.to_string())
    }

    fn pic(&mut self, src: Src, fill: Fill, tint: Option<u32>, wait: bool) -> u32 {
        let p = Pic { src, fill, tint, unsized_: wait };
        // The same icon is often used in a row.
        let from = self.tape.pics.len().saturating_sub(64);
        if let Some(i) = self.tape.pics[from..].iter().position(|q| *q == p) {
            return (from + i) as u32;
        }
        self.tape.pics.push(p);
        self.tape.pics.len() as u32 - 1
    }

    // ---- links ----

    fn link_of(&mut self, n: u32) -> Option<u16> {
        if let Some(l) = self.link_no.get(&n) {
            return Some(*l).filter(|l| *l != 0);
        }
        let d = self.doc;
        let l = match d.n(n).tag {
            a::A | a::AREA => d.attr(n, a::HREF).map(|h| {
                let h = h.trim();
                if h.get(..11).is_some_and(|x| x.eq_ignore_ascii_case("javascript:")) || (h == "#" && d.has(n, a::ROLE)) {
                    Link::More("this link runs a script")
                } else {
                    Link::Go(url::join(self.base, h))
                }
            }),
            a::SUMMARY => Some(Link::Toggle(d.n(n).parent)),
            a::BUTTON => Some(Link::More("this button needs a script")),
            a::INPUT | a::TEXTAREA | a::SELECT => Some(Link::More("this form needs typing")),
            a::VIDEO | a::AUDIO => Some(Link::More("this plays video or sound")),
            a::IFRAME | a::EMBED | a::OBJECT => Some(Link::More("this is another page inside the page")),
            a::CANVAS => Some(Link::More("this is drawn by a script")),
            _ => None,
        };
        let no = l.map_or(0, |l| {
            if let Some(i) = self.tape.links.last().filter(|x| **x == l) {
                let _ = i;
                return self.tape.links.len() as u16;
            }
            if self.tape.links.len() >= 65_000 {
                return 0;
            }
            self.tape.links.push(l);
            self.tape.links.len() as u16
        });
        self.link_no.insert(n, no);
        Some(no).filter(|l| *l != 0)
    }

    // ---- drawing ----

    pub(crate) fn seen(s: &Style) -> bool {
        s.visible && s.opacity > 0.02
    }

    fn look(&mut self, st: u32, font: FontId) -> u16 {
        if let Some(l) = self.looks.get(&(st, font)) {
            return *l;
        }
        let s = self.sty(st);
        let l = Look {
            color: s.faded(s.color),
            size: s.size,
            ls: s.ls,
            font,
            deco: s.deco,
            deco_color: s.faded(s.deco_color.unwrap_or(s.color)),
        };
        let i = self.tape.looks.iter().position(|x| *x == l).unwrap_or_else(|| {
            self.tape.looks.push(l);
            self.tape.looks.len() - 1
        });
        let i = i.min(65_535) as u16;
        self.looks.insert((st, font), i);
        i
    }

    pub(crate) fn op(&mut self, kind: Kind, x: f32, y: f32, w: f32, h: f32, a: u32) -> usize {
        self.tape.ops.push(Op { x, y, w, h, a, b: 0, c: 0, link: self.link, clip: 0, layer: 0, kind });
        self.tape.ops.len() - 1
    }

    /// Background, borders and background picture. Returns how many ops it took.
    pub(crate) fn deco(&mut self, st: u32, x: f32, y: f32, w: f32, h: f32) -> usize {
        let s = self.sty(st);
        let skip = std::mem::take(&mut self.shared_edges);
        if !Self::seen(s) {
            return 0;
        }
        let n0 = self.tape.ops.len();
        let has_border = (0..4).any(|i| s.border(i) > 0.0 && s.bc[i].unwrap_or(s.color) >> 24 != 0);
        let faded = s.mask != 0 && self.st.strs.get(s.mask) == "fade";
        if faded {
            return 0;
        }
        // A gradient in small tiles is a pattern of dots or lines; stretched over the box it would be wrong.
        let grad = s.grad.filter(|_| !s.bg_dim.iter().any(|l| matches!(l, Len::Px(p) if *p < 65.0)));
        let flat = if s.mask != 0 { 0 } else { s.bg };
        if flat >> 24 != 0 || has_border || grad.is_some() {
            let i = match self.decos.get(&(st, skip)) {
                Some(i) => *i,
                None => {
                    let r = |l: Len| match l {
                        // A share of the box, worked out while printing.
                        Len::Pct(p) => -p,
                        l => l.px(0.0),
                    };
                    let mut d = Deco { bg: s.faded(flat), radius: s.radius.map(r), dashed: s.dashed, ..Default::default() };
                    if let Some((a, b, down)) = grad {
                        d.grad = true;
                        d.across = !down;
                        // A see-through gradient lies over the colour below it.
                        d.bg = s.faded(over(a, s.bg));
                        d.bg2 = s.faded(over(b, s.bg));
                    }
                    for i in 0..4 {
                        if skip & (1 << i) == 0 {
                            d.bw[i] = s.border(i);
                            d.bc[i] = s.faded(s.bc[i].unwrap_or(s.color));
                        }
                    }
                    self.tape.decos.push(d);
                    let i = self.tape.decos.len() as u32 - 1;
                    self.decos.insert((st, skip), i);
                    i
                }
            };
            self.op(Kind::Box, x, y, w, h, i);
        }
        let img = if s.mask != 0 { s.mask } else { s.bg_img };
        if img != 0 {
            let u = url::join(self.base, self.st.strs.get(img));
            let fill = match s.bg_size {
                BgSize::Cover => Fill::Cover,
                BgSize::Contain => Fill::Contain,
                BgSize::Auto => {
                    let mut pct = 0;
                    let mut v = |i: usize, l: Len| match l {
                        Len::Pct(p) => {
                            pct |= 1 << i;
                            p
                        }
                        Len::Auto => -1.0,
                        l => l.px(if i & 1 == 0 { w } else { h }),
                    };
                    if s.mask != 0 {
                        Fill::Contain
                    } else {
                        Fill::Tile { w: v(0, s.bg_dim[0]), h: v(1, s.bg_dim[1]), x: v(2, s.bg_pos[0]), y: v(3, s.bg_pos[1]), pct, repeat: s.bg_repeat }
                    }
                }
            };
            let tint = (s.mask != 0).then(|| s.faded(s.bg));
            let p = self.pic(Src::Url(u), fill, tint, false);
            self.op(Kind::Pic, x, y, w, h, p);
        }
        self.tape.ops.len() - n0
    }

    /// A piece of text on a baseline.
    fn put_text(&mut self, t: &str, st: u32, font: FontId, x: f32, base: f32, w: f32) {
        let s = self.sty(st);
        let n = t.chars().filter(|c| !c.is_whitespace()).count();
        if !Self::seen(s) || s.size < 1.0 {
            self.hidden_chars += n;
            return;
        }
        self.shown_chars += n;
        let c = self.look(st, font);
        let a = self.tape.text.len() as u32;
        self.tape.text.push_str(t);
        let i = self.op(Kind::Text, x, base, w, s.size, a);
        let o = &mut self.tape.ops[i];
        o.b = t.len() as u32;
        o.c = c;
    }

    // ---- boxes ----

    /// The used width of a block-level box in a space of `cw`: border box, left margin.
    fn block_width(&mut self, n: u32, cw: f32) -> (f32, f32) {
        let s = self.style(n);
        let (ml, mr) = (s.m[3].of(Some(cw)), s.m[1].of(Some(cw)));
        let room = cw - ml.unwrap_or(0.0) - mr.unwrap_or(0.0);
        let table = matches!(s.display, Display::Table | Display::InlineTable);
        let w = self.width_in(n, cw, room, !table && !self.is_replaced(n));
        let free = cw - w - ml.unwrap_or(0.0) - mr.unwrap_or(0.0);
        let x = match (ml, mr) {
            (None, None) => (free / 2.0).max(0.0),
            (None, Some(_)) => free.max(0.0),
            (Some(l), _) => l,
        };
        (w, x)
    }

    /// Border-box width: as styled, or filling / fitting `room`.
    pub(crate) fn width_in(&mut self, n: u32, cw: f32, room: f32, fill: bool) -> f32 {
        let s = self.style(n);
        let e = self.edges(s, cw);
        let add = if s.border_box { 0.0 } else { e };
        let repl = self.is_replaced(n);
        let table = matches!(s.display, Display::Table | Display::InlineTable);
        let mut w = match s.w {
            Len::MinC => self.min_max(n).0,
            Len::MaxC => self.min_max(n).1,
            Len::Fit => {
                let (a, b) = self.min_max(n);
                b.min(room).max(a)
            }
            l => match l.of(Some(cw)) {
                Some(w) => (w + add).max(e),
                // A drawing with a shape but no size takes the room there is.
                None if self.doc.n(n).tag == a::SVG && s.h.is_auto() && self.doc.attr(n, a::WIDTH).is_none_or(|w| w.ends_with('%')) && self.doc.attr(n, a::HEIGHT).is_none() && room < 1e6 => room.max(e),
                None if repl => self.min_max(n).1,
                // A known height and shape give the width.
                None if s.ratio > 0.0 && matches!(s.h, Len::Px(_)) => s.h.px(0.0) * s.ratio + add,
                None if fill => room.max(e),
                None => {
                    let (a, b) = self.min_max(n);
                    b.min(room).max(a)
                }
            },
        };
        if let Some(m) = self.limit(n, s.maxw, cw) {
            w = w.min((m + add).max(e));
        }
        if let Some(m) = self.limit(n, s.minw, cw) {
            w = w.max(m + add);
        }
        if table {
            w = w.max(self.min_max(n).0);
        }
        w
    }

    fn limit(&mut self, n: u32, l: Len, cw: f32) -> Option<f32> {
        match l {
            Len::MinC => Some(self.min_max(n).0),
            Len::MaxC => Some(self.min_max(n).1),
            Len::Fit => {
                let (a, b) = self.min_max(n);
                Some(b.min(cw).max(a))
            }
            l => l.of(Some(cw)),
        }
    }

    /// The top margin that ends up outside the box, its first children's included.
    fn top_margin(&mut self, n: u32, cw: f32, depth: u8) -> Mg {
        let s = self.style(n);
        let mut m = Mg::default().add(s.m[0].px(cw));
        if depth > 40 || !self.opens_top(n, cw) {
            return m;
        }
        for k in self.kids(n, false) {
            match k {
                Kid::Box(k) if self.is_out(k) || self.style(k).float != Float::None => continue,
                Kid::Box(k) if self.style(k).clear == Clear::None => m = m.with(self.top_margin(k, cw, depth + 1)),
                _ => {}
            }
            break;
        }
        m
    }

    /// Whether the first child's margin passes through the top of this box.
    fn opens_top(&mut self, n: u32, cw: f32) -> bool {
        let s = self.style(n);
        s.p[0].px(cw) == 0.0 && s.border(0) == 0.0 && !self.is_root(n, s)
    }

    /// Whether the inside knows nothing of floats and margins outside.
    fn is_root(&self, n: u32, s: &Style) -> bool {
        !matches!(s.display, Display::Block | Display::ListItem | Display::Inline)
            || s.over[0] != Over::Visible
            || s.over[1] != Over::Visible
            || s.float != Float::None
            || self.is_out(n)
            || n == crate::html::HTML
            || self.is_replaced(n)
            || self.doc.n(n).tag == a::FIELDSET
            || self.doc.n(n).tag == a::BUTTON
    }

    /// Lays out an element with its border box at (`x`, `y`), `w` wide. `want` fixes the height;
    /// `cbh` is what percentages of height are measured in.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn boxed(&mut self, n: u32, x: f32, y: f32, w: f32, want: Option<f32>, cbh: Option<f32>, flow: &mut Flow) -> Out {
        let s = self.style(n);
        let st = self.st.of[n as usize];
        let nothing = Out { h: 0.0, base: None, last: None, mb: Mg::default(), deco: 0 };
        let tiny = |l: Len| matches!(l, Len::Px(p) if p <= 1.0);
        let unseen = s.over[0] != Over::Visible && tiny(s.w) && tiny(s.h) && !self.is_replaced(n);
        if self.depth > 300 || ((s.hidden_clip || unseen) && self.is_out(n)) {
            return nothing;
        }
        if s.hidden_clip || unseen {
            return Out { h: s.h.px(0.0), ..nothing };
        }
        self.depth += 1;
        let m = self.mark();
        let old_link = self.link;
        if let Some(l) = self.link_of(n) {
            self.link = l;
        }
        if self.doc.n(n).id != 0 || (self.doc.n(n).tag == a::A && self.doc.has(n, a::NAME)) {
            self.marks.push((n, y));
        }
        let (bt, br, bb, bl) = (s.border(0), s.border(1), s.border(2), s.border(3));
        let cbw = w;
        let p = [s.p[0].px(cbw), s.p[1].px(cbw), s.p[2].px(cbw), s.p[3].px(cbw)];
        let (cx, cy) = (x + bl + p[3], y + bt + p[0]);
        let cw = (w - bl - br - p[1] - p[3]).max(0.0);
        let ev = bt + bb + p[0] + p[2];
        let addv = if s.border_box { 0.0 } else { ev };
        // What would scroll inside its own frame is shown in full instead.
        let grows = matches!(s.over[1], Over::Auto | Over::Scroll) && n != crate::html::HTML;
        let mut fixed = want.or_else(|| s.h.of(cbh).map(|h| (h + addv).max(ev)));
        if fixed.is_none() && s.ratio > 0.0 && !self.is_replaced(n) {
            fixed = Some((w - if s.border_box { 0.0 } else { bl + br + p[1] + p[3] }) / s.ratio + addv);
        }
        let maxh = s.maxh.of(cbh).map(|h| h + addv);
        let minh = s.minh.of(cbh).map_or(0.0, |h| h + addv);
        if want.is_none() {
            if let (Some(f), Some(m)) = (fixed, maxh) {
                fixed = Some(f.min(m));
            }
            fixed = fixed.map(|f| f.max(minh));
        }
        let ch = fixed.map(|h| (h - ev).max(0.0));
        let deco = self.deco(st, x, y, w, 0.0);

        let mut own = Flow::default();
        let root = self.is_root(n, s);
        let (mut h, base, last);
        let mut tail = Mg::default();
        if self.is_replaced(n) {
            h = self.replaced(n, s, cx, cy, cw, ch, [bl + p[3], bt + p[0], br + p[1], bb + p[2]]);
            base = None;
            last = None;
        } else {
            match s.display {
                Display::Flex | Display::InlineFlex => {
                    let hint = if minh > ev { Some(minh - ev) } else { None };
                    (h, base) = self.flex(n, s, cx, cy, cw, ch, hint);
                    last = base;
                }
                Display::Grid | Display::InlineGrid => {
                    (h, base) = self.grid(n, s, cx, cy, cw, ch);
                    last = base;
                }
                Display::Table | Display::InlineTable => {
                    (h, base) = self.table(n, s, cx, cy, cw);
                    last = base;
                }
                _ => {
                    let open = self.opens_top(n, cbw);
                    let f = if root { &mut own } else { flow };
                    // An inline element around blocks is not what their height is a share of.
                    let ch = if s.display == Display::Inline { ch.or(cbh) } else { ch };
                    (h, base, last, tail) = self.blocks(n, cx, cy, cw, ch, f, open);
                    if root {
                        h = f.0.iter().fold(h + tail.sum(), |h, f| h.max(f.y1 - cy));
                        tail = Mg::default();
                    }
                }
            }
        }
        // The last margin leaves through the bottom of a box that is open there.
        let mut mb = Mg::default().add(s.m[2].px(cbw));
        if p[2] == 0.0 && bb == 0.0 && fixed.is_none() && !root {
            mb = mb.with(tail);
        } else {
            h += tail.sum();
        }
        let content = h + ev;
        h = match fixed {
            Some(f) if grows => f.max(content),
            Some(f) => f,
            None => {
                let c = content.max(minh);
                match maxh {
                    Some(m) if !grows => c.min(m.max(minh)),
                    _ => c,
                }
            }
        };
        self.stretch(m, deco, h);
        if s.display == Display::ListItem && s.marker != Marker::None {
            self.bullet(n, s, st, cx, base.map_or(cy + s.size, |b| cy + b));
        }

        // Children taken out of the flow find their place now that this box has a size.
        if s.pos != Position::Static {
            let mine: Vec<Pend> = self.abs.drain(m.abs..).collect();
            let rect = [x + bl, y + bt, x + w - br, y + h - bb];
            for p in mine {
                if p.node == NIL {
                    continue;
                }
                if self.style(p.node).pos == Position::Fixed {
                    self.abs.push(p);
                    continue;
                }
                let k = self.tape.ops.len();
                let z = self.style(p.node).z;
                self.place_abs(&p, rect);
                if z.is_some_and(|z| z < 0) {
                    // Behind the content, in front of the background.
                    let len = self.tape.ops.len() - k;
                    self.tape.ops[m.ops + deco..].rotate_right(len);
                }
            }
        }
        if s.over.iter().any(|o| *o != Over::Visible) && n != crate::html::HTML && n != self.doc.body {
            self.clip(m, deco, [x + bl, y + bt, x + w - br, y + h - bb]);
        }
        let (mut dx, mut dy) = (0.0, 0.0);
        if s.pos == Position::Relative {
            dx = s.inset[3].of(Some(cw)).or(s.inset[1].of(Some(cw)).map(|r| -r)).unwrap_or(0.0);
            dy = s.inset[0].of(cbh).or(s.inset[2].of(cbh).map(|b| -b)).unwrap_or(0.0);
        }
        dx += s.shift[0].px(w);
        dy += s.shift[1].px(h);
        self.shift(m, dx, dy);
        if s.pos != Position::Static {
            if let Some(z) = s.z.filter(|z| *z > 0) {
                let l = 3 + z.min(120) as i8;
                self.tape.ops[m.ops..].iter_mut().for_each(|o| o.layer = o.layer.max(l));
            }
        }
        self.link = old_link;
        self.depth -= 1;
        Out { h, base: base.map(|b| b + bt + p[0]), last: last.map(|b| b + bt + p[0]), mb, deco }
    }

    fn clip(&mut self, m: Mark, deco: usize, r: [f32; 4]) {
        let out = |o: &Op| match o.kind {
            Kind::Text => o.x + o.w > r[2] + 1.0 || o.x < r[0] - 1.0 || o.y > r[3] + o.h * 0.3 || o.y - o.h < r[1] - o.h * 0.4,
            _ => o.x + o.w > r[2] + 0.5 || o.x < r[0] - 0.5 || o.y + o.h > r[3] + 0.5 || o.y < r[1] - 0.5,
        };
        if !self.tape.ops[m.ops + deco..].iter().any(out) || self.tape.clips.len() >= 65_000 {
            return;
        }
        let i = self.tape.clips.len() as u16;
        for c in &mut self.tape.clips[m.clips..] {
            if c.up == 0 {
                c.up = i;
            }
        }
        self.tape.clips.push(Clip { x0: r[0], y0: r[1], x1: r[2], y1: r[3], up: 0 });
        for o in &mut self.tape.ops[m.ops + deco..] {
            if o.clip == 0 {
                o.clip = i;
            }
            if o.kind == Kind::Text && (o.x > r[2] || o.y - o.h * 0.5 > r[3] || o.x + o.w < r[0] || o.y < r[1]) {
                self.lost_chars += o.b as usize;
            }
        }
    }

    fn place_abs(&mut self, p: &Pend, r: [f32; 4]) {
        let n = p.node;
        if n == NIL {
            return;
        }
        let s = self.style(n);
        let mut r = r;
        let mut up = self.doc.n(n).parent;
        while up != NIL && self.style(up).display == Display::Inline {
            if self.style(up).pos != Position::Static {
                // It hangs on a piece of text, whose end is not known here: take the place where it starts.
                r = [p.x, p.y, p.x, p.y + self.style(up).size * 1.2];
                break;
            }
            up = self.doc.n(up).parent;
        }
        let (cw, ch) = ((r[2] - r[0]).max(0.0), (r[3] - r[1]).max(0.0));
        let i = [s.inset[0].of(Some(ch)), s.inset[1].of(Some(cw)), s.inset[2].of(Some(ch)), s.inset[3].of(Some(cw))];
        let mg = [s.m[0].of(Some(cw)), s.m[1].of(Some(cw)), s.m[2].of(Some(cw)), s.m[3].of(Some(cw))];
        let g = mg.map(|m| m.unwrap_or(0.0));
        let both = i[1].is_some() && i[3].is_some();
        let room = cw - i[1].unwrap_or(0.0) - i[3].unwrap_or(0.0) - g[1] - g[3];
        let w = self.width_in(n, cw, room, both);
        let want = match (i[0], i[2]) {
            (Some(t), Some(b)) if s.h.is_auto() && !self.is_replaced(n) => Some((ch - t - b - g[0] - g[2]).max(0.0)),
            _ => None,
        };
        let m = self.mark();
        let link = std::mem::replace(&mut self.link, p.link);
        let o = self.boxed(n, 0.0, 0.0, w, want, Some(ch), &mut Flow::default());
        self.link = link;
        let x = match (i[3], i[1]) {
            (Some(l), Some(_)) if mg[1].is_none() && mg[3].is_none() => r[0] + l + ((room - w) / 2.0).max(0.0),
            (Some(l), _) => r[0] + l + g[3],
            (None, Some(rt)) => r[2] - rt - w - g[1],
            _ => p.x + g[3],
        };
        let y = match (i[0], i[2]) {
            (Some(t), Some(b)) if mg[0].is_none() && mg[2].is_none() => r[1] + t + ((ch - t - b - o.h) / 2.0).max(0.0),
            (Some(t), _) => r[1] + t + g[0],
            (None, Some(b)) => r[3] - b - o.h - g[2],
            _ => p.y + g[0],
        };
        self.shift(m, x, y);
        if s.z.is_none_or(|z| z >= 0) {
            self.tape.ops[m.ops..].iter_mut().for_each(|o| o.layer = o.layer.max(2));
        }
    }

    fn bullet(&mut self, n: u32, s: &Style, st: u32, cx: f32, base: f32) {
        if !Self::seen(s) {
            return;
        }
        let em = s.size;
        let inside = s.marker_in;
        match s.marker {
            Marker::None => {}
            Marker::Disc | Marker::Circle | Marker::Square => {
                let r = (em * 0.36).max(3.0);
                let x = if inside { cx } else { cx - em * 0.55 - r };
                let c = s.faded(s.color);
                let mut d = Deco::default();
                match s.marker {
                    Marker::Circle => {
                        d.bw = [1.0; 4];
                        d.bc = [c; 4];
                    }
                    _ => d.bg = c,
                }
                if s.marker != Marker::Square {
                    d.radius = [-50.0; 4];
                }
                let i = self.tape.decos.iter().position(|x| *x == d).unwrap_or_else(|| {
                    self.tape.decos.push(d);
                    self.tape.decos.len() - 1
                });
                self.op(Kind::Box, x, base - em * 0.32 - r / 2.0, r, r, i as u32);
            }
            _ => {
                let t = format!("{}. ", number(self.number_of(n), s.marker));
                let f = self.font(st);
                let w = text::face(f).width(&t, em, 0.0);
                self.put_text(&t, st, f, if inside { cx } else { cx - w - em * 0.1 }, base, w);
            }
        }
    }

    fn number_of(&mut self, li: u32) -> i32 {
        if let Some(n) = self.nums.get(&li) {
            return *n;
        }
        let d = self.doc;
        let p = d.n(li).parent;
        let num = |n, k| d.attr(n, k).and_then(|v| v.trim().parse::<i32>().ok());
        let down = d.has(p, a::REVERSED);
        let items = |k: &u32| self.st.list[self.st.of[*k as usize] as usize].display == Display::ListItem;
        let mut i = num(p, a::START).unwrap_or(if down { d.kids(p).filter(items).count() as i32 } else { 1 });
        for k in d.kids(p) {
            if d.n(k).tag == a::TEXT || !items(&k) {
                continue;
            }
            i = num(k, a::VALUE).unwrap_or(i);
            self.nums.insert(k, i);
            i = i.saturating_add(if down { -1 } else { 1 });
        }
        self.nums.get(&li).copied().unwrap_or(1)
    }

    #[allow(clippy::too_many_arguments)]
    fn replaced(&mut self, n: u32, s: &Style, x: f32, y: f32, w: f32, ch: Option<f32>, e: [f32; 4]) -> f32 {
        let d = self.doc;
        let tag = d.n(n).tag;
        let nat = self.natural(n);
        let ratio = if s.ratio > 0.0 { s.ratio } else if nat.0 > 0.0 && nat.1 > 0.0 { nat.0 / nat.1 } else { 0.0 };
        let media = matches!(tag, a::IMG | a::SVG | a::VIDEO | a::CANVAS | a::IFRAME | a::EMBED | a::OBJECT);
        let h = ch.unwrap_or(if media && ratio > 0.0 && (tag != a::IFRAME || s.ratio > 0.0) { w / ratio } else { nat.1 });
        // A share of a known height gives the width of a drawing.
        let w = if tag == a::SVG && ratio > 0.0 && s.w.is_auto() && matches!(s.h, Len::Pct(_)) && ch.is_some() { w.min(h * ratio) } else { w };
        if !Self::seen(s) {
            return h;
        }
        let st = self.st.of[n as usize];
        match tag {
            a::IMG => {
                if let Some(u) = self.picture(n) {
                    let known = self.sizes.contains_key(&u);
                    // Until its size is known, the space it takes is a guess.
                    let sure = known || h > 0.0 && w > 0.0;
                    // Single dots are there to count readers.
                    let given = |k| d.attr(n, k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).is_some_and(|v| v <= 2.0);
                    if given(a::WIDTH) && given(a::HEIGHT) || sure && w <= 2.0 && h <= 2.0 {
                        return h;
                    }
                    let fill = match s.fit {
                        Fitting::Cover => Fill::Cover,
                        Fitting::Contain | Fitting::Down => Fill::Contain,
                        _ => Fill::Fill,
                    };
                    let p = self.pic(Src::Url(u), fill, None, !sure);
                    let i = self.op(Kind::Pic, x, y, w, h, p);
                    self.tape.ops[i].c = s.opacity_byte();
                }
            }
            a::SVG => {
                let mut t = tidy_svg(d.text(n));
                // A page that ends within its drawing may leave less than that.
                if !t.get(..4).is_some_and(|t| t.eq_ignore_ascii_case("<svg")) {
                    return h;
                }
                if !t.contains("xmlns=") {
                    t.insert_str(4, " xmlns=\"http://www.w3.org/2000/svg\"");
                }
                if t.contains("xlink:") && !t.contains("xmlns:xlink") {
                    t.insert_str(4, " xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
                }
                // Drawings take their colour from the text around them, and only here is it known.
                let hex = format!("#{:06x}", s.color & 0xFF_FFFF);
                if t.contains("var(") {
                    t = plain_vars(&t, &hex);
                }
                let above = self.doc.n(n).parent;
                let own = above != NIL && self.style(above).fill != s.fill;
                let mut paint = format!(" color=\"{hex}\"");
                let t = t.replace("currentColor", &hex).replace("currentcolor", &hex);
                let end = t.find('>').unwrap_or(4);
                let mut t = t;
                if let Some(f) = s.fill.filter(|_| own || !t[..end].contains(" fill=")) {
                    // A style sheet is stronger than what the drawing says itself.
                    if let Some(i) = t[..end].find(" fill=") {
                        t.replace_range(i..i + 6, " data-f=");
                    }
                    paint.push_str(&if f >> 24 == 0 { " fill=\"none\"".into() } else { format!(" fill=\"#{:06x}\" fill-opacity=\"{:.2}\"", f & 0xFF_FFFF, (f >> 24) as f32 / 255.0) });
                }
                t.insert_str(4, &paint);
                let p = self.pic(Src::Svg(t), Fill::Contain, None, false);
                let i = self.op(Kind::Pic, x, y, w, h, p);
                self.tape.ops[i].c = s.opacity_byte();
            }
            a::VIDEO | a::AUDIO | a::IFRAME | a::CANVAS | a::EMBED | a::OBJECT => {
                if w < 3.0 || h < 3.0 {
                    return h;
                }
                let bg = if tag == a::VIDEO { 0xFFA0_A4A8 } else { 0x1880_8080 };
                self.tape.decos.push(Deco { bg, bw: [0.0; 4], ..Default::default() });
                let i = self.tape.decos.len() as u32 - 1;
                self.op(Kind::Box, x, y, w, h, i);
                if let Some(p) = d.attr(n, a::POSTER) {
                    let p = self.pic(Src::Url(url::join(self.base, p)), Fill::Cover, None, false);
                    self.op(Kind::Pic, x, y, w, h, p);
                }
                let t = match tag {
                    a::VIDEO | a::AUDIO => "▶ Play in the full engine",
                    a::CANVAS => "Drawn by a script: open in the full engine",
                    _ => "Embedded page: open in the full engine",
                };
                let f = self.font(st);
                let f = if text::face(f).has('▶') { f } else { text::fallback('▶', f, 400, false) };
                let tw = text::face(f).width(t, s.size, 0.0);
                if tw < w && h > s.size * 1.5 {
                    self.put_text(t, st, f, x + (w - tw) / 2.0, y + h / 2.0 + s.size * 0.35, tw);
                }
            }
            _ => {
                let f = self.font(st);
                let kind = d.attr(n, a::TYPE).unwrap_or("");
                let own;
                let (t, middle): (&str, bool) = match tag {
                    a::SELECT => {
                        let o = d.below(n).filter(|o| d.n(*o).tag == a::OPTION);
                        let pick = o.clone_first(d);
                        own = pick.map_or(String::new(), |o| d.all_text(o).trim().to_string());
                        let tf = text::fallback('▾', f, 400, false);
                        self.put_text("▾", st, tf, x + w + 4.0, y + h / 2.0 + s.size * 0.35, s.size * 0.6);
                        (&own, false)
                    }
                    a::TEXTAREA => (if d.text(n).is_empty() { d.attr(n, a::PLACEHOLDER).unwrap_or("") } else { d.text(n) }, false),
                    _ if matches!(kind, "submit" | "button" | "reset") => (button_text(d, n), true),
                    _ if matches!(kind, "checkbox" | "radio") => (if d.has(n, a::CHECKED) { "✓" } else { "" }, true),
                    _ => (d.attr(n, a::VALUE).filter(|v| !v.is_empty()).or(d.attr(n, a::PLACEHOLDER)).unwrap_or(""), false),
                };
                let t: String = t.chars().take_while(|c| *c != '\n').take(300).collect();
                let f = t.chars().find(|c| !text::is_silent(*c) && !text::face(f).has(*c)).map_or(f, |c| text::fallback(c, f, s.weight, s.italic));
                let face = text::face(f);
                let mut t = &t[..];
                while face.width(t, s.size, 0.0) > w + 1.0 {
                    let Some((i, _)) = t.char_indices().last() else { break };
                    t = &t[..i];
                }
                let tw = face.width(t, s.size, 0.0);
                if !t.is_empty() {
                    let tx = if middle { x + (w - tw) / 2.0 } else { x };
                    let ty = if tag == a::TEXTAREA { y + s.size } else { y + h / 2.0 + (face.asc - face.desc) * s.size / 2.0 };
                    self.put_text(t, st, f, tx, ty, tw);
                }
                if self.tape.ops.last().is_none_or(|o| o.kind == Kind::Box) {
                    // An empty field still has to react to a click.
                    self.tape.decos.push(Deco::default());
                    let i = self.tape.decos.len() as u32 - 1;
                    self.op(Kind::Box, x - e[0], y - e[1], w + e[0] + e[2], h + e[1] + e[3], i);
                }
            }
        }
        h
    }

    // ---- block flow ----

    /// Children one under another. Gives the height without the last margin, first and last
    /// baseline, and that margin.
    #[allow(clippy::too_many_arguments)]
    fn blocks(&mut self, n: u32, x: f32, y: f32, w: f32, ch: Option<f32>, flow: &mut Flow, open: bool) -> (f32, Option<f32>, Option<f32>, Mg) {
        let me = self.st.of[n as usize];
        let s = self.style(n);
        let kids = self.kids(n, false);
        let mut at = y;
        let mut mg = Mg::default();
        let mut top = open;
        let (mut first, mut last) = (None, None);
        let centre = self.doc.n(n).tag == a::CENTER || self.doc.attr(n, a::ALIGN).is_some_and(|v| v.eq_ignore_ascii_case("center") || v.eq_ignore_ascii_case("middle"));
        if s.display == Display::ListItem && s.marker_in && s.marker != Marker::None {
            self.lead = s.size * 1.1;
        }
        for k in kids {
            match k {
                Kid::Run(r) => {
                    at += mg.sum();
                    mg = Mg::default();
                    top = false;
                    let (h, f, l) = self.lines(&r, me, x, at, w, flow, true);
                    first = first.or(f.map(|b| b + at - y));
                    last = l.map(|b| b + at - y).or(last);
                    at += h;
                }
                Kid::Box(k) => {
                    let ks = self.style(k);
                    if self.is_out(k) {
                        self.abs.push(Pend { node: k, x, y: at + mg.sum(), link: self.link });
                        continue;
                    }
                    if ks.float != Float::None {
                        self.float(k, x, at + mg.sum(), w, flow);
                        continue;
                    }
                    // The first margin was already counted by the box this is in.
                    let mt = if top { Mg::default() } else { self.top_margin(k, w, 0) };
                    let was_top = std::mem::take(&mut top);
                    mg = mg.with(mt);
                    let mut yy = at + mg.sum();
                    if ks.clear != Clear::None {
                        yy = flow.below(ks.clear, yy);
                    }
                    let (mut bw, mut bx) = self.block_width(k, w);
                    if self.is_root(k, ks) && !flow.0.is_empty() {
                        // It stands beside the floats, or under them when it does not fit.
                        loop {
                            let (l, r) = flow.room(yy, 1.0, x, x + w);
                            if l <= x && r >= x + w {
                                break;
                            }
                            let (ml, mr) = (ks.m[3].px(w), ks.m[1].px(w));
                            let room = r - l - if l > x { 0.0 } else { ml } - if r < x + w { 0.0 } else { mr };
                            let (need, _) = self.min_max(k);
                            let auto = ks.w.is_auto() && !self.is_replaced(k);
                            if (if auto { need } else { bw }) <= room + 0.5 {
                                bw = if auto { self.width_in(k, w, room, !matches!(ks.display, Display::Table)) } else { bw };
                                bx = (l - x).max(bx);
                                break;
                            }
                            match flow.next(yy) {
                                Some(n) => yy = n,
                                None => break,
                            }
                        }
                    }
                    if centre && bw < w && !ks.m[3].is_auto() {
                        bx = bx.max((w - bw) / 2.0);
                    }
                    let m = self.mark();
                    let o = self.boxed(k, x + bx, yy, bw, None, ch, flow);
                    let _ = m;
                    if o.h == 0.0 && o.base.is_none() && ks.clear == Clear::None {
                        // Empty: its margins melt together, and it leaves no trace.
                        mg = mg.with(o.mb);
                        top = was_top;
                        continue;
                    }
                    first = first.or(o.base.map(|b| b + yy - y));
                    last = o.last.map(|b| b + yy - y).or(last);
                    at = yy + o.h;
                    mg = o.mb;
                }
            }
        }
        self.lead = 0.0;
        (at - y, first, last, mg)
    }

    fn float(&mut self, n: u32, x: f32, y: f32, w: f32, flow: &mut Flow) {
        let s = self.style(n);
        let (ml, mr, mt, mb) = (s.m[3].px(w), s.m[1].px(w), s.m[0].px(w), s.m[2].px(w));
        let bw = self.width_in(n, w, w - ml - mr, false);
        let m = self.mark();
        let o = self.boxed(n, 0.0, 0.0, bw, None, None, &mut Flow::default());
        let left = s.float == Float::Left;
        let ow = bw + ml + mr;
        let mut y = flow.0.iter().fold(y, |y, f| y.max(f.y0));
        if s.clear != Clear::None {
            y = flow.below(s.clear, y);
        }
        let (mut l, mut r);
        loop {
            (l, r) = flow.room(y, o.h + mt + mb, x, x + w);
            if r - l >= ow - 0.5 {
                break;
            }
            match flow.next(y) {
                Some(n) => y = n,
                None => break,
            }
        }
        let fx = if left { l } else { r - ow };
        self.shift(m, fx + ml, y + mt);
        self.tape.ops[m.ops..].iter_mut().for_each(|o| o.layer = o.layer.max(1));
        if ow > 0.0 {
            flow.0.push(Flt { left, x0: fx, x1: fx + ow, y0: y, y1: y + mt + o.h + mb });
        }
    }

    // ---- lines ----

    /// Cuts a run into pieces. `room` is `None` when only its natural widths are wanted.
    fn segs(&mut self, run: &[u32], st: u32, room: Option<f32>) -> (String, Vec<Seg>) {
        let mut c = Cut { buf: String::new(), segs: Vec::new(), gap: None, held: false, brk: false, room, col: 0, up: st, raise: 0.0, glued: true };
        for n in run {
            self.cut(*n, &mut c);
        }
        (c.buf, c.segs)
    }

    fn cut(&mut self, n: u32, c: &mut Cut) {
        let d = self.doc;
        let s = self.style(n);
        let st = self.st.of[n as usize];
        let tag = d.n(n).tag;
        if tag == a::TEXT {
            return self.cut_text(d.text(n), st, c);
        }
        if s.display == Display::None {
            return;
        }
        let base = Seg { k: Sk::Br, st, node: n, a: 0, b: 0, w: 0.0, min: 0.0, pre: 0.0, brk: false, font: 0, link: self.link, raise: c.raise };
        match tag {
            a::BR => {
                c.segs.push(base);
                c.gap = None;
                c.glued = true;
                return;
            }
            a::WBR => {
                c.brk = true;
                return;
            }
            _ => {}
        }
        if self.is_out(n) || s.float != Float::None {
            let k = if self.is_out(n) { Sk::Abs } else { Sk::Float };
            let (min, w) = if k == Sk::Float { self.outer_mm(n) } else { (0.0, 0.0) };
            c.segs.push(Seg { k, a: w.to_bits(), min, w: if c.room.is_none() { w } else { 0.0 }, ..base });
            return;
        }
        if s.display == Display::Contents {
            for k in d.kids(n) {
                self.cut(k, c);
            }
            return;
        }
        let nowrap = self.sty(c.up).white == White::Nowrap;
        if s.display != Display::Inline || self.is_replaced(n) || self.is_blocky(n) {
            if s.hidden_clip {
                return;
            }
            let (min, max) = self.outer_mm(n);
            let w = match c.room {
                None => max,
                Some(r) => {
                    let m = s.m[1].px(r) + s.m[3].px(r);
                    self.width_in(n, r, r - m, false) + m
                }
            };
            let (pre, brk) = c.take();
            c.segs.push(Seg { k: Sk::Atom, w, min, pre, brk: brk && !nowrap, ..base });
            // Lines may also break on either side of a picture.
            c.brk = !nowrap;
            c.glued = false;
            return;
        }
        // An inline element.
        let old = self.link;
        if let Some(l) = self.link_of(n) {
            self.link = l;
        }
        let r = c.room.unwrap_or(0.0);
        let l = s.m[3].px(r) + s.border(3) + s.p[3].px(r);
        let e = s.m[1].px(r) + s.border(1) + s.p[1].px(r);
        let boxy = l != 0.0 || e != 0.0 || s.bg >> 24 != 0 || s.border(0) + s.border(2) > 0.0 || s.bg_img != 0 || s.grad.is_some() || d.n(n).id != 0 || (tag == a::A && d.has(n, a::NAME));
        if boxy {
            let (pre, brk) = c.take();
            c.segs.push(Seg { k: Sk::Open, w: l, min: l, pre, brk: brk && !nowrap, link: self.link, ..base });
        }
        let (raise, up) = (c.raise, c.up);
        let ps = self.sty(up);
        c.raise += match s.valign {
            VAlign::Sub => -ps.size * 0.2,
            VAlign::Super => ps.size * 0.34,
            VAlign::Px(p) => p,
            _ => 0.0,
        };
        c.up = st;
        for k in d.kids(n) {
            self.cut(k, c);
        }
        c.up = up;
        c.raise = raise;
        if boxy {
            c.segs.push(Seg { k: Sk::Close, w: e, min: e, link: self.link, ..base });
        }
        self.link = old;
    }

    fn cut_text(&mut self, t: &str, st: u32, c: &mut Cut) {
        let s = self.sty(st);
        if s.size <= 0.0 || text::is_icons(self.st.strs.get(s.family)) {
            return;
        }
        let font = self.font(st);
        let face = text::face(font);
        let keep = keeps_space(s.white);
        let nowrap = s.white == White::Nowrap;
        let space = face.width(" ", s.size, s.ls);
        let link = self.link;
        let raise = c.raise;
        let mut it = t.char_indices().peekable();
        while let Some(&(i, ch)) = it.peek() {
            let white = matches!(ch, ' ' | '\n' | '\t' | '\r' | '\u{C}');
            if white && !keep {
                it.next();
                if ch == '\n' && s.white == White::PreLine {
                    c.segs.push(Seg { k: Sk::Br, st, node: NIL, a: 0, b: 0, w: 0.0, min: 0.0, pre: 0.0, brk: false, font, link, raise });
                    c.gap = None;
                    c.glued = true;
                } else if !c.glued {
                    c.held = nowrap && (c.held || c.gap.is_none());
                    c.gap = c.gap.or(Some(space));
                }
                continue;
            }
            if keep && (ch == '\n' || ch == '\r') {
                it.next();
                if ch == '\n' {
                    c.segs.push(Seg { k: Sk::Br, st, node: NIL, a: 0, b: 0, w: 0.0, min: 0.0, pre: 0.0, brk: false, font, link, raise });
                    c.col = 0;
                    c.gap = None;
                    c.glued = true;
                }
                continue;
            }
            // One piece: up to a space, a hyphen, or a character that may stand at a line end.
            let a0 = c.buf.len();
            let mut w = 0.0;
            let mut use_font = font;
            let mut soft = false;
            let mut started = false;
            let _ = i;
            while let Some(&(_, ch)) = it.peek() {
                if matches!(ch, '\n' | '\r') || (!keep && matches!(ch, ' ' | '\t' | '\u{C}')) {
                    break;
                }
                if keep && matches!(ch, ' ' | '\t') {
                    // Spaces that count stay at the end of the word before them.
                    let k = if ch == '\t' { 8 - c.col % 8 } else { 1 };
                    for _ in 0..k {
                        c.buf.push(' ');
                    }
                    c.col += k;
                    w += space * k as f32;
                    it.next();
                    soft = true;
                    started = true;
                    if !it.peek().is_some_and(|x| matches!(x.1, ' ' | '\t')) {
                        break;
                    }
                    continue;
                }
                if matches!(ch, '\u{AD}' | '\u{200B}') {
                    it.next();
                    soft = true;
                    if started {
                        break;
                    }
                    continue;
                }
                let wide = is_wide(ch);
                if wide && started && !no_start(ch) {
                    soft = true;
                    break;
                }
                if ch == '/' && started && c.buf[a0..].len() > 14 {
                    // Long addresses get a chance to break.
                    soft = true;
                }
                // Another font for what this one lacks.
                let f = if text::is_silent(ch) || face.has(ch) { font } else { text::fallback(ch, font, s.weight, s.italic) };
                if f != use_font {
                    if started {
                        break;
                    }
                    use_font = f;
                }
                it.next();
                let from = c.buf.len();
                match s.case {
                    Case::Upper => c.buf.extend(ch.to_uppercase()),
                    Case::Lower => c.buf.extend(ch.to_lowercase()),
                    Case::Cap if !started && (c.glued || c.gap.is_some() || c.brk) => c.buf.extend(ch.to_uppercase()),
                    _ => c.buf.push(ch),
                }
                w += text::face(use_font).width(&c.buf[from..], s.size, s.ls);
                started = true;
                c.col += 1;
                if soft {
                    break;
                }
                if wide {
                    soft = true;
                    if !it.peek().is_some_and(|x| no_start(x.1)) {
                        break;
                    }
                    soft = false;
                    continue;
                }
                if matches!(ch, '-' | '\u{2010}' | '–' | '—') && c.buf.len() - a0 > 1 && it.peek().is_some_and(|x| x.1.is_alphanumeric()) {
                    soft = true;
                    break;
                }
            }
            if !started {
                c.brk |= soft;
                continue;
            }
            let mut a0 = a0;
            if c.gap.is_some() {
                // The space goes into the text too, so that joined pieces hold it.
                c.buf.insert(a0, ' ');
                a0 += 1;
            }
            let (pre, brk) = c.take();
            // Text that may break anywhere has no width it needs.
            let min = if s.breaks && room_breaks(s) { w.min(s.size) } else { w };
            c.segs.push(Seg { k: Sk::Text, st, node: NIL, a: a0 as u32, b: c.buf.len() as u32, w, min, pre, brk, font: use_font, link, raise });
            c.brk = soft && !nowrap;
            c.glued = false;
        }
    }

    /// Lays out a run of text and inline elements in lines.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn lines(&mut self, run: &[u32], st: u32, x: f32, y: f32, w: f32, flow: &mut Flow, allow_clamp: bool) -> (f32, Option<f32>, Option<f32>) {
        let s = self.sty(st);
        let (buf, mut segs) = self.segs(run, st, Some(w));
        let face = text::face(self.font(st));
        let lh = s.line_height(face.line(s.size));
        let mut at = y;
        let (mut first, mut last) = (None, None);
        let mut open: Vec<usize> = Vec::new();
        let mut i = 0;
        let mut count = 0;
        let mut lead = std::mem::take(&mut self.lead) + s.indent.px(w);
        let clamp = if allow_clamp && s.clamp > 0 && s.over[1] != Over::Visible { s.clamp as usize } else { usize::MAX };
        while i < segs.len() {
            let (mut l, mut r) = flow.room(at, lh, x, x + w);
            let mut used = lead;
            let mut any = false;
            let mut k = i;
            while k < segs.len() {
                match segs[k].k {
                    Sk::Br => {
                        k += 1;
                        any = true;
                        break;
                    }
                    Sk::Abs => {
                        self.abs.push(Pend { node: segs[k].node, x: l + used, y: at, link: segs[k].link });
                        k += 1;
                        continue;
                    }
                    Sk::Float => {
                        // Beside this line when it fits, under it when not.
                        let fits = !any || used + f32::from_bits(segs[k].a) <= r - l;
                        self.float(segs[k].node, x, if fits { at } else { at + lh }, w, flow);
                        (l, r) = flow.room(at, lh, x, x + w);
                        k += 1;
                        continue;
                    }
                    _ => {}
                }
                let mut e = k + 1;
                while e < segs.len() && !segs[e].brk && !matches!(segs[e].k, Sk::Br | Sk::Float | Sk::Abs) {
                    e += 1;
                }
                let gw: f32 = segs[k..e].iter().map(|s| s.w + s.pre).sum::<f32>() - if any { 0.0 } else { segs[k].pre };
                if used + gw > r - l + 0.05 {
                    if any {
                        break;
                    }
                    if (l > x || r < x + w) && flow.next(at).is_some() {
                        // The floats leave too little room: start under the next one.
                        at = flow.next(at).unwrap();
                        (l, r) = flow.room(at, lh, x, x + w);
                        continue;
                    }
                    let t = segs[k..e].iter().position(|g| g.k == Sk::Text && buf[g.a as usize..g.b as usize].chars().nth(1).is_some() && room_breaks(self.sty(g.st)));
                    if let Some(t) = t {
                        // A word longer than the line, cut where the line ends.
                        let mut have = used + segs[k..k + t].iter().map(|s| s.w + s.pre).sum::<f32>();
                        let g = segs[k + t];
                        let gs = self.sty(g.st);
                        let f = text::face(g.font);
                        let mut cut = g.a;
                        let mut part = 0.0;
                        for (o, ch) in buf[g.a as usize..g.b as usize].char_indices() {
                            let cw = f.width(ch.encode_utf8(&mut [0; 4]), gs.size, gs.ls);
                            if have + cw > r - l && (o > 0 || t > 0) {
                                cut = g.a + o as u32;
                                break;
                            }
                            have += cw;
                            part += cw;
                            cut = g.a + (o + ch.len_utf8()) as u32;
                        }
                        if cut == g.a {
                            segs[k + t].brk = true;
                            continue;
                        }
                        if cut < g.b {
                            segs[k + t] = Seg { b: cut, w: part, ..g };
                            segs.insert(k + t + 1, Seg { a: cut, w: g.w - part, pre: 0.0, brk: true, ..g });
                            continue;
                        }
                    }
                }
                used += gw;
                any = true;
                k = e;
            }
            if k == i {
                break;
            }
            count += 1;
            let more = count >= clamp && k < segs.len();
            let only_aside = !any;
            if only_aside {
                i = k;
                continue;
            }
            let (h, b) = self.line(&buf, &segs, i, k, &mut open, s, st, l, r, at, used, lead, more);
            first = first.or(Some(b + at - y));
            last = Some(b + at - y);
            at += h;
            lead = 0.0;
            i = k;
            if more {
                break;
            }
        }
        if count > 0 {
            self.tape.text.push('\n');
        }
        (at - y, first, last)
    }

    /// Writes one line and gives its height and baseline.
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, buf: &str, segs: &[Seg], i: usize, k: usize, open: &mut Vec<usize>, s: &Style, st: u32, l: f32, r: f32, y: f32, used: f32, lead: f32, more: bool) -> (f32, f32) {
        let room = r - l;
        let free = (room - used).max(0.0);
        let dx = match s.talign {
            TextAl::Center => free / 2.0,
            TextAl::Right | TextAl::End => free,
            _ => 0.0,
        };
        let sf = text::face(self.font(st));
        let extent = |f: &text::Face, s: &Style| {
            let (a, d) = ((f.asc * s.size).round(), (f.desc * s.size).round());
            let h = s.line_height(a + d + f.gap * s.size);
            let up = (h - a - d) / 2.0 + a;
            (up, h - up)
        };
        let (mut asc, mut desc) = extent(sf, s);
        // An empty line made of spacing only.
        if segs[i..k].iter().all(|g| g.k == Sk::Br && g.st != st) {
            (asc, desc) = extent(sf, s);
        }
        let boxes = open.len() + segs[i..k].iter().filter(|g| g.k == Sk::Open).count();
        let first_box = self.tape.ops.len();
        for _ in 0..boxes {
            self.op(Kind::Box, 0.0, 0.0, 0.0, 0.0, u32::MAX);
        }
        // First the heights.
        let mut atoms: Vec<(usize, Mark, Mark, f32, f32, f32)> = Vec::new();
        let mut tall = 0f32;
        let mut x = l + dx + lead;
        let mut start = true;
        for (j, g) in segs[i..k].iter().enumerate() {
            let gs = self.sty(g.st);
            if !start || g.pre == 0.0 {
                x += g.pre;
            }
            match g.k {
                Sk::Text => {
                    let (a, d) = extent(text::face(self.font(g.st)), gs);
                    asc = asc.max(a + g.raise);
                    desc = desc.max(d - g.raise);
                }
                Sk::Atom => {
                    let m = self.mark();
                    let old = std::mem::replace(&mut self.link, g.link);
                    let (ml, mr) = (gs.m[3].px(room), gs.m[1].px(room));
                    let o = self.boxed(g.node, x + ml, 0.0, (g.w - ml - mr).max(0.0), None, None, &mut Flow::default());
                    self.link = old;
                    let (mt, mb) = (gs.m[0].px(room), gs.m[2].px(room));
                    let h = o.h + mt + mb;
                    let plain = !self.is_replaced(g.node) || matches!(self.doc.n(g.node).tag, a::INPUT | a::SELECT);
                    let b = match o.last.filter(|_| gs.over[1] == Over::Visible) {
                        Some(b) => b + mt,
                        None if plain && self.is_replaced(g.node) => mt + o.h / 2.0 + gs.size * 0.35,
                        None => h,
                    };
                    let up = match gs.valign {
                        VAlign::Middle => h / 2.0 + sf.xh * s.size / 2.0,
                        VAlign::Top | VAlign::Bottom => {
                            tall = tall.max(h);
                            f32::NAN
                        }
                        VAlign::Super => b + s.size * 0.34,
                        VAlign::Sub => b - s.size * 0.2,
                        VAlign::Px(p) => b + p,
                        _ => b,
                    };
                    if !up.is_nan() {
                        asc = asc.max(up + g.raise);
                        desc = desc.max(h - up - g.raise);
                    }
                    atoms.push((j, m, self.mark(), up + g.raise, h, mt));
                }
                _ => {}
            }
            x += g.w;
            start &= matches!(g.k, Sk::Open | Sk::Close | Sk::Abs | Sk::Float);
        }
        if tall > asc + desc {
            desc = tall - asc;
        }
        let (asc, h) = (asc, asc + desc);
        let base = y + asc;
        for (j, m, e, up, ah, mt) in atoms {
            let top = match self.sty(segs[i + j].st).valign {
                VAlign::Top => y,
                VAlign::Bottom => y + h - ah,
                _ => base - up,
            };
            self.shift_part(m, e, 0.0, top + mt);
        }
        // Then text and the boxes behind it.
        let mut next = first_box;
        let mut live: Vec<(usize, usize, f32)> = Vec::new();
        x = l + dx + lead;
        for g in open.iter() {
            live.push((*g, next, x));
            next += 1;
        }
        let mut start = true;
        let mut run: Option<(Seg, f32, f32)> = None;
        let mut runs: Vec<(Seg, f32, f32)> = Vec::new();
        let mut done: Vec<(usize, usize, f32, f32, bool)> = Vec::new();
        for (j, g) in segs[i..k].iter().enumerate() {
            let pre = if start { 0.0 } else { g.pre };
            let mut joined = false;
            if g.k == Sk::Text {
                if let Some((p, _, pw)) = &mut run {
                    // Joined pieces must also be neighbours in the text.
                    // The space between them is drawn in their font, which may not be the one it was
                    // measured in: emoji fonts of other systems have very wide ones.
                    let fits = cfg!(windows) || pre == 0.0 || (text::face(g.font).width(" ", self.sty(g.st).size, self.sty(g.st).ls) - pre).abs() < 0.1;
                    if p.st == g.st && p.font == g.font && p.link == g.link && p.raise == g.raise && p.b + u32::from(pre > 0.0) == g.a && fits {
                        *pw += pre + g.w;
                        p.b = g.b;
                        joined = true;
                    }
                }
            }
            x += pre;
            if !joined {
                if let Some(r) = run.take() {
                    runs.push(r);
                }
                match g.k {
                    Sk::Text => run = Some((*g, x, g.w)),
                    Sk::Open => {
                        live.push((i + j, next, x + self.sty(g.st).m[3].px(room)));
                        if self.doc.n(g.node).id != 0 || self.doc.has(g.node, a::NAME) {
                            self.marks.push((g.node, y));
                        }
                        next += 1;
                    }
                    Sk::Close => {
                        if let Some((o, op, x0)) = live.pop() {
                            done.push((o, op, x0, x + g.w - self.sty(g.st).m[1].px(room), true));
                        }
                    }
                    _ => {}
                }
            }
            x += g.w;
            start &= matches!(g.k, Sk::Open | Sk::Close | Sk::Abs | Sk::Float);
        }
        runs.extend(run);
        open.clear();
        for (o, op, x0) in live {
            open.push(o);
            done.push((o, op, x0, x, false));
        }
        for (o, op, x0, x1, _) in done {
            let g = &segs[o];
            let gs = self.sty(g.st);
            let f = text::face(self.font(g.st));
            let (a, d) = ((f.asc * gs.size).round(), (f.desc * gs.size).round());
            let (pt, pb) = (gs.p[0].px(room) + gs.border(0), gs.p[2].px(room) + gs.border(2));
            let old = std::mem::replace(&mut self.link, g.link);
            let n0 = self.tape.ops.len();
            let n = self.deco(g.st, x0, base - g.raise - a - pt, x1 - x0, a + d + pt + pb);
            self.link = old;
            if n > 0 {
                // Into the place kept for it, under the text.
                self.tape.ops[op] = self.tape.ops[n0];
                self.tape.ops.remove(n0);
                if n == 2 {
                    let pic = self.tape.ops.remove(n0);
                    self.tape.ops.push(pic);
                }
            }
        }
        // Text that runs out of its box ends in dots.
        let dots = (s.ellipsis && s.over[0] != Over::Visible && used > room + 0.5) || more;
        let edge = r;
        for (n, (g, x, w)) in runs.iter().enumerate() {
            let piece = &buf[g.a as usize..g.b as usize];
            let f = text::face(g.font);
            let gs = self.sty(g.st);
            let old = std::mem::replace(&mut self.link, g.link);
            let last = n + 1 == runs.len();
            if dots && (x + w > edge || last) {
                let dw = f.width("…", gs.size, 0.0);
                let mut t = piece.trim_end();
                while !t.is_empty() && x + f.width(t, gs.size, gs.ls) + dw > edge {
                    let i = t.char_indices().last().unwrap().0;
                    t = &t[..i];
                }
                let t = format!("{t}…");
                let w = f.width(&t, gs.size, gs.ls);
                self.put_text(&t, g.st, g.font, *x, base - g.raise, w);
                self.link = old;
                break;
            }
            self.put_text(piece, g.st, g.font, *x, base - g.raise, *w);
            self.link = old;
            if n + 1 < runs.len() && runs[n + 1].1 > x + w + 0.5 {
                self.tape.text.push(' ');
            }
        }
        if !runs.is_empty() {
            self.tape.text.push(' ');
        }
        (h, asc)
    }
}

/// State while a run is cut into pieces.
struct Cut {
    buf: String,
    segs: Vec<Seg>,
    /// A space waiting to be put before the next piece.
    gap: Option<f32>,
    /// That space came from text that must not wrap.
    held: bool,
    brk: bool,
    room: Option<f32>,
    /// Column in text with fixed spacing, for tabs.
    col: usize,
    up: u32,
    raise: f32,
    /// At the start of a line, where spaces vanish.
    glued: bool,
}

impl Cut {
    fn take(&mut self) -> (f32, bool) {
        let g = self.gap.take();
        (g.unwrap_or(0.0), std::mem::take(&mut self.brk) || g.is_some() && !self.held)
    }
}

trait FirstOption {
    fn clone_first(self, d: &Doc) -> Option<u32>;
}
impl<I: Iterator<Item = u32>> FirstOption for I {
    /// The chosen option, or the first.
    fn clone_first(self, d: &Doc) -> Option<u32> {
        let mut first = None;
        for o in self {
            if d.has(o, a::SELECTED) {
                return Some(o);
            }
            first = first.or(Some(o));
        }
        first
    }
}

impl Style {
    /// 0 = solid, so that ordinary pictures need no care.
    fn opacity_byte(&self) -> u16 {
        255 - (self.opacity.clamp(0.0, 1.0) * 255.0) as u16
    }
}

fn w_kind(l: Len) -> u8 {
    u8::from(matches!(l, Len::Pct(_) | Len::Mix(..) | Len::Min(..) | Len::Max(..)))
}

fn button_text<'d>(d: &'d Doc, n: u32) -> &'d str {
    d.attr(n, a::VALUE).unwrap_or(match d.attr(n, a::TYPE) {
        Some("reset") => "Reset",
        Some("button") => "",
        _ => "Submit",
    })
}

fn keeps_space(w: White) -> bool {
    matches!(w, White::Pre | White::PreWrap | White::BreakSpaces)
}

/// Long words may be cut: where the page allows it, and in code, which has no other way to fit.
fn room_breaks(s: &Style) -> bool {
    (s.breaks && s.white != White::Nowrap) || s.white == White::Pre
}

fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// Punctuation that may not begin a line.
fn no_start(c: char) -> bool {
    matches!(c, '、' | '。' | '，' | '．' | '・' | '：' | '；' | '？' | '！' | '）' | '」' | '』' | '】' | '〉' | '》' | '〕' | '｝' | 'ー' | '々' | '”' | '’' | ',' | '.' | '!' | '?' | ')' | ':' | ';')
}

/// One colour laid over another.
pub fn over(top: u32, under: u32) -> u32 {
    let a = top >> 24;
    if a == 255 || under >> 24 == 0 {
        return top;
    }
    let ch = |s: u32| ((top >> s & 255) * a + (under >> s & 255) * (255 - a)) / 255;
    let al = a + (under >> 24) * (255 - a) / 255;
    al << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

pub fn number(n: i32, m: Marker) -> String {
    match m {
        Marker::Zero => format!("{n:02}"),
        Marker::LowerAlpha | Marker::UpperAlpha if n > 0 => {
            let mut n = n;
            let mut s = Vec::new();
            while n > 0 {
                n -= 1;
                s.push((if m == Marker::LowerAlpha { b'a' } else { b'A' } + (n % 26) as u8) as char);
                n /= 26;
            }
            s.iter().rev().collect()
        }
        Marker::LowerRoman | Marker::UpperRoman if (1..4000).contains(&n) => {
            const R: [(i32, &str); 13] =
                [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
            let mut n = n;
            let mut s = String::new();
            for (v, t) in R {
                while n >= v {
                    s.push_str(t);
                    n -= v;
                }
            }
            if m == Marker::UpperRoman { s.to_uppercase() } else { s }
        }
        _ => n.to_string(),
    }
}

#[cfg(test)]
pub mod tests;

/// Drawings in a page follow the rules of HTML, but are read as XML: put the missing quotes in.
fn tidy_svg(t: &str) -> String {
    let mut o = String::with_capacity(t.len() + 64);
    let (mut tag, mut quote) = (false, None);
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        o.push(c);
        match (c, quote) {
            (_, Some(q)) => {
                if c == q {
                    quote = None;
                }
            }
            ('<', _) => tag = true,
            ('>', _) => tag = false,
            ('"' | '\'', _) if tag => quote = Some(c),
            ('=', _) if tag && it.peek().is_some_and(|n| !matches!(n, '"' | '\'' | ' ')) => {
                o.push('"');
                while let Some(v) = it.next_if(|n| !n.is_whitespace() && *n != '>') {
                    o.push(v);
                }
                let shut = it.peek() == Some(&'>') && o.ends_with('/');
                if shut {
                    o.pop();
                }
                o.push_str(if shut { "\"/" } else { "\"" });
            }
            _ => {}
        }
    }
    o
}

/// Colours inside a drawing that name a variable become the colour of the text.
fn plain_vars(t: &str, hex: &str) -> String {
    let mut o = String::new();
    let mut rest = t;
    while let Some(i) = rest.find("var(") {
        o.push_str(&rest[..i]);
        o.push_str(hex);
        let mut depth = 0;
        let e = rest[i..].find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            c == ')' && depth == 0
        });
        rest = e.map_or("", |e| &rest[i + e + 1..]);
    }
    o + rest
}
