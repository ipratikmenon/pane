//! HTML to a flat array of nodes. Text and attributes stay slices of the source; every tag, class
//! and id name becomes a number. That table of names is what the style sheets are linked against.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Fast hash for short names; none of the tables face an attacker that gains from collisions
/// beyond slowing its own page.
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);
impl Hasher for Fx {
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            let mut w = [0u8; 8];
            w[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(w));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(i as u64);
    }
    fn write_u16(&mut self, i: u16) {
        self.write_u64(i as u64);
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
}
pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

macro_rules! atoms {
    ($($id:ident $s:literal)*) => {
        #[allow(non_camel_case_types, dead_code)]
        enum Num { TEXT, $($id),* }
        /// Names the engine itself knows.
        pub mod a {
            pub const TEXT: u32 = super::Num::TEXT as u32;
            $(pub const $id: u32 = super::Num::$id as u32;)*
        }
        const KNOWN: &[&str] = &["", $($s),*];
    };
}

atoms! {
    HTML "html" HEAD "head" BODY "body" TITLE "title" META "meta" LINK "link" BASE "base" STYLE "style" SCRIPT "script"
    NOSCRIPT "noscript" TEMPLATE "template" P "p" DIV "div" SPAN "span" A "a" IMG "img" BR "br" HR "hr" WBR "wbr"
    UL "ul" OL "ol" LI "li" DL "dl" DT "dt" DD "dd" MENU "menu" TABLE "table" THEAD "thead" TBODY "tbody" TFOOT "tfoot"
    TR "tr" TD "td" TH "th" CAPTION "caption" COL "col" COLGROUP "colgroup" H1 "h1" H2 "h2" H3 "h3" H4 "h4" H5 "h5" H6 "h6"
    PRE "pre" CODE "code" BLOCKQUOTE "blockquote" FORM "form" INPUT "input" BUTTON "button" SELECT "select" OPTION "option"
    OPTGROUP "optgroup" TEXTAREA "textarea" LABEL "label" FIELDSET "fieldset" LEGEND "legend" DETAILS "details"
    SUMMARY "summary" SVG "svg" MATH "math" PICTURE "picture" SOURCE "source" VIDEO "video" AUDIO "audio" CANVAS "canvas"
    IFRAME "iframe" OBJECT "object" EMBED "embed" FRAMESET "frameset" FRAME "frame" SECTION "section" ARTICLE "article"
    ASIDE "aside" HEADER "header" FOOTER "footer" NAV "nav" MAIN "main" FIGURE "figure" FIGCAPTION "figcaption"
    ADDRESS "address" CENTER "center" FONT "font" RP "rp" RT "rt" RUBY "ruby" NOBR "nobr" DIALOG "dialog" SLOT "slot"
    AREA "area" PARAM "param" TRACK "track" KEYGEN "keygen" SEARCH "search" HGROUP "hgroup" DIR_ "dir"
    ID "id" CLASS "class" FILL "fill" HREF "href" SRC "src" SRCSET "srcset" SIZES "sizes" ALT "alt" WIDTH "width" HEIGHT "height"
    REL "rel" MEDIA "media" TYPE "type" NAME "name" CONTENT "content" CHARSET "charset" HTTP_EQUIV "http-equiv"
    VALUE "value" PLACEHOLDER "placeholder" CHECKED "checked" DISABLED "disabled" OPEN "open" HIDDEN "hidden" START "start"
    REVERSED "reversed" COLSPAN "colspan" ROWSPAN "rowspan" BGCOLOR "bgcolor" COLOR "color" FACE "face" SIZE "size"
    ALIGN "align" VALIGN "valign" BORDER "border" CELLPADDING "cellpadding" CELLSPACING "cellspacing" NOWRAP "nowrap"
    LANG "lang" ROLE "role" PROPERTY "property" DATA_SRC "data-src" DATA_SRCSET "data-srcset" LOADING "loading"
    SHADOWROOTMODE "shadowrootmode" CONTENTEDITABLE "contenteditable" VSPACE "vspace" HSPACE "hspace" TEXT_ "text"
    ARIA_HIDDEN "aria-hidden" SELECTED "selected" ROWS "rows" COLS "cols" POSTER "poster" ACTION "action" METHOD "method"
    TARGET "target" DATA_LAZY_SRC "data-lazy-src" DATA_ORIGINAL "data-original" CONTROLS "controls" ONCLICK "onclick"
    TITLE_ "aria-label" LINK_ "vlink" MULTIPLE "multiple"
}

/// A piece of the source, or of `side` when the text had entities in it.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Str {
    off: u32,
    pub len: u32,
}
const SIDE: u32 = 1 << 31;

