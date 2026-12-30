//! From matched rules to one style per element. Elements with the same parent style and the same
//! rules share one, so a page of thousands of elements needs a few hundred.

use std::rc::Rc;

use crate::css::{read_block, unescape, Css, Env, Hit, AFTER, ATTRS, BEFORE};
use crate::html::{a, Doc, Map, Fx, HTML, NIL};
use crate::style::*;

pub const BASE: &str = include_str!("base.css");

pub struct Styled {
    /// Style number by node.
    pub of: Vec<u32>,
    pub list: Vec<Style>,
    pub strs: Strs,
    /// The page has a dark look of its own, and it is on.
    pub dark: bool,
}

/// Custom properties: what this element adds, then its parent's.
#[derive(Default)]
struct Vars {
    own: Map<String, Rc<str>>,
    up: Option<Rc<Vars>>,
}

impl Vars {
    fn get(&self, n: &str) -> Option<&Rc<str>> {
        let mut v = self;
        loop {
            if let Some(x) = v.own.get(n) {
                return Some(x);
            }
            v = v.up.as_ref()?;
        }
    }
}

struct Cascade<'c, 'a> {
    css: &'c Css<'a>,
    env: Env,
    out: Styled,
    share: Map<(u32, usize, u64), (u32, Rc<Vars>)>,
    rem: f32,
    dark_ok: bool,
    /// Keeps shared variable sets alive, so that their addresses stay different.
    keep: Vec<Rc<Vars>>,
}

pub fn cascade(doc: &mut Doc, css: &Css, env: &Env) -> Styled {
    let dark_meta = doc.kids(doc.head).any(|k| {
        doc.n(k).tag == a::META && doc.attr(k, a::NAME) == Some("color-scheme") && doc.attr(k, a::CONTENT).is_some_and(|c| c.contains("dark"))
    });
    let mut c = Cascade {
        css,
        env: *env,
        out: Styled { of: vec![0; doc.nodes.len()], list: Vec::new(), strs: Strs::default(), dark: false },
        share: Map::default(),
        rem: 16.0,
        dark_ok: dark_meta,
        keep: Vec::new(),
    };
    let mut root = Style::root(0xFF00_0000);
    root.family = c.out.strs.keep("serif");
    c.out.list.push(root);
    let mut vars = Vars::default();
    for (n, v) in &css.vars {
        vars.own.insert((*n).into(), (*v).into());
    }
    let mut hits = Vec::new();
    c.visit(doc, HTML, 0, &Rc::new(vars), &mut hits);
    c.out
}

impl Cascade<'_, '_> {
    fn visit(&mut self, doc: &mut Doc, el: u32, parent: u32, vars: &Rc<Vars>, hits: &mut Vec<Hit>) {
        self.css.find(doc, el, hits);
        let mut h = Fx::default();
        let mut plain = true;
        for x in hits.iter() {
            use std::hash::Hasher;
            h.write_u64(x.key ^ (x.pseudo as u64) << 60);
            h.write_u32(x.block);
        }
        for (n, _) in doc.attrs(el) {
            plain &= !(n == a::STYLE || is_look(n));
        }
        let key = (parent, Rc::as_ptr(vars) as usize, std::hash::Hasher::finish(&h));
        let has_pseudo = hits.iter().any(|h| h.pseudo != 0);
        let shared = if plain && el != HTML && !matches!(doc.n(el).tag, a::TD | a::TH) { self.share.get(&key).cloned() } else { None };
        let (st, mine) = match shared {
            Some(s) => s,
            None => {
                let looks = looks(doc, el);
                let inline = doc.attr(el, a::STYLE).map(read_block).unwrap_or_default();
                let (mut st, mine) = self.compute(parent, vars, hits, 0, &looks, &inline);
                if el == HTML {
                    self.rem = st.size;
                    self.dark_ok |= self.scheme(hits, &mine);
                    self.out.dark = self.dark_ok && self.env.dark;
                    if self.out.dark && st.color == 0xFF00_0000 {
                        st.color = 0xFFFF_FFFF;
                    }
                }
                if self.out.dark && st.color == 0xFF00_00EE {
                    st.color = 0xFF9E_9EFF;
                }
                let i = self.out.list.len() as u32;
                self.out.list.push(st);
                self.keep.push(mine.clone());
                if plain {
                    self.share.insert(key, (i, mine.clone()));
                }
                (i, mine)
            }
        };
        self.out.of[el as usize] = st;
        if self.out.list[st as usize].display == Display::None {
            return;
        }
        // Read before the children reuse the list.
        let mut made = [None, None];
        if has_pseudo {
            for (i, which) in [BEFORE, AFTER].into_iter().enumerate() {
                if hits.iter().any(|h| h.pseudo == which) {
                    let (s, _) = self.compute(st, &mine, hits, which, &[], &[]);
                    let c = self.out.strs.get(s.content).to_string();
                    if s.display != Display::None && !matches!(&c[..], "" | "none" | "normal") {
                        made[i] = Some((s, content(doc, el, &c)));
                    }
                }
            }
        }
        let mut k = doc.n(el).first;
        while k != NIL {
            if doc.n(k).tag == a::TEXT {
                self.out.of[k as usize] = st;
            } else {
                self.visit(doc, k, st, &mine, hits);
            }
            k = doc.n(k).next;
        }
        for (i, m) in made.into_iter().enumerate() {
            if let Some((s, text)) = m {
                let si = self.out.list.len() as u32;
                self.out.list.push(s);
                doc.add_pseudo(el, &text, i == 1);
                self.out.of.resize(doc.nodes.len(), si);
            }
        }
    }