pub const NIL: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Node {
    /// `a::TEXT` for text.
    pub tag: u32,
    pub parent: u32,
    pub prev: u32,
    pub next: u32,
    pub first: u32,
    pub last: u32,
    /// Position among the elements of the parent, from 1.
    pub idx: u32,
    pub id: u32,
    pub text: Str,
    attrs: (u32, u32),
    classes: (u32, u32),
}

pub struct Doc<'a> {
    src: &'a str,
    side: String,
    pub nodes: Vec<Node>,
    attrs: Vec<(u32, Str)>,
    classes: Vec<u32>,
    names: Vec<String>,
    table: Map<String, u32>,
    pub body: u32,
    pub head: u32,
    /// Declarative shadow roots met: their content is not shown.
    pub shadows: u32,
    /// Bytes of script inside the page.
    pub script_bytes: usize,
}

pub const HTML: u32 = 0;

const VOID: &[u32] = &[a::IMG, a::BR, a::HR, a::WBR, a::META, a::LINK, a::BASE, a::INPUT, a::COL, a::SOURCE, a::EMBED, a::AREA, a::PARAM, a::TRACK, a::FRAME, a::KEYGEN];
const CLOSES_P: &[u32] = &[
    a::P, a::DIV, a::UL, a::OL, a::DL, a::MENU, a::TABLE, a::H1, a::H2, a::H3, a::H4, a::H5, a::H6, a::PRE, a::BLOCKQUOTE, a::FORM, a::FIELDSET,
    a::DETAILS, a::SECTION, a::ARTICLE, a::ASIDE, a::HEADER, a::FOOTER, a::NAV, a::MAIN, a::FIGURE, a::FIGCAPTION, a::ADDRESS, a::CENTER, a::HR,
    a::LI, a::DT, a::DD, a::SEARCH, a::HGROUP, a::DIALOG,
];
/// Open elements an implied or loose end tag may not reach through.
const WALLS: &[u32] = &[a::TABLE, a::TD, a::TH, a::CAPTION, a::BUTTON, a::HTML, a::BODY, a::OBJECT];

impl<'a> Doc<'a> {
    pub fn parse(src: &'a str) -> Self {
        // Offsets are 31 bits.
        let mut end = src.len().min(1 << 30);
        while !src.is_char_boundary(end) {
            end -= 1;
        }
        let src = &src[..end];
        let guess = src.len() / 48 + 16;
        let mut d = Doc {
            src,
            side: String::new(),
            nodes: Vec::with_capacity(guess),
            attrs: Vec::with_capacity(guess),
            classes: Vec::new(),
            names: Vec::new(),
            table: Map::default(),
            body: NIL,
            head: NIL,
            shadows: 0,
            script_bytes: 0,
        };
        for k in KNOWN {
            d.intern(k);
        }
        Builder { d: &mut d, open: Vec::new(), after_head: false }.run();
        d
    }

    pub fn intern(&mut self, s: &str) -> u32 {
        if let Some(&n) = self.table.get(s) {
            return n;
        }
        let n = self.names.len() as u32;
        self.names.push(s.into());
        self.table.insert(s.into(), n);
        n
    }

    /// The number of a name, if anything in the page uses it.
    pub fn atom(&self, s: &str) -> Option<u32> {
        self.table.get(s).copied()
    }

    pub fn name(&self, atom: u32) -> &str {
        &self.names[atom as usize]
    }

    pub fn s(&self, s: Str) -> &str {
        let (o, l) = ((s.off & !SIDE) as usize, s.len as usize);
        if s.off & SIDE != 0 { &self.side[o..o + l] } else { &self.src[o..o + l] }
    }

    pub fn n(&self, i: u32) -> &Node {
        &self.nodes[i as usize]
    }

    pub fn text(&self, i: u32) -> &str {
        self.s(self.n(i).text)
    }

    pub fn attr(&self, i: u32, name: u32) -> Option<&str> {
        let (s, e) = self.n(i).attrs;
        self.attrs[s as usize..e as usize].iter().find(|x| x.0 == name).map(|x| self.s(x.1))
    }

    pub fn attrs(&self, i: u32) -> impl Iterator<Item = (u32, &str)> {
        let (s, e) = self.n(i).attrs;
        self.attrs[s as usize..e as usize].iter().map(|x| (x.0, self.s(x.1)))
    }

    pub fn has(&self, i: u32, name: u32) -> bool {
        self.attr(i, name).is_some()
    }

    pub fn classes(&self, i: u32) -> &[u32] {
        let (s, e) = self.n(i).classes;
        &self.classes[s as usize..e as usize]
    }

    pub fn kids(&self, i: u32) -> Kids<'_> {
        Kids(&self.nodes, self.n(i).first)
    }

    /// Every node below `i`, in order.
    pub fn below(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let mut at = self.n(i).first;
        std::iter::from_fn(move || {
            if at == NIL {
                return None;
            }
            let now = at;
            at = self.n(now).first;
            let mut up = now;
            while at == NIL && up != i {
                at = self.n(up).next;
                up = self.n(up).parent;
            }
            Some(now)
        })
    }

    pub fn all_text(&self, i: u32) -> String {
        let mut o = String::new();
        for k in self.below(i) {
            if self.n(k).tag == a::TEXT {
                o.push_str(self.text(k));
            }
        }
        o
    }

    pub fn next_el(&self, i: u32) -> Option<u32> {
        let mut n = self.n(i).next;
        while n != NIL && self.n(n).tag == a::TEXT {
            n = self.n(n).next;
        }
        (n != NIL).then_some(n)
    }

    pub fn prev_el(&self, i: u32) -> Option<u32> {
        let mut n = self.n(i).prev;
        while n != NIL && self.n(n).tag == a::TEXT {
            n = self.n(n).prev;
        }
        (n != NIL).then_some(n)
    }

    /// A made-up element for `::before` and `::after`, holding `text`.
    pub fn add_pseudo(&mut self, parent: u32, text: &str, at_end: bool) -> u32 {
        let e = self.nodes.len() as u32;
        let t = self.side(text);
        let mut n = self.blank(a::SPAN, parent);
        n.idx = 0;
        if !text.is_empty() {
            n.first = e + 1;
            n.last = e + 1;
        }
        self.nodes.push(n);
        if !text.is_empty() {
            let mut k = self.blank(a::TEXT, e);
            k.text = t;
            self.nodes.push(k);
        }
        let p = &mut self.nodes[parent as usize];
        if p.first == NIL {
            p.first = e;
            p.last = e;
        } else if at_end {
            let last = std::mem::replace(&mut p.last, e);
            self.nodes[last as usize].next = e;
            self.nodes[e as usize].prev = last;
        } else {
            let first = std::mem::replace(&mut p.first, e);
            self.nodes[e as usize].next = first;
        }
        e
    }

    /// Adds or removes an attribute without a value.
    pub fn toggle(&mut self, i: u32, name: u32) {
        if i as usize >= self.nodes.len() {
            return;
        }
        let (s, e) = self.n(i).attrs;
        let from = self.attrs.len() as u32;
        let mut kept: Vec<_> = self.attrs[s as usize..e as usize].iter().copied().filter(|a| a.0 != name).collect();
        if kept.len() == (e - s) as usize {
            kept.push((name, Str::default()));
        }
        self.attrs.extend(kept);
        self.nodes[i as usize].attrs = (from, self.attrs.len() as u32);
    }

    fn side(&mut self, s: &str) -> Str {
        let off = self.side.len() as u32 | SIDE;
        self.side.push_str(s);
        Str { off, len: s.len() as u32 }
    }

    fn blank(&self, tag: u32, parent: u32) -> Node {
        Node { tag, parent, prev: NIL, next: NIL, first: NIL, last: NIL, idx: 0, id: 0, text: Str::default(), attrs: (0, 0), classes: (0, 0) }
    }
}

pub struct Kids<'a>(&'a [Node], u32);
impl Iterator for Kids<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        let n = self.1;
        if n == NIL {
            return None;
        }
        self.1 = self.0[n as usize].next;
        Some(n)
    }
}

struct Builder<'d, 'a> {
    d: &'d mut Doc<'a>,
    open: Vec<u32>,
    after_head: bool,
}