    fn scheme(&self, hits: &[Hit], vars: &Vars) -> bool {
        // `color-scheme` is not a look, only a promise: read it straight from the rules.
        let _ = vars;
        hits.iter().any(|h| self.css.sets(h.block).iter().any(|(_, s)| matches!(s, Set::DarkOk(true))))
    }

    fn compute(&mut self, parent: u32, up: &Rc<Vars>, hits: &[Hit], pseudo: u8, looks: &[Set], inline: &[(bool, Set)]) -> (Style, Rc<Vars>) {
        let p = self.out.list[parent as usize];
        let mut st = p.child();
        let css = self.css;
        // Weakest first; the attributes slot in after the built-in rules.
        let split = hits.iter().position(|h| h.key >= ATTRS).unwrap_or(hits.len());
        let mine = |h: &&Hit| h.pseudo == pseudo;
        let run = |f: &mut dyn FnMut(&Set)| {
            for imp in [false, true] {
                for h in hits[..split].iter().filter(mine) {
                    css.sets(h.block).iter().filter(|s| s.0 == imp).for_each(|s| f(&s.1));
                }
                if !imp {
                    looks.iter().for_each(&mut *f);
                }
                for h in hits[split..].iter().filter(mine) {
                    css.sets(h.block).iter().filter(|s| s.0 == imp).for_each(|s| f(&s.1));
                }
                inline.iter().filter(|s| s.0 == imp).for_each(|s| f(&s.1));
            }
        };
        let mut raw: Map<String, String> = Map::default();
        run(&mut |s| {
            if let Set::Custom(n, v) = s {
                raw.insert((*n).into(), (*v).into());
            }
        });
        let vars = if raw.is_empty() {
            up.clone()
        } else {
            let mut own = Map::default();
            for n in raw.keys() {
                if let Some(v) = resolve_var(n, &raw, up, 0) {
                    if up.get(n).is_none_or(|o| **o != *v) {
                        own.insert(n.clone(), Rc::from(v));
                    }
                } else if up.get(n).is_some() {
                    // Broken: as if it had not been set at all.
                    own.insert(n.clone(), Rc::from("\u{1}"));
                }
            }
            if own.is_empty() { up.clone() } else { Rc::new(Vars { own, up: Some(up.clone()) }) }
        };
        let env = self.env;
        let strs = &mut self.out.strs;
        let mut units = Units { em: p.size, rem: self.rem, vw: env.w, vh: env.h };
        for early in [true, false] {
            run(&mut |s| {
                if is_early(s) == early {
                    set(&mut st, s, &p, &units, strs, &vars);
                }
            });
            units.em = st.size;
        }
        if st.float != Float::None || matches!(st.pos, Position::Absolute | Position::Fixed) {
            st.display = match st.display {
                Display::Inline | Display::InlineBlock => Display::Block,
                Display::InlineFlex => Display::Flex,
                Display::InlineGrid => Display::Grid,
                Display::InlineTable => Display::Table,
                d => d,
            };
        }
        (st, vars)
    }
}

/// Font size and colour come first: other values are measured in them.
fn is_early(s: &Set) -> bool {
    match s {
        Set::Size(_) | Set::Scale(_) | Set::Color(_) => true,
        Set::Raw(n, _) | Set::Wide(n, _) => matches!(*n, "font" | "font-size" | "color"),
        _ => false,
    }
}

fn resolve_var(n: &str, raw: &Map<String, String>, up: &Vars, depth: u8) -> Option<String> {
    if depth > 16 {
        return None;
    }
    match raw.get(n) {
        Some(v) if v == "inherit" || v == "unset" => up.get(n).map(|v| v.to_string()),
        Some(v) if v == "initial" => None,
        Some(v) => fill(v, &|m| if m == n { None } else { resolve_var(m, raw, up, depth + 1) }),
        None => up.get(n).filter(|v| &***v != "\u{1}").map(|v| v.to_string()),
    }
}

/// Puts variables in their places. `None` when one is missing without a fallback.
fn fill(v: &str, get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let Some(at) = v.find("var(").or_else(|| v.find("env(")) else { return Some(v.into()) };
    let mut out = v[..at].to_string();
    let b = v.as_bytes();
    let mut depth = 1;
    let mut i = at + 4;
    while i < b.len() && depth > 0 {
        match b[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    let inner = v[at + 4..i].strip_suffix(')').unwrap_or(&v[at + 4..i]);
    let (n, fb) = inner.split_once(',').map_or((inner, None), |(n, f)| (n, Some(f)));
    let n = n.trim();
    let val = if b[at] == b'e' { fb.is_none().then(|| "0px".to_string()) } else { get(n) };
    match (val, fb) {
        (Some(x), _) => out.push_str(&x),
        (None, Some(f)) => out.push_str(fill(f, get)?.trim()),
        _ => return None,
    }
    // Two variables side by side must not melt into one word.
    if b.get(i).is_some_and(|c| c.is_ascii_alphanumeric()) {
        out.push(' ');
    }
    if out.len() > 100_000 {
        return None;
    }
    out.push_str(&fill(&v[i..], get)?);
    Some(out)
}

fn set(st: &mut Style, s: &Set, p: &Style, u: &Units, strs: &mut Strs, vars: &Vars) {
    let col = |c: &Color, cur: Rgba| if let Color::Is(c) = c { *c } else { cur };
    let px = |l: &Lx| l.get(u).px(0.0);
    match s {
        Set::Raw(n, v) => {
            let Some(v) = fill(v, &|n| vars.get(n).filter(|v| &***v != "\u{1}").map(|v| v.to_string())) else { return };
            let mut out = Vec::new();
            // Drawing marks inside the value may still name one: it stops here.
            if !v.contains("var(") && declare(n, v.trim(), &mut out) {
                for s in &out {
                    set(st, s, p, u, strs, vars);
                }
            }
        }
        Set::Wide(n, w) => wide(st, n, *w, p),
        Set::Custom(..) | Set::DarkOk(_) => {}
        Set::Size(l) => {
            if let Some(v) = l.get(u).of(Some(p.size)) {
                st.size = v.clamp(0.0, 2000.0);
            }
        }
        Set::Scale(k) => st.size = p.size * k,
        Set::Color(c) => st.color = col(c, p.color),
        Set::Fill(c) => st.fill = Some(col(c, st.color)),
        Set::Family(f) => st.family = strs.keep(f),
        Set::Weight(w) => st.weight = *w,
        Set::Bolder(b) => {
            st.weight = match (b, p.weight) {
                (true, 0..=349) => 400,
                (true, 350..=549) => 700,
                (true, _) => 900,
                (false, 0..=549) => 100,
                (false, 550..=749) => 400,
                (false, _) => 700,
            }
        }
        Set::Italic(b) => st.italic = *b,
        Set::LhNum(n) => st.lh = Lh::Num(*n),
        Set::LhNormal => st.lh = Lh::Normal,
        Set::Lh(l) => st.lh = Lh::Px(l.get(u).px(st.size)),
        Set::Ls(l) => st.ls = px(l),
        Set::White(w) => st.white = *w,
        Set::TextAl(t) => st.talign = *t,
        Set::Indent(l) => st.indent = l.get(u),
        Set::Case(c) => st.case = *c,
        Set::Marker(m) => st.marker = *m,
        Set::MarkerIn(b) => st.marker_in = *b,
        Set::Visible(b) => st.visible = *b,
        Set::Breaks(b) => st.breaks = *b,
        Set::Spacing(l) => st.spacing = px(l),
        Set::Collapse(b) => st.collapse = *b,
        Set::Deco(d) => {
            st.deco = p.deco | d;
            if *d != 0 {
                st.deco_color = None;
            }
        }
        Set::DecoColor(c) => st.deco_color = Some(col(c, st.color)),
        Set::Opacity(o) => st.opacity = p.opacity * o.clamp(0.0, 1.0),
        Set::Display(d) => st.display = *d,
        Set::Pos(d) => st.pos = *d,
        Set::Float(d) => st.float = *d,
        Set::Clear(d) => st.clear = *d,
        Set::BorderBox(b) => st.border_box = *b,
        Set::W(l) => st.w = l.get(u),
        Set::H(l) => st.h = l.get(u),
        Set::MinW(l) => st.minw = l.get(u),
        Set::MinH(l) => st.minh = l.get(u),
        Set::MaxW(l) => st.maxw = l.get(u),
        Set::MaxH(l) => st.maxh = l.get(u),
        Set::M(i, l) => st.m[*i as usize] = l.get(u),
        Set::P(i, l) => st.p[*i as usize] = l.get(u),
        Set::Bw(i, l) => st.bw[*i as usize] = px(l),
        Set::Bon(i, b) => st.bon[*i as usize] = *b,
        Set::Dashed(b) => st.dashed = *b,
        Set::Bc(i, c) => st.bc[*i as usize] = if let Color::Is(c) = c { Some(*c) } else { None },
        Set::Radius(i, l) => st.radius[*i as usize] = l.get(u),
        Set::Inset(i, l) => st.inset[*i as usize] = l.get(u),
        Set::Z(z) => st.z = *z,
        Set::Bg(c) => st.bg = col(c, st.color),
        Set::BgImg(s) => st.bg_img = if s.is_empty() { 0 } else { strs.keep(s) },
        Set::BgSize(b) => {
            st.bg_size = *b;
            st.bg_dim = [Len::Auto; 2];
        }
        Set::BgDim(a, b) => {
            st.bg_size = BgSize::Auto;
            st.bg_dim = [a.get(u), b.get(u)];
        }
        Set::BgRepeat(b) => st.bg_repeat = *b,
        Set::BgPos(a, b) => st.bg_pos = [a.get(u), b.get(u)],
        Set::Grad(g) => st.grad = *g,
        Set::Mask(s) => st.mask = if s.is_empty() { 0 } else { strs.keep(s) },
        Set::Over(i, o) => st.over[*i as usize] = *o,
        Set::HiddenClip(b) => st.hidden_clip = *b,
        Set::Shift(a, b) => st.shift = [a.get(u), b.get(u)],
        Set::VAlign(v) => st.valign = *v,
        Set::VAlignLen(l) => st.valign = VAlign::Px(l.get(u).px(st.line_height(st.size * 1.2))),
        Set::Ellipsis(b) => st.ellipsis = *b,
        Set::Clamp(n) => st.clamp = *n,
        Set::Ratio(r) => st.ratio = *r,
        Set::Fit(f) => st.fit = *f,
        Set::Dir(d) => st.dir = *d,
        Set::Wrap(d) => st.wrap = *d,
        Set::Grow(n) => st.grow = *n,
        Set::Shrink(n) => st.shrink = *n,
        Set::Basis(l) => st.basis = l.get(u),
        Set::Order(n) => st.order = *n,
        Set::Justify(v) => st.justify = *v,
        Set::Align(v) => st.align = *v,
        Set::ContentAl(v) => st.content_al = *v,
        Set::SelfAl(v) => st.self_al = *v,
        Set::JItems(v) => st.jitems = *v,
        Set::JSelf(v) => st.jself = *v,
        Set::Gap(i, l) => st.gap[*i as usize] = if l.get(u) == Len::Auto { ZERO } else { l.get(u) },
        Set::Cols(s) => st.cols = none_or(strs, s),
        Set::Rows(s) => st.rows = none_or(strs, s),
        Set::Areas(s) => st.areas = none_or(strs, s),
        Set::AutoRows(s) => st.auto_rows = none_or(strs, s),
        Set::AutoCols(s) => st.auto_cols = none_or(strs, s),
        Set::FlowCol(b) => st.flow_col = *b,
        Set::Place(i, l) => {
            st.place[*i as usize] = match l {
                None | Some("auto") => Line::Auto,
                Some(l) => {
                    if let Ok(n) = l.parse::<i16>() {
                        Line::At(n)
                    } else if let Some(n) = l.strip_prefix("span") {
                        Line::Span(n.trim().parse().unwrap_or(1).clamp(1, 1000))
                    } else {
                        Line::Name(strs.keep(l))
                    }
                }
            }
        }
        Set::FixedTable(b) => st.fixed_table = *b,
        Set::Columns(l) => st.columns = l.get(u),
        Set::Content(s) => st.content = strs.keep(s),
    }
}

fn none_or(strs: &mut Strs, s: &str) -> u32 {
    if matches!(s, "none" | "auto" | "") { 0 } else { strs.keep(s) }
}

fn wide(st: &mut Style, name: &str, w: Wide, p: &Style) {
    let base = Style::root(0xFF00_0000);
    let inherits = matches!(
        name,
        "color" | "font" | "font-size" | "font-family" | "font-weight" | "font-style" | "line-height" | "letter-spacing" | "white-space" | "text-align"
            | "text-indent" | "text-transform" | "list-style" | "list-style-type" | "list-style-position" | "visibility" | "overflow-wrap" | "word-wrap"
            | "word-break" | "border-spacing" | "border-collapse"
    );
    let from = if w == Wide::Inherit || (w == Wide::Unset && inherits) { p } else { &base };
    macro_rules! cp { ($($f:ident),*) => { { $(st.$f = from.$f;)* } } }
    let sides: &[usize] = match name.rsplit('-').next().unwrap_or("") {
        "top" => &[0],
        "right" => &[1],
        "bottom" => &[2],
        "left" => &[3],
        _ => &[0, 1, 2, 3],
    };
    match name {
        "all" => {
            let keep = *st;
            *st = if w == Wide::Inherit { *p } else if w == Wide::Initial { base } else { p.child() };
            st.family = if w == Wide::Initial { keep.family } else { st.family };
        }
        "color" => cp!(color),
        "fill" => cp!(fill),
        "font" => cp!(size, family, weight, italic, lh),
        "font-size" => cp!(size),
        "font-family" => cp!(family),
        "font-weight" => cp!(weight),
        "font-style" => cp!(italic),
        "line-height" => cp!(lh),
        "letter-spacing" => cp!(ls),
        "white-space" => cp!(white),
        "text-align" => cp!(talign),
        "text-indent" => cp!(indent),
        "text-transform" => cp!(case),
        "list-style" => cp!(marker, marker_in),
        "list-style-type" => cp!(marker),
        "visibility" => cp!(visible),
        "word-break" | "overflow-wrap" | "word-wrap" => cp!(breaks),
        "border-spacing" => cp!(spacing),
        "border-collapse" => cp!(collapse),
        "text-decoration" | "text-decoration-line" => st.deco = p.deco,
        "text-decoration-color" => cp!(deco_color),
        "display" => cp!(display),
        "position" => cp!(pos),
        "float" => cp!(float),
        "clear" => cp!(clear),
        "box-sizing" => cp!(border_box),
        "width" => cp!(w),
        "height" => cp!(h),
        "min-width" => cp!(minw),
        "min-height" => cp!(minh),
        "max-width" => cp!(maxw),
        "max-height" => cp!(maxh),
        "background" => cp!(bg, bg_img, grad),
        "background-color" => cp!(bg),
        "background-image" => cp!(bg_img, grad),
        "vertical-align" => cp!(valign),
        "opacity" => st.opacity = p.opacity,
        "overflow" => cp!(over),
        "z-index" => cp!(z),
        "align-items" => cp!(align),
        "align-self" => cp!(self_al),
        "justify-content" => cp!(justify),
        "flex-direction" => cp!(dir),
        "order" => cp!(order),
        "clip" | "clip-path" => cp!(hidden_clip),
        "transform" => cp!(shift),
        "border-radius" => cp!(radius),
        _ if name.starts_with("margin") => sides.iter().for_each(|i| st.m[*i] = from.m[*i]),
        _ if name.starts_with("padding") => sides.iter().for_each(|i| st.p[*i] = from.p[*i]),
        "top" | "right" | "bottom" | "left" | "inset" => sides.iter().for_each(|i| st.inset[*i] = from.inset[*i]),
        "border-color" => cp!(bc),
        _ if name.starts_with("border") => sides.iter().for_each(|i| {
            st.bw[*i] = from.bw[*i];
            st.bon[*i] = from.bon[*i];
            st.bc[*i] = from.bc[*i];
        }),
        _ => {}
    }
}

fn is_look(n: u32) -> bool {
    matches!(
        n,
        a::WIDTH | a::HEIGHT | a::BGCOLOR | a::COLOR | a::FACE | a::SIZE | a::ALIGN | a::VALIGN | a::BORDER | a::CELLPADDING | a::CELLSPACING | a::NOWRAP
            | a::FILL | a::TEXT_ | a::TYPE | a::HSPACE | a::VSPACE
    )
}

/// The looks HTML itself can ask for.
fn looks<'d>(doc: &'d Doc, el: u32) -> Vec<Set<'d>> {
    let mut v = Vec::new();
    let tag = doc.n(el).tag;
    let dim = |s: &'d str| {
        let s = s.trim();
        let n = s.trim_end_matches(|c: char| !c.is_ascii_digit());
        let x: f32 = n.parse().ok()?;
        Some(Lx::Is(if s.ends_with('%') { Len::Pct(x) } else { Len::Px(x) }))
    };
    let table = matches!(tag, a::TABLE | a::TBODY | a::THEAD | a::TFOOT | a::TR | a::TD | a::TH);
    let framed = matches!(tag, a::IMG | a::VIDEO | a::CANVAS | a::IFRAME | a::EMBED | a::OBJECT);
    for (n, s) in doc.attrs(el) {
        match n {
            a::WIDTH if table || framed || matches!(tag, a::HR | a::COL | a::COLGROUP | a::PRE) => v.extend(dim(s).filter(|l| *l != Lx::Is(ZERO) || framed).map(Set::W)),
            a::HEIGHT if table || framed => v.extend(dim(s).map(Set::H)),
            a::BGCOLOR => v.extend(old_color(s).map(|c| Set::Bg(Color::Is(c)))),
            a::COLOR if tag == a::FONT => v.extend(old_color(s).map(|c| Set::Color(Color::Is(c)))),
            a::TEXT_ if tag == a::BODY => v.extend(old_color(s).map(|c| Set::Color(Color::Is(c)))),
            a::FILL if tag == a::SVG => {
                crate::style::declare("fill", s, &mut v);
            }
            a::FACE if tag == a::FONT => v.push(Set::Family(s)),
            a::SIZE if tag == a::FONT => {
                let n: i32 = s.trim().parse().unwrap_or(3);
                let n = if s.trim().starts_with(['+', '-']) { 3 + n } else { n };
                v.push(Set::Size(Lx::Is(Len::Px([10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0][n.clamp(1, 7) as usize - 1]))));
            }
            a::ALIGN => {
                let s = s.to_ascii_lowercase();
                let auto = |i| Set::M(i, Lx::Is(Len::Auto));
                match (&s[..], tag == a::TABLE || tag == a::IMG) {
                    ("left", true) => v.push(Set::Float(Float::Left)),
                    ("right", true) => v.push(Set::Float(Float::Right)),
                    ("center", true) if tag == a::TABLE => v.extend([auto(1), auto(3)]),
                    ("middle" | "absmiddle", true) => v.push(Set::VAlign(VAlign::Middle)),
                    (x, false) => v.extend(match x {
                        "center" | "middle" => Some(Set::TextAl(TextAl::Center)),
                        "right" => Some(Set::TextAl(TextAl::Right)),
                        "left" => Some(Set::TextAl(TextAl::Left)),
                        _ => None,
                    }),
                    _ => {}
                }
            }
            a::VALIGN => v.push(Set::VAlign(match s.trim().to_ascii_lowercase().as_str() {
                "top" => VAlign::Top,
                "bottom" => VAlign::Bottom,
                "baseline" => VAlign::Baseline,
                _ => VAlign::Middle,
            })),
            a::BORDER if tag == a::TABLE || tag == a::IMG => {
                let w: f32 = s.trim().parse().unwrap_or(1.0);
                for i in 0..4 {
                    v.extend([Set::Bw(i, Lx::Is(Len::Px(w))), Set::Bon(i, w > 0.0), Set::Bc(i, Color::Is(0xFF80_8080))]);
                }
            }
            a::CELLSPACING if tag == a::TABLE => v.extend(dim(s).map(Set::Spacing)),
            a::NOWRAP => v.push(Set::White(White::Nowrap)),
            a::HSPACE => v.extend(dim(s).into_iter().flat_map(|l| [Set::M(1, l), Set::M(3, l)])),
            a::VSPACE => v.extend(dim(s).into_iter().flat_map(|l| [Set::M(0, l), Set::M(2, l)])),
            a::TYPE if matches!(tag, a::OL | a::UL | a::LI) => v.push(Set::Marker(match s {
                "a" => Marker::LowerAlpha,
                "A" => Marker::UpperAlpha,
                "i" => Marker::LowerRoman,
                "I" => Marker::UpperRoman,
                "1" => Marker::Decimal,
                _ => Marker::parse(s).unwrap_or(Marker::Disc),
            })),
            _ => {}
        }
    }
    if matches!(tag, a::TD | a::TH) {
        let mut t = doc.n(el).parent;
        while t != NIL && doc.n(t).tag != a::TABLE {
            t = doc.n(t).parent;
        }
        if t != NIL {
            if let Some(l) = doc.attr(t, a::CELLPADDING).and_then(dim) {
                v.extend((0..4).map(|i| Set::P(i, l)));
            }
            if doc.attr(t, a::BORDER).is_some_and(|b| b.trim() != "0") {
                v.extend((0..4).flat_map(|i| [Set::Bw(i, Lx::Is(Len::Px(1.0))), Set::Bon(i, true), Set::Bc(i, Color::Is(0xFF80_8080))]));
            }
        }
    }
    v
}