impl<'a> Builder<'_, 'a> {
    fn run(&mut self) {
        self.push(a::HTML, (0, 0), (0, 0), 0);
        self.push(a::HEAD, (0, 0), (0, 0), 0);
        self.d.head = 1;
        let src = self.d.src;
        let b = src.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let lt = find(b, i, b'<').unwrap_or(b.len());
            let markup = b.get(lt + 1).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?'));
            let end = if markup || lt == b.len() { lt } else { lt + 1 };
            if end > i {
                self.text(i, end);
            }
            i = end;
            if !markup {
                continue;
            }
            match b[lt + 1] {
                b'!' if src[lt..].starts_with("<!--") => i = src[lt + 4..].find("-->").map_or(b.len(), |x| lt + 4 + x + 3),
                b'!' | b'?' => i = find(b, lt, b'>').map_or(b.len(), |x| x + 1),
                b'/' => {
                    let e = find(b, lt, b'>').unwrap_or(b.len());
                    let name = src[lt + 2..e].split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
                    if let Some(t) = self.d.atom(&name) {
                        self.close(t);
                    }
                    i = (e + 1).min(b.len());
                }
                _ => i = self.start(lt),
            }
        }
        self.ensure_body();
    }

    fn ensure_body(&mut self) {
        if self.d.body == NIL {
            self.open.truncate(1);
            self.d.body = self.push(a::BODY, (0, 0), (0, 0), 0);
            self.after_head = true;
        }
    }

    fn text(&mut self, s: usize, e: usize) {
        let t = &self.d.src[s..e];
        let blank = t.bytes().all(|c| c.is_ascii_whitespace());
        if self.d.body == NIL {
            if blank {
                return;
            }
            self.ensure_body();
        }
        let parent = *self.open.last().unwrap();
        // Between table parts, blank text means nothing.
        if blank && matches!(self.d.n(parent).tag, a::TABLE | a::TBODY | a::THEAD | a::TFOOT | a::TR | a::UL | a::OL | a::SELECT | a::COLGROUP) {
            return;
        }
        let text = self.decoded(s, e, false);
        self.leaf(text);
    }

    fn leaf(&mut self, text: Str) {
        let parent = *self.open.last().unwrap();
        let mut n = self.d.blank(a::TEXT, parent);
        n.text = text;
        self.attach(n);
    }

    fn decoded(&mut self, s: usize, e: usize, attr: bool) -> Str {
        let t = &self.d.src[s..e];
        if !t.as_bytes().contains(&b'&') {
            return Str { off: s as u32, len: (e - s) as u32 };
        }
        let off = self.d.side.len();
        decode(t, attr, &mut self.d.side);
        Str { off: off as u32 | SIDE, len: (self.d.side.len() - off) as u32 }
    }

    fn attach(&mut self, mut n: Node) -> u32 {
        let i = self.d.nodes.len() as u32;
        if n.parent != NIL {
            let last = self.d.n(n.parent).last;
            n.prev = last;
            if n.tag != a::TEXT {
                let mut p = last;
                while p != NIL && self.d.n(p).tag == a::TEXT {
                    p = self.d.n(p).prev;
                }
                n.idx = if p == NIL { 1 } else { self.d.n(p).idx + 1 };
            }
            if last == NIL {
                self.d.nodes[n.parent as usize].first = i;
            } else {
                self.d.nodes[last as usize].next = i;
            }
            self.d.nodes[n.parent as usize].last = i;
        }
        self.d.nodes.push(n);
        i
    }

    fn push(&mut self, tag: u32, attrs: (u32, u32), classes: (u32, u32), id: u32) -> u32 {
        let mut n = self.d.blank(tag, self.open.last().copied().unwrap_or(NIL));
        n.attrs = attrs;
        n.classes = classes;
        n.id = id;
        let i = self.attach(n);
        self.open.push(i);
        i
    }

    fn tag_at(&self, k: usize) -> u32 {
        self.d.n(self.open[k]).tag
    }

    /// Closes the nearest open element of these tags, unless one of `walls` is in between.
    fn close_near(&mut self, tags: &[u32], walls: &[u32]) {
        for k in (1..self.open.len()).rev() {
            let t = self.tag_at(k);
            if tags.contains(&t) {
                self.open.truncate(k);
                return;
            }
            if walls.contains(&t) {
                return;
            }
        }
    }

    fn close(&mut self, t: u32) {
        match t {
            a::HTML | a::BODY => return,
            a::HEAD => {
                if self.d.body == NIL {
                    self.after_head = true;
                }
                return;
            }
            a::P | a::BR => {
                let before = self.open.len();
                self.close_near(&[t], WALLS);
                if self.open.len() == before && self.d.body != NIL {
                    // A loose end tag still makes an empty element.
                    self.push(t, (0, 0), (0, 0), 0);
                    self.open.pop();
                }
                return;
            }
            a::H1 | a::H2 | a::H3 | a::H4 | a::H5 | a::H6 => return self.close_near(&[a::H1, a::H2, a::H3, a::H4, a::H5, a::H6], WALLS),
            a::TABLE => return self.close_near(&[t], &[]),
            a::TR | a::TBODY | a::THEAD | a::TFOOT | a::TD | a::TH | a::CAPTION => return self.close_near(&[t], &[a::TABLE]),
            _ => {}
        }
        // A button nobody closed ends with the box around it, or it would swallow the rest of the page.
        self.close_near(&[t], if t == a::OBJECT { &[a::TABLE, a::TD, a::TH] } else { &[a::TABLE, a::TD, a::TH, a::CAPTION, a::OBJECT] });
    }

    fn start(&mut self, lt: usize) -> usize {
        let src = self.d.src;
        let b = src.as_bytes();
        let mut i = lt + 1;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
            i += 1;
        }
        let tag = self.name_at(lt + 1, i);
        let a0 = self.d.attrs.len() as u32;
        let c0 = self.d.classes.len() as u32;
        let mut id = 0;
        let mut self_closed = false;
        loop {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
                self_closed = b[i] == b'/';
                i += 1;
            }
            if i >= b.len() {
                break;
            }
            if b[i] == b'>' {
                i += 1;
                break;
            }
            self_closed = false;
            let s = i;
            i += 1;
            while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'>' | b'/' | b'=') {
                i += 1;
            }
            let name = self.name_at(s, i);
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let mut val = Str { off: 0, len: 0 };
            if b.get(j) == Some(&b'=') {
                j += 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                let (s, e);
                match b.get(j) {
                    Some(&q @ (b'"' | b'\'')) => {
                        s = j + 1;
                        e = find(b, s, q).unwrap_or(b.len());
                        i = (e + 1).min(b.len());
                    }
                    _ => {
                        s = j;
                        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                            j += 1;
                        }
                        e = j;
                        i = j;
                    }
                }
                val = self.decoded(s, e, true);
            }
            // The first of two equal attributes counts.
            if self.d.attrs[a0 as usize..].iter().any(|x| x.0 == name) {
                continue;
            }
            self.d.attrs.push((name, val));
            if name == a::CLASS {
                let v = self.d.s(val).to_string();
                for c in v.split_ascii_whitespace() {
                    let c = self.d.intern(c);
                    self.d.classes.push(c);
                }
            } else if name == a::ID && val.len > 0 {
                let v = self.d.s(val).to_string();
                id = self.d.intern(&v);
            }
        }
        let attrs = (a0, self.d.attrs.len() as u32);
        let classes = (c0, self.d.classes.len() as u32);

        match tag {
            a::HTML | a::BODY => {
                if tag == a::BODY {
                    self.ensure_body();
                }
                let n = &mut self.d.nodes[if tag == a::HTML { HTML } else { self.d.body } as usize];
                if n.attrs.0 == n.attrs.1 {
                    n.attrs = attrs;
                    n.classes = classes;
                    n.id = id;
                }
                return i;
            }
            a::HEAD => return i,
            _ => {}
        }
        if self.d.body == NIL {
            let head = matches!(tag, a::META | a::LINK | a::TITLE | a::STYLE | a::SCRIPT | a::BASE | a::TEMPLATE | a::NOSCRIPT);
            if !head || (self.after_head && tag == a::NOSCRIPT) {
                self.ensure_body();
            } else if tag == a::NOSCRIPT {
                // Its styles are wanted: there is no script here.
                return i;
            }
        }
        self.imply(tag);
        let e = self.push(tag, attrs, classes, id);
        if VOID.contains(&tag) {
            self.open.pop();
            return i;
        }
        let raw = match tag {
            a::SCRIPT => "script",
            a::STYLE => "style",
            a::TITLE => "title",
            a::TEXTAREA => "textarea",
            a::IFRAME => "iframe",
            a::TEMPLATE => "template",
            a::SVG => "svg",
            _ => {
                // Real pages nest a few dozen deep; a hostile one must not use up the stack.
                if self.open.len() > 400 {
                    self.open.pop();
                }
                return i;
            }
        };
        self.open.pop();
        if self_closed && tag == a::SVG {
            return i;
        }
        let (stop, after) = raw_end(src, i, raw, tag == a::SVG || tag == a::TEMPLATE);
        match tag {
            a::SCRIPT => self.d.script_bytes += stop - i,
            a::TEMPLATE => self.d.shadows += u32::from(self.d.has(e, a::SHADOWROOTMODE)),
            // The whole element, markup included: it goes to the drawing library as it is.
            a::SVG => self.d.nodes[e as usize].text = Str { off: lt as u32, len: (after - lt) as u32 },
            a::STYLE => self.d.nodes[e as usize].text = Str { off: i as u32, len: (stop - i) as u32 },
            a::TITLE | a::TEXTAREA => {
                let t = self.decoded(i, stop, false);
                self.d.nodes[e as usize].text = t;
            }
            _ => {}
        }
        after
    }

    fn name_at(&mut self, s: usize, e: usize) -> u32 {
        let n = &self.d.src[s..e];
        if let Some(x) = self.d.atom(n) {
            return x;
        }
        self.d.intern(&n.to_ascii_lowercase())
    }

    fn imply(&mut self, tag: u32) {
        if CLOSES_P.contains(&tag) {
            self.close_near(&[a::P], WALLS);
        }
        match tag {
            a::LI => self.close_near(&[a::LI], &[a::UL, a::OL, a::MENU, a::TABLE, a::TD, a::TH]),
            a::DT | a::DD => self.close_near(&[a::DT, a::DD], &[a::DL, a::TABLE, a::TD, a::TH]),
            a::OPTION => self.close_near(&[a::OPTION], &[a::SELECT, a::OPTGROUP]),
            a::OPTGROUP => self.close_near(&[a::OPTGROUP], &[a::SELECT]),
            a::RT | a::RP => self.close_near(&[a::RT, a::RP], &[a::RUBY]),
            a::A => self.close_near(&[a::A], WALLS),
            a::BUTTON => self.close_near(&[a::BUTTON], &[a::TABLE, a::TD, a::TH, a::CAPTION, a::OBJECT]),
            a::H1 | a::H2 | a::H3 | a::H4 | a::H5 | a::H6 => {
                if (a::H1..=a::H6).contains(&self.tag_at(self.open.len() - 1)) {
                    self.open.pop();
                }
            }
            a::TD | a::TH => {
                self.close_near(&[a::TD, a::TH], &[a::TR, a::TABLE]);
                self.table_part(a::TR);
            }
            a::TR => {
                self.close_near(&[a::TR], &[a::TABLE]);
                self.table_part(a::TBODY);
            }
            a::TBODY | a::THEAD | a::TFOOT | a::CAPTION | a::COLGROUP => {
                self.close_near(&[a::TBODY, a::THEAD, a::TFOOT, a::CAPTION, a::COLGROUP], &[a::TABLE]);
            }
            _ => {}
        }
    }

    /// Adds the row or body that the source left out.
    fn table_part(&mut self, part: u32) {
        let top = self.tag_at(self.open.len() - 1);
        if part == a::TR && matches!(top, a::TABLE | a::TBODY | a::THEAD | a::TFOOT) {
            self.table_part(a::TBODY);
            self.push(a::TR, (0, 0), (0, 0), 0);
        } else if part == a::TBODY {
            if matches!(top, a::CAPTION | a::COLGROUP) {
                self.open.pop();
                return self.table_part(part);
            }
            if top == a::TABLE {
                self.push(a::TBODY, (0, 0), (0, 0), 0);
            }
        }
    }
}