fn old_color(s: &str) -> Option<Rgba> {
    let s = s.trim();
    match color(&s.to_ascii_lowercase()) {
        Some(Color::Is(c)) => Some(c),
        _ => hex(s),
    }
}

/// The text a `content` value stands for.
fn content(doc: &Doc, el: u32, c: &str) -> String {
    let mut o = String::new();
    // What follows a slash is a description for screen readers.
    for w in words(crate::style::slash(c).0) {
        if let Some(n) = call(w, "attr") {
            if let Some(v) = doc.atom(n.trim()).and_then(|n| doc.attr(el, n)) {
                o.push_str(v);
            }
        } else if w.starts_with(['"', '\'']) {
            o.push_str(&unescape(unquote(w)));
        } else if w == "open-quote" {
            o.push('“');
        } else if w == "close-quote" {
            o.push('”');
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENV: Env = Env { w: 1000.0, h: 800.0, scale: 1.0, dark: false };

    /// The style of the element with id `t`.
    fn style_of(html: &str, css: &str) -> (Style, Strs) {
        let mut doc = Doc::parse(html);
        let mut c = Css::default();
        c.add_base(BASE, &doc, &ENV);
        c.add(css, &doc, &ENV, None);
        let s = cascade(&mut doc, &c, &ENV);
        let t = doc.below(HTML).find(|e| doc.attr(*e, a::ID) == Some("t")).unwrap();
        (s.list[s.of[t as usize] as usize], s.strs)
    }

    #[test]
    fn order_of_strength() {
        let h = "<div><p id=t class=c style='margin-top:3px'>x";
        assert_eq!(style_of(h, "#t{color:#010101} .c{color:#020202} p{color:#030303}").0.color, 0xFF01_0101);
        assert_eq!(style_of(h, "#t{color:#010101} p{color:#030303!important}").0.color, 0xFF03_0303);
        assert_eq!(style_of(h, "p{margin-top:9px}").0.m[0], Len::Px(3.0));
        assert_eq!(style_of(h, "p{margin-top:9px!important}").0.m[0], Len::Px(9.0));
        assert_eq!(style_of(h, "@layer a{#t{color:#010101}} p{color:#020202}").0.color, 0xFF02_0202);
        assert_eq!(style_of(h, "@layer a,b; @layer b{p{color:#010101}} @layer a{p{color:#020202}}").0.color, 0xFF01_0101);
        assert_eq!(style_of(h, "div p{color:#010101} p.c{color:#020202}").0.color, 0xFF02_0202);
    }

    #[test]
    fn units_and_inheritance() {
        let h = "<div><p id=t>x";
        let s = style_of(h, "html{font-size:10px} div{font-size:2em;color:#123456;border:1px solid} p{font-size:50%;padding:2em 2rem;line-height:1.5}").0;
        assert_eq!((s.size, s.color, s.border(0)), (10.0, 0xFF12_3456, 0.0));
        assert_eq!((s.p[0], s.p[1], s.lh), (Len::Px(20.0), Len::Px(20.0), Lh::Num(1.5)));
        assert_eq!(style_of(h, "div{border:2px solid red} p{border:inherit}").0.border(1), 2.0);
        assert_eq!(style_of(h, "p{margin:1px;all:unset}").0.display, Display::Inline);
    }

    #[test]
    fn variables() {
        let h = "<div><p id=t>x";
        let c = |css| style_of(h, css).0.color;
        assert_eq!(c(":root{--a:var(--b);--b:#010101} p{color:var(--a)}"), 0xFF01_0101);
        assert_eq!(c("p{color:var(--no, var(--no2, #020202))}"), 0xFF02_0202);
        assert_eq!(c(":root{--b:#010101;--a:var(--b)} div{--b:#030303} p{color:var(--a)}"), 0xFF01_0101);
        assert_eq!(c("p{--a:var(--b);--b:var(--a);color:#040404;color:var(--a)}"), 0xFF04_0404);
        assert_eq!(c(":root{--r:1,2,3} p{color:rgba(var(--r),1)}"), 0xFF01_0203);
    }

    #[test]
    fn attributes_lose_to_rules() {
        let h = "<table cellpadding=7 bgcolor=#ff0000><tr><td id=t width=50 align=center>x";
        let s = style_of(h, "").0;
        assert_eq!((s.p[0], s.w, s.talign), (Len::Px(7.0), Len::Px(50.0), TextAl::Center));
        assert_eq!(style_of(h, "td{padding:0}").0.p[0], ZERO);
    }

    #[test]
    fn made_up_elements() {
        let mut doc = Doc::parse("<p title=T>x</p>");
        let mut c = Css::default();
        c.add("p::before{content:'\\2014 ' attr(title)} p::after{content:none}", &doc, &ENV, None);
        cascade(&mut doc, &c, &ENV);
        assert_eq!(doc.all_text(doc.body), "—Tx");
    }
}