fn find(b: &[u8], from: usize, c: u8) -> Option<usize> {
    b[from..].iter().position(|x| *x == c).map(|x| from + x)
}

/// Where a raw element's content stops, and where its end tag stops.
fn raw_end(src: &str, from: usize, name: &str, nested: bool) -> (usize, usize) {
    let b = src.as_bytes();
    let is = |at: usize| {
        b.get(at..at + name.len()).is_some_and(|x| x.eq_ignore_ascii_case(name.as_bytes()))
            && b.get(at + name.len()).is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'-')
    };
    let mut depth = 0;
    let mut i = from;
    while let Some(lt) = find(b, i, b'<') {
        if b.get(lt + 1) == Some(&b'/') && is(lt + 2) {
            let e = find(b, lt, b'>').map_or(b.len(), |x| x + 1);
            if depth == 0 {
                return (lt, e);
            }
            depth -= 1;
        } else if nested && is(lt + 1) {
            let e = find(b, lt, b'>').unwrap_or(b.len());
            if b[e - 1] != b'/' {
                depth += 1;
            }
        }
        i = lt + 1;
    }
    (b.len(), b.len())
}

pub fn decode(t: &str, attr: bool, out: &mut String) {
    let mut rest = t;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p + 1..];
        let b = rest.as_bytes();
        if b.first() == Some(&b'#') {
            let hex = matches!(b.get(1), Some(b'x' | b'X'));
            let s = if hex { 2 } else { 1 };
            let e = s + b[s.min(b.len())..].iter().take_while(|c| if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() }).count();
            if let Some(c) = (e > s).then(|| u32::from_str_radix(&rest[s..e], if hex { 16 } else { 10 }).unwrap_or(0xFFFD)) {
                out.push(win1252(c));
                rest = &rest[e..];
                rest = rest.strip_prefix(';').unwrap_or(rest);
                continue;
            }
        } else {
            let e = b.iter().take_while(|c| c.is_ascii_alphanumeric()).count();
            let name = &rest[..e];
            let semi = b.get(e) == Some(&b';');
            // In addresses `&copy=1` is a parameter, not a sign.
            if semi || !(attr && matches!(b.get(e), Some(b'='))) {
                if let Some(c) = entity(name).filter(|_| semi || LOOSE.contains(&name)) {
                    out.push_str(c);
                    rest = &rest[e + usize::from(semi)..];
                    continue;
                }
            }
        }
        out.push('&');
    }
    out.push_str(rest);
}

fn win1252(c: u32) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039, 0x152, 0x8D, 0x17D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C,
        0x201D, 0x2022, 0x2013, 0x2014, 0x2DC, 0x2122, 0x161, 0x203A, 0x153, 0x9D, 0x17E, 0x178,
    ];
    let c = if (0x80..0xA0).contains(&c) { HIGH[c as usize - 0x80] as u32 } else { c };
    char::from_u32(c).filter(|c| *c != '\0').unwrap_or('\u{FFFD}')
}

/// Names that count without their semicolon.
const LOOSE: &[&str] = &["amp", "lt", "gt", "quot", "nbsp", "copy", "reg", "AMP", "LT", "GT", "QUOT"];

fn entity(n: &str) -> Option<&'static str> {
    // name=char pairs; the common part of the standard's two thousand.
    const T: &str = "amp=& AMP=& lt=< LT=< gt=> GT=> quot=\" QUOT=\" apos=' copy=© reg=® trade=™ hellip=… mldr=… mdash=— ndash=– horbar=― lsquo=‘ rsquo=’ \
rsquor=’ sbquo=‚ ldquo=“ rdquo=” rdquor=” bdquo=„ lsaquo=‹ rsaquo=› laquo=« raquo=» bull=• bullet=• middot=· centerdot=· sdot=⋅ para=¶ sect=§ dagger=† Dagger=‡ \
deg=° plusmn=± pm=± times=× divide=÷ div=÷ minus=− frac12=½ half=½ frac14=¼ frac34=¾ frac13=⅓ frac23=⅔ sup1=¹ sup2=² sup3=³ permil=‰ prime=′ Prime=″ \
micro=µ cent=¢ pound=£ yen=¥ euro=€ curren=¤ fnof=ƒ larr=← rarr=→ uarr=↑ darr=↓ harr=↔ lArr=⇐ rArr=⇒ uArr=⇑ dArr=⇓ hArr=⇔ crarr=↵ rarrw=↝ nearr=↗ \
larrhk=↩ check=✓ cross=✗ star=☆ starf=★ phone=☎ hearts=♥ spades=♠ clubs=♣ diams=♦ loz=◊ female=♀ male=♂ sung=♪ flat=♭ natural=♮ sharp=♯ \
infin=∞ ne=≠ le=≤ leq=≤ ge=≥ geq=≥ asymp=≈ approx=≈ equiv=≡ sim=∼ cong=≅ prop=∝ sum=∑ prod=∏ radic=√ int=∫ part=∂ nabla=∇ isin=∈ notin=∉ ni=∋ cap=∩ \
cup=∪ sub=⊂ sup=⊃ sube=⊆ supe=⊇ nsub=⊄ empty=∅ forall=∀ exist=∃ and=∧ or=∨ not=¬ oplus=⊕ otimes=⊗ perp=⊥ ang=∠ there4=∴ lceil=⌈ rceil=⌉ \
lfloor=⌊ rfloor=⌋ lang=⟨ rang=⟩ oline=‾ frasl=⁄ image=ℑ real=ℜ weierp=℘ alefsym=ℵ ordf=ª ordm=º iexcl=¡ iquest=¿ brvbar=¦ uml=¨ macr=¯ acute=´ cedil=¸ \
circ=ˆ tilde=˜ szlig=ß Agrave=À Aacute=Á Acirc=Â Atilde=Ã Auml=Ä Aring=Å AElig=Æ Ccedil=Ç Egrave=È Eacute=É Ecirc=Ê Euml=Ë Igrave=Ì Iacute=Í \
Icirc=Î Iuml=Ï ETH=Ð Ntilde=Ñ Ograve=Ò Oacute=Ó Ocirc=Ô Otilde=Õ Ouml=Ö Oslash=Ø Ugrave=Ù Uacute=Ú Ucirc=Û Uuml=Ü Yacute=Ý THORN=Þ agrave=à aacute=á acirc=â \
atilde=ã auml=ä aring=å aelig=æ ccedil=ç egrave=è eacute=é ecirc=ê euml=ë igrave=ì iacute=í icirc=î iuml=ï eth=ð ntilde=ñ ograve=ò oacute=ó ocirc=ô \
otilde=õ ouml=ö oslash=ø ugrave=ù uacute=ú ucirc=û uuml=ü yacute=ý thorn=þ yuml=ÿ OElig=Œ oelig=œ Scaron=Š scaron=š Yuml=Ÿ Zcaron=Ž zcaron=ž ccaron=č \
Ccaron=Č cacute=ć eogon=ę aogon=ą lstrok=ł Lstrok=Ł nacute=ń sacute=ś zacute=ź zdot=ż rcaron=ř ecaron=ě abreve=ă amacr=ā emacr=ē imacr=ī omacr=ō umacr=ū \
gbreve=ğ inodot=ı scedil=ş Alpha=Α Beta=Β Gamma=Γ Delta=Δ Epsilon=Ε Zeta=Ζ Eta=Η Theta=Θ Iota=Ι Kappa=Κ Lambda=Λ Mu=Μ Nu=Ν Xi=Ξ Omicron=Ο Pi=Π Rho=Ρ \
Sigma=Σ Tau=Τ Upsilon=Υ Phi=Φ Chi=Χ Psi=Ψ Omega=Ω alpha=α beta=β gamma=γ delta=δ epsilon=ε epsi=ε zeta=ζ eta=η theta=θ iota=ι kappa=κ lambda=λ mu=μ nu=ν \
xi=ξ omicron=ο pi=π rho=ρ sigmaf=ς sigma=σ tau=τ upsilon=υ phi=φ chi=χ psi=ψ omega=ω num=# lpar=( rpar=) lsqb=[ lbrack=[ rsqb=] rbrack=] lcub={ lbrace={ rcub=} \
rbrace=} sol=/ bsol=\\ lowbar=_ hyphen=‐ dash=‐ verbar=| vert=| ast=* commat=@ dollar=$ percnt=% plus=+ equals== colon=: semi=; comma=, period=. excl=! quest=? grave=` \
Hat=^ hairsp=\u{200A} blacksquare=▪ squ=□ utri=▵ dtri=▿ utrif=▴ dtrif=▾ ltrif=◂ rtrif=▸ hearts=♥";
    match n {
        "nbsp" => return Some("\u{A0}"),
        "ensp" => return Some("\u{2002}"),
        "emsp" => return Some("\u{2003}"),
        "thinsp" => return Some("\u{2009}"),
        "zwnj" => return Some("\u{200C}"),
        "zwj" => return Some("\u{200D}"),
        "lrm" | "rlm" => return Some(""),
        "shy" => return Some("\u{AD}"),
        "NewLine" => return Some("\n"),
        "Tab" => return Some("\t"),
        "ZeroWidthSpace" | "NoBreak" => return Some("\u{200B}"),
        _ => {}
    }
    T.split(' ').find_map(|p| p.strip_prefix(n)?.strip_prefix('='))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(s: &str) -> String {
        let d = Doc::parse(s);
        fn w(d: &Doc, i: u32, o: &mut String) {
            for k in d.kids(i) {
                if d.n(k).tag == a::TEXT {
                    o.push_str(d.text(k));
                } else {
                    o.push('<');
                    o.push_str(d.name(d.n(k).tag));
                    o.push(' ');
                    w(d, k, o);
                    o.push('>');
                }
            }
        }
        let mut o = String::new();
        w(&d, d.body, &mut o);
        o
    }

    #[test]
    fn a_button_left_open() {
        let d = Doc::parse("<nav><form><button value=x /><input></form></nav><main>text</main>");
        let main = d.below(d.body).find(|n| d.name(d.n(*n).tag) == "main").unwrap();
        assert_eq!(d.n(main).parent, d.body);
    }

    #[test]
    fn implied_ends() {
        assert_eq!(tree("<p>a<p>b<div>c</div>"), "<p a><p b><div c>");
        assert_eq!(tree("<ul><li>a<li>b<ul><li>c</ul></ul>d"), "<ul <li a><li b<ul <li c>>>>d");
        assert_eq!(tree("<dl><dt>a<dd>b<dt>c</dl>"), "<dl <dt a><dd b><dt c>>");
        assert_eq!(tree("<table><tr><td>a<td>b<tr><td><table><td>c</table></table>x"), "<table <tbody <tr <td a><td b>><tr <td <table <tbody <tr <td c>>>>>>>>x");
    }

    #[test]
    fn loose_ends_do_not_cross_cells() {
        assert_eq!(tree("<div><table><td></div>x</table>y</div>z"), "<div <table <tbody <tr <td x>>>>y>z");
        assert_eq!(tree("a</span>b"), "ab");
    }

    #[test]
    fn head_and_body() {
        let d = Doc::parse("<!doctype html><html class=x><head><title>A &amp; B</title><style>p>a{}</style></head><body class='q r'><p>hi");
        assert_eq!(d.text(d.kids(d.head).next().unwrap()), "A & B");
        assert_eq!(d.classes(HTML).len(), 1);
        assert_eq!(d.classes(d.body).len(), 2);
        assert_eq!(d.text(d.kids(d.head).nth(1).unwrap()), "p>a{}");
    }

    #[test]
    fn raw_parts() {
        assert_eq!(tree("<script>if(a<b)'<p>'</script>x"), "x");
        let d = Doc::parse("<p><svg width=1><g><svg></svg></g></svg>t");
        let p = d.kids(d.body).next().unwrap();
        let s = d.kids(p).next().unwrap();
        assert_eq!(d.text(s), "<svg width=1><g><svg></svg></g></svg>");
        assert_eq!(tree("a < b <3"), "a < b <3");
    }

    #[test]
    fn entities() {
        let mut o = String::new();
        decode("&lt;&nbsp;&#8212;&#x41;&#150;&bogus;&amp &eacute;", false, &mut o);
        assert_eq!(o, "<\u{A0}—A–&bogus;& é");
        o.clear();
        decode("?a=1&copy=2&amp;b", true, &mut o);
        assert_eq!(o, "?a=1&copy=2&b");
    }

    #[test]
    fn broken_input_does_not_panic() {
        for s in ["<", "<a", "<a b", "<a b=", "<a b='", "</", "<!", "<!--", "<svg", "<svg>", "<title>", "<td>", "&", "&#", "&#x", "<p></table></p>", "é<é>é"] {
            tree(s);
        }
    }
}
