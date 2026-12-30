//! Style sheets, linked like object files: the page's names are the symbol table. A selector that
//! asks for a class, id or tag the page does not have is dropped as soon as that name is read, and
//! the declarations of a rule are only read the first time something matches it.

use std::cell::OnceCell;

use crate::html::{a, Doc, Map, HTML, NIL};
use crate::style::{self, call, commas, declare, unquote, words, Set, Units};

/// What the page is made for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
    /// The view, in CSS pixels.
    pub w: f32,
    pub h: f32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
    pub dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Comb {
    Below,
    Child,
    Next,
    Later,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Has,
    Is,
    Word,
    Dash,
    Start,
    End,
    Any,
}

#[derive(Debug)]
enum S {
    Tag(u32),
    Id(u32),
    Class(u32),
    Attr(u32, Op, String, bool),
    Root,
    Nth { a: i32, b: i32, last: bool, typed: bool },
    Only,
    Empty,
    Checked,
    Disabled(bool),
    Link,
    Lang(String),
    Not(Vec<Sel>),
    Is(Vec<Sel>),
    Has(Vec<(Comb, Sel)>),
    Comb(Comb),
}

/// Right to left: the element itself first.
#[derive(Debug)]
struct Sel {
    parts: Vec<S>,
    spec: u32,
    pseudo: u8,
}

struct Rule {
    sel: Sel,
    key: u64,
    block: u32,
}

struct Block<'a> {
    src: &'a str,
    sets: OnceCell<Vec<(bool, Set<'a>)>>,
}

pub const BEFORE: u8 = 1;
pub const AFTER: u8 = 2;

/// Rank of attributes such as `bgcolor`: over the built-in sheet, under everything the page says.
pub const ATTRS: u64 = 1 << 48;

#[derive(Default)]
pub struct Css<'a> {
    rules: Vec<Rule>,
    blocks: Vec<Block<'a>>,
    ids: Map<u32, Vec<u32>>,
    classes: Map<u32, Vec<u32>>,
    tags: Map<u32, Vec<u32>>,
    any: Vec<u32>,
    layers: Vec<String>,
    /// Defaults from `@property`.
    pub vars: Vec<(&'a str, &'a str)>,
    /// Selectors read, and how many were kept.
    pub seen: usize,
}

pub struct Hit {
    pub key: u64,
    pub block: u32,
    pub pseudo: u8,
}

impl<'a> Css<'a> {
    pub fn kept(&self) -> usize {
        self.rules.len()
    }

    /// The built-in sheet: must come first.
    pub fn add_base(&mut self, src: &'a str, doc: &Doc, env: &Env) {
        self.sheet(src, doc, env, Some(0), "", 0);
    }

    pub fn add(&mut self, src: &'a str, doc: &Doc, env: &Env, layer: Option<&str>) {
        let rank = layer.map(|l| self.layer(l, ""));
        // XHTML pages may wrap a sheet like this.
        let src = src.trim();
        let src = src.strip_prefix("<![CDATA[").map_or(src, |s| s.strip_suffix("]]>").unwrap_or(s));
        self.sheet(src, doc, env, rank, layer.unwrap_or(""), 0);
    }

    fn layer(&mut self, name: &str, outer: &str) -> u64 {
        let full = if outer.is_empty() { name.to_string() } else { format!("{outer}.{name}") };
        let i = self.layers.iter().position(|l| *l == full).unwrap_or_else(|| {
            self.layers.push(full);
            self.layers.len() - 1
        });
        2 + i.min(60000) as u64
    }

    fn sheet(&mut self, src: &'a str, doc: &Doc, env: &Env, rank: Option<u64>, layer: &str, depth: u8) {
        if depth > 12 {
            return;
        }
        let b = src.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i].is_ascii_whitespace() || b[i] == b';' || b[i] == b'}' {
                i += 1;
                continue;
            }
            if src[i..].starts_with("<!--") {
                i += 4;
                continue;
            }
            if src[i..].starts_with("-->") {
                i += 3;
                continue;
            }
            let (at, stop) = head_end(b, i);
            let head = src[i..at].trim();
            if stop != b'{' {
                if let Some(l) = head.strip_prefix("@layer") {
                    for n in commas(l) {
                        self.layer(n, layer);
                    }
                }
                i = at + 1;
                continue;
            }
            let end = block_end(b, at + 1);
            let body = &src[at + 1..end];
            i = end + 1;
            if let Some(rule) = head.strip_prefix('@') {
                let n = rule.bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'-').count();
                let q = rule[n..].trim();
                match &rule[..n] {
                    "media" if media(q, env) => self.sheet(body, doc, env, rank, layer, depth + 1),
                    "supports" if supports(q) => self.sheet(body, doc, env, rank, layer, depth + 1),
                    "layer" => {
                        let name = if q.is_empty() { format!("#{}", self.layers.len()) } else { q.to_string() };
                        let r = self.layer(&name, layer);
                        let full = if layer.is_empty() { name } else { format!("{layer}.{name}") };
                        self.sheet(body, doc, env, Some(r), &full, depth + 1);
                    }
                    "property" => {
                        for (n, v, _) in declarations(body) {
                            if n == "initial-value" {
                                self.vars.push((q, v));
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            self.rule(head, body, doc, env, rank, layer, depth);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rule(&mut self, head: &str, body: &'a str, doc: &Doc, env: &Env, rank: Option<u64>, layer: &str, depth: u8) {
        let mut sels = Vec::new();
        for s in commas(head) {
            self.seen += 1;
            sels.extend(Parser { doc, b: s.as_bytes(), s, i: 0 }.selector());
        }
        if !body.as_bytes().contains(&b'{') {
            if !sels.is_empty() {
                self.push(sels, body, rank);
            }
            return;
        }
        if depth > 12 || (sels.is_empty() && !head.contains(['&', ':'])) {
            // Rules nested in one that cannot match cannot match either.
            return;
        }
        // Nested rules: plain runs of declarations keep the outer selector, the rest are rewritten
        // to stand alone.
        let b = body.as_bytes();
        let mut i = 0;
        let mut plain = 0;
        while i < b.len() {
            let (at, stop) = head_end(b, i);
            if stop != b'{' {
                i = at + 1;
                continue;
            }
            let inner = body[i..at].trim();
            let end = block_end(b, at + 1);
            if inner.starts_with("--") {
                i = end + 1;
                continue;
            }
            self.nested_plain(head, &body[plain..i], doc, rank);
            let nb = &body[at + 1..end];
            if let Some(rule) = inner.strip_prefix('@') {
                let yes = match rule.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("") {
                    "media" => media(&rule[5..], env),
                    "supports" => supports(&rule[8..]),
                    "layer" => true,
                    _ => false,
                };
                if yes {
                    self.rule(head, nb, doc, env, rank, layer, depth + 1);
                }
            } else {
                let full: Vec<String> = commas(inner)
                    .map(|s| if s.contains('&') { s.replace('&', &format!(":is({head})")) } else { format!(":is({head}) {s}") })
                    .collect();
                self.rule(&full.join(","), nb, doc, env, rank, layer, depth + 1);
            }
            i = end + 1;
            plain = i;
        }
        self.nested_plain(head, body.get(plain..).unwrap_or(""), doc, rank);
    }

    fn nested_plain(&mut self, head: &str, body: &'a str, doc: &Doc, rank: Option<u64>) {
        if body.trim().is_empty() {
            return;
        }
        let sels: Vec<Sel> = commas(head).filter_map(|s| Parser { doc, b: s.as_bytes(), s, i: 0 }.selector()).collect();
        if !sels.is_empty() {
            self.push(sels, body, rank);
        }
    }

    fn push(&mut self, sels: Vec<Sel>, body: &'a str, rank: Option<u64>) {
        let block = self.blocks.len() as u32;
        self.blocks.push(Block { src: body, sets: OnceCell::new() });
        for sel in sels {
            let i = self.rules.len() as u32;
            let mut place = 0;
            let mut by = 0;
            for p in &sel.parts {
                match p {
                    S::Comb(_) => break,
                    S::Id(n) => {
                        place = 3;
                        by = *n;
                    }
                    S::Class(n) if place < 2 => {
                        place = 2;
                        by = *n;
                    }
                    S::Tag(n) if place < 1 => {
                        place = 1;
                        by = *n;
                    }
                    _ => {}
                }
            }
            match place {
                3 => self.ids.entry(by).or_default().push(i),
                2 => self.classes.entry(by).or_default().push(i),
                1 => self.tags.entry(by).or_default().push(i),
                _ => self.any.push(i),
            }
            let key = rank.unwrap_or(0xFFFF) << 48 | (sel.spec as u64) << 24 | (i as u64 & 0xFF_FFFF);
            self.rules.push(Rule { sel, key, block });
        }
    }

    /// Every rule for this element, weakest first.
    pub fn find(&self, doc: &Doc, el: u32, out: &mut Vec<Hit>) {
        out.clear();
        let n = doc.n(el);
        let mut test = |list: &[u32]| {
            for &r in list {
                let r = &self.rules[r as usize];
                if matches(doc, el, &r.sel.parts) {
                    out.push(Hit { key: r.key, block: r.block, pseudo: r.sel.pseudo });
                }
            }
        };
        test(&self.any);
        if let Some(l) = self.tags.get(&n.tag) {
            test(l);
        }
        for c in doc.classes(el) {
            if let Some(l) = self.classes.get(c) {
                test(l);
            }
        }
        if n.id != 0 {
            if let Some(l) = self.ids.get(&n.id) {
                test(l);
            }
        }
        out.sort_unstable_by_key(|h| h.key);
    }

    pub fn sets(&self, block: u32) -> &[(bool, Set<'a>)] {
        let b = &self.blocks[block as usize];
        b.sets.get_or_init(|| read_block(b.src))
    }
}

/// Reads declarations: also for `style` attributes.
pub fn read_block(src: &str) -> Vec<(bool, Set<'_>)> {
    let mut out = Vec::new();
    let mut tmp = Vec::new();
    for (n, v, imp) in declarations(src) {
        tmp.clear();
        declare(n, v, &mut tmp);
        out.extend(tmp.iter().map(|s| (imp, *s)));
    }
    out
}

fn declarations(src: &str) -> impl Iterator<Item = (&str, &str, bool)> {
    let b = src.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() {
            let s = i;
            i = value_end(b, i);
            let d = &src[s..i];
            i += 1;
            let Some((n, v)) = d.split_once(':') else { continue };
            let (n, mut v) = (n.trim(), v.trim());
            let mut imp = false;
            if let Some(p) = v.rfind('!') {
                if v[p + 1..].trim().eq_ignore_ascii_case("important") {
                    imp = true;
                    v = v[..p].trim_end();
                }
            }
            if !n.is_empty() && !n.contains(char::is_whitespace) {
                return Some((n, v, imp));
            }
        }
        None
    })
}

fn string_end(b: &[u8], mut i: usize) -> usize {
    let q = b[i];
    i += 1;
    while i < b.len() && b[i] != q {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    i
}

/// The `;` that ends a declaration; brackets may hold others, as in `url(data:a;b)`.
fn value_end(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0i32;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => i = string_end(b, i),
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => depth -= 1,
            b'\\' => i += 1,
            b';' if depth <= 0 => return i,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// The `{` or `;` that ends the head of a rule.
fn head_end(b: &[u8], mut i: usize) -> (usize, u8) {
    let mut depth = 0;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => i = string_end(b, i),
            b'(' => depth += 1,
            b')' => depth -= 1,
            b'\\' => i += 1,
            b';' if depth <= 0 => return (i, b';'),
            b'{' => return (i, b'{'),
            _ => {}
        }
        i += 1;
    }
    (b.len(), 0)
}

fn block_end(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => i = string_end(b, i),
            b'\\' => i += 1,
            b'{' => depth += 1,
            b'}' => {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// Removes comments once, so that nothing after this has to think of them.
pub fn strip_comments(s: String) -> String {
    if !s.contains("/*") {
        return s;
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut from) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => {
                // A quote left open ends at the line, or it would swallow the sheet.
                let e = string_end(b, i).min(b.len());
                i = match b[i..e].iter().position(|c| *c == b'\n') {
                    Some(n) if b[i + n - 1] != b'\\' => i + n,
                    _ => e + 1,
                };
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                out.push_str(&s[from..i]);
                i = s[i + 2..].find("*/").map_or(b.len(), |x| i + 2 + x + 2);
                from = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(s.get(from..).unwrap_or(""));
    out
}

/// `@import` lines at the top of a sheet: address, layer.
pub fn imports(src: &str, env: &Env) -> Vec<(String, Option<String>)> {
    let b = src.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let (at, stop) = head_end(b, i);
        let h = src[i..at].trim();
        if stop != b';' || !h.starts_with('@') {
            break;
        }
        i = at + 1;
        let Some(h) = h.strip_prefix("@import") else { continue };
        let mut w = words(h.trim());
        let Some(u) = w.next() else { continue };
        let url = style::url_in(u).unwrap_or(unquote(u)).to_string();
        let mut layer = None;
        let mut q = String::new();
        for x in w {
            if x == "layer" {
                layer = Some(format!("#{url}"));
            } else if let Some(l) = call(x, "layer") {
                layer = Some(l.to_string());
            } else if !x.starts_with("supports(") {
                q.push_str(x);
                q.push(' ');
            }
        }
        if q.is_empty() || media(&q, env) {
            v.push((url, layer));
        }
    }
    v
}

pub fn media(q: &str, env: &Env) -> bool {
    q.trim().is_empty() || commas(q).any(|q| media_one(&q.to_ascii_lowercase(), env))
}

fn media_one(q: &str, env: &Env) -> bool {
    let q = q.trim();
    if let Some(r) = q.strip_prefix("not ") {
        return !media_one(r, env);
    }
    let mut ok = true;
    let mut or = false;
    let mut neg = false;
    let mut first = true;
    // `screen and(min-width:1px)` appears in the wild.
    for w in words(&q.replace("and(", "and (")) {
        let v = match w {
            "and" | "only" => continue,
            "or" => {
                or = true;
                continue;
            }
            "not" => {
                neg = true;
                continue;
            }
            "all" | "screen" => true,
            _ if w.starts_with('(') => feature(w.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or(""), env),
            _ => false,
        } != std::mem::take(&mut neg);
        ok = if first { v } else if or { ok || v } else { ok && v };
        first = false;
    }
    ok
}

fn feature(f: &str, env: &Env) -> bool {
    let f = f.trim();
    if f.starts_with('(') || f.starts_with("not ") {
        return media_one(f, env);
    }
    let u = Units { em: 16.0, rem: 16.0, vw: env.w, vh: env.h };
    let len = |s: &str| style::len(s.trim()).map(|l| l.get(&u).px(0.0));
    let size = |n: &str| match n.trim() {
        "width" | "device-width" | "inline-size" => Some(env.w),
        "height" | "device-height" => Some(env.h),
        _ => None,
    };
    if f.contains(['<', '>']) {
        // `400px <= width < 700px`: every neighbouring pair has to hold.
        let mut vals: Vec<Option<f32>> = Vec::new();
        let mut ops: Vec<&str> = Vec::new();
        let b = f.as_bytes();
        let (mut s, mut i) = (0, 0);
        while i <= b.len() {
            if i == b.len() || matches!(b[i], b'<' | b'>') {
                let t = &f[s..i];
                vals.push(size(t).or_else(|| len(t)));
                if i < b.len() {
                    let e = i + 1 + usize::from(b.get(i + 1) == Some(&b'='));
                    ops.push(&f[i..e]);
                    i = e - 1;
                    s = e;
                }
            }
            i += 1;
        }
        return ops.iter().enumerate().all(|(k, o)| {
            let (Some(Some(x)), Some(Some(y))) = (vals.get(k), vals.get(k + 1)) else { return false };
            match *o {
                "<" => x < y,
                "<=" => x <= y,
                ">" => x > y,
                _ => x >= y,
            }
        });
    }
    let (n, v) = f.split_once(':').map_or((f, ""), |(n, v)| (n.trim(), v.trim()));
    match n {
        "min-width" | "min-device-width" => len(v).is_some_and(|l| env.w >= l),
        "max-width" | "max-device-width" => len(v).is_some_and(|l| env.w <= l),
        "min-height" => len(v).is_some_and(|l| env.h >= l),
        "max-height" => len(v).is_some_and(|l| env.h <= l),
        "width" | "color" | "scripting" if v.is_empty() => n != "scripting",
        "prefers-color-scheme" => v == if env.dark { "dark" } else { "light" },
        "prefers-reduced-motion" => v != "no-preference",
        "orientation" => (v == "landscape") == (env.w > env.h),
        // Nothing here reacts to the pointer being over it, so pages should show it all.
        "hover" | "any-hover" => v == "none",
        "pointer" | "any-pointer" => v == "fine",
        "scripting" => v == "none",
        "min-resolution" | "-webkit-min-device-pixel-ratio" => {
            let t = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            t.parse::<f32>().is_ok_and(|x| if v.ends_with("dpi") { env.scale * 96.0 >= x } else { env.scale >= x })
        }
        "display-mode" => v == "browser",
        "prefers-contrast" | "forced-colors" | "inverted-colors" | "prefers-reduced-transparency" => matches!(v, "no-preference" | "none"),
        "update" => v == "fast",
        _ => false,
    }
}

fn supports(q: &str) -> bool {
    let q = q.trim();
    if let Some(r) = q.strip_prefix("not").filter(|r| r.starts_with([' ', '('])) {
        return !supports(r);
    }
    let mut ok = true;
    let mut or = false;
    let mut first = true;
    let mut neg = false;
    for w in words(q) {
        let v = match w {
            "and" => continue,
            "or" => {
                or = true;
                continue;
            }
            "not" => {
                neg = true;
                continue;
            }
            _ if w.starts_with("selector(") => !w.contains("::-"),
            _ => {
                let Some(i) = w.strip_prefix('(').and_then(|x| x.strip_suffix(')')) else { return false };
                match i.split_once(':') {
                    Some((n, v)) if !n.contains('(') => {
                        // Grid lanes and sub-grids are not built, so pages should take their other way.
                        !v.contains("subgrid") && !v.contains("masonry") && declare(n.trim(), v.trim(), &mut Vec::new())
                    }
                    _ => supports(i),
                }
            }
        } != std::mem::take(&mut neg);
        ok = if first { v } else if or { ok || v } else { ok && v };
        first = false;
    }
    ok
}

struct Parser<'d, 's> {
    doc: &'d Doc<'d>,
    b: &'s [u8],
    s: &'s str,
    i: usize,
}

impl<'s> Parser<'_, 's> {
    fn name(&mut self) -> Option<std::borrow::Cow<'s, str>> {
        let st = self.i;
        let mut esc = false;
        while let Some(&c) = self.b.get(self.i) {
            if c == b'\\' {
                esc = true;
                self.i += 1;
                // Step over one whole character.
                while self.b.get(self.i + 1).is_some_and(|c| c & 0xC0 == 0x80) {
                    self.i += 1;
                }
            } else if !(c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c >= 0x80) {
                break;
            }
            self.i += 1;
        }
        self.i = self.i.min(self.b.len());
        // Nothing, when what came before ended within a character.
        let raw = self.s.get(st..self.i)?;
        if raw.is_empty() {
            return None;
        }
        Some(if esc { unescape(raw).into() } else { raw.into() })
    }

    fn ws(&mut self) -> bool {
        let s = self.i;
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.i > s
    }

    fn brackets(&mut self) -> Option<&'s str> {
        // At the opening bracket.
        let s = self.i + 1;
        let mut depth = 0;
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b'"' | b'\'' => self.i = string_end(self.b, self.i),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        self.i += 1;
                        return Some(self.s.get(s..self.i - 1)?.trim());
                    }
                }
                _ => {}
            }
            self.i += 1;
        }
        None
    }

    fn list(&self, s: &str) -> Vec<Sel> {
        commas(s).filter_map(|s| Parser { doc: self.doc, b: s.as_bytes(), s, i: 0 }.selector()).collect()
    }

    /// `None` when it is not valid, or can never match this page.
    fn selector(&mut self) -> Option<Sel> {
        let mut groups: Vec<(Option<Comb>, Vec<S>)> = Vec::new();
        let mut spec = 0u32;
        let mut pseudo = 0;
        self.ws();
        let mut comb = None;
        loop {
            let mut g = Vec::new();
            let st = self.i;
            while let Some(&c) = self.b.get(self.i) {
                match c {
                    b'*' => self.i += 1,
                    b'#' => {
                        self.i += 1;
                        g.push(S::Id(self.doc.atom(&self.name()?)?));
                        spec += 1 << 16;
                    }
                    b'.' => {
                        self.i += 1;
                        g.push(S::Class(self.doc.atom(&self.name()?)?));
                        spec += 1 << 8;
                    }
                    b'[' => {
                        spec += 1 << 8;
                        g.push(self.attr()?);
                    }
                    b':' => {
                        self.i += 1;
                        let double = self.b.get(self.i) == Some(&b':');
                        self.i += usize::from(double);
                        let n = self.name()?.to_ascii_lowercase();
                        let arg = if self.b.get(self.i) == Some(&b'(') { Some(self.brackets()?) } else { None };
                        if double || matches!(&n[..], "before" | "after") {
                            pseudo = match &n[..] {
                                "before" => BEFORE,
                                "after" => AFTER,
                                _ => return None,
                            };
                            spec += 1;
                        } else {
                            self.pseudo(&n, arg, &mut g, &mut spec)?;
                        }
                    }
                    c if c.is_ascii_alphabetic() || c == b'\\' || c >= 0x80 || c == b'_' => {
                        let n = self.name()?;
                        let t = self.doc.atom(&n).or_else(|| self.doc.atom(&n.to_ascii_lowercase()))?;
                        g.push(S::Tag(t));
                        spec += 1;
                    }
                    _ => break,
                }
            }
            if self.i == st {
                return None;
            }
            groups.push((comb, g));
            let space = self.ws();
            comb = Some(match self.b.get(self.i) {
                None => break,
                Some(b'>') => Comb::Child,
                Some(b'+') => Comb::Next,
                Some(b'~') => Comb::Later,
                Some(_) if space => {
                    continue_below(&mut comb);
                    continue;
                }
                _ => return None,
            });
            self.i += 1;
            self.ws();
        }
        let mut parts = Vec::new();
        while let Some((c, g)) = groups.pop() {
            parts.extend(g);
            if let Some(c) = c {
                parts.push(S::Comb(c));
            }
        }
        Some(Sel { parts, spec, pseudo })
    }

    fn attr(&mut self) -> Option<S> {
        self.i += 1;
        self.ws();
        let n = self.name()?.to_ascii_lowercase();
        let atom = self.doc.atom(&n)?;
        self.ws();
        let op = match self.b.get(self.i)? {
            b']' => {
                self.i += 1;
                return Some(S::Attr(atom, Op::Has, String::new(), false));
            }
            b'=' => Op::Is,
            b'~' => Op::Word,
            b'|' => Op::Dash,
            b'^' => Op::Start,
            b'$' => Op::End,
            b'*' => Op::Any,
            _ => return None,
        };
        self.i += if op == Op::Is { 1 } else { 2 };
        self.ws();
        let v = match self.b.get(self.i)? {
            b'"' | b'\'' => {
                let s = self.i;
                self.i = string_end(self.b, s) + 1;
                unescape(self.s.get(s + 1..self.i - 1)?)
            }
            _ => self.name()?.into_owned(),
        };
        self.ws();
        let mut ci = false;
        if matches!(self.b.get(self.i), Some(b'i' | b'I' | b's')) {
            ci = self.b[self.i] != b's';
            self.i += 1;
            self.ws();
        }
        if self.b.get(self.i) != Some(&b']') {
            return None;
        }
        self.i += 1;
        Some(S::Attr(atom, op, v, ci || matches!(atom, a::TYPE | a::ALIGN | a::DIR_ | a::LANG)))
    }

    fn pseudo(&mut self, n: &str, arg: Option<&str>, g: &mut Vec<S>, spec: &mut u32) -> Option<()> {
        let class = 1 << 8;
        let nth = |a, b, last, typed| S::Nth { a, b, last, typed };
        match n {
            "is" | "where" | "matches" | "-webkit-any" | "-moz-any" => {
                let l = self.list(arg?);
                if l.is_empty() {
                    return None;
                }
                if n != "where" {
                    *spec += l.iter().map(|s| s.spec).max().unwrap_or(0);
                }
                g.push(S::Is(l));
                return Some(());
            }
            "not" => {
                let arg = arg?;
                let l = self.list(arg);
                *spec += l.iter().map(|s| s.spec).max().unwrap_or(if arg.contains('#') { 1 << 16 } else if arg.contains(['.', '[', ':']) { class } else { 1 });
                if !l.is_empty() {
                    g.push(S::Not(l));
                }
                return Some(());
            }
            "has" => {
                let mut l = Vec::new();
                for s in commas(arg?) {
                    let (c, s) = match s.as_bytes().first()? {
                        b'>' => (Comb::Child, &s[1..]),
                        b'+' => (Comb::Next, &s[1..]),
                        b'~' => (Comb::Later, &s[1..]),
                        _ => (Comb::Below, s),
                    };
                    if let Some(x) = (Parser { doc: self.doc, b: s.as_bytes(), s, i: 0 }).selector() {
                        *spec += x.spec;
                        l.push((c, x));
                    }
                }
                if l.is_empty() {
                    return None;
                }
                g.push(S::Has(l));
                return Some(());
            }
            _ => {}
        }
        *spec += class;
        g.push(match n {
            "root" => S::Root,
            "first-child" => nth(0, 1, false, false),
            "last-child" => nth(0, 1, true, false),
            "first-of-type" => nth(0, 1, false, true),
            "last-of-type" => nth(0, 1, true, true),
            "only-child" => S::Only,
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let (a, b) = an_b(arg?)?;
                nth(a, b, n.contains("last"), n.ends_with("type"))
            }
            "empty" => S::Empty,
            "checked" => S::Checked,
            "disabled" => S::Disabled(true),
            "enabled" => S::Disabled(false),
            "link" | "any-link" => S::Link,
            "lang" => S::Lang(unquote(arg?).to_ascii_lowercase()),
            "scope" => S::Root,
            "defined" | "read-write" | "valid" => return Some(()),
            // Everything that needs a pointer, a keyboard or a script.
            _ => return None,
        });
        Some(())
    }
}

fn continue_below(c: &mut Option<Comb>) {
    *c = Some(Comb::Below);
}

fn an_b(s: &str) -> Option<(i32, i32)> {
    let s: String = s.to_ascii_lowercase().split_whitespace().collect();
    match &s[..] {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = s.split_once('n') else { return Some((0, s.parse().ok()?)) };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        _ => a.parse().ok()?,
    };
    Some((a, if b.is_empty() { 0 } else { b.trim_start_matches('+').parse().ok()? }))
}

pub fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.into();
    }
    let mut o = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        let mut h = String::new();
        while h.len() < 6 && it.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            h.push(it.next().unwrap());
        }
        if h.is_empty() {
            o.extend(it.next());
        } else {
            o.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
            if it.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                it.next();
            }
        }
    }
    o
}

fn matches(doc: &Doc, el: u32, parts: &[S]) -> bool {
    for (i, p) in parts.iter().enumerate() {
        if let S::Comb(c) = p {
            let rest = &parts[i + 1..];
            return match c {
                Comb::Child => {
                    let p = doc.n(el).parent;
                    p != NIL && matches(doc, p, rest)
                }
                Comb::Below => {
                    let mut p = doc.n(el).parent;
                    while p != NIL {
                        if matches(doc, p, rest) {
                            return true;
                        }
                        p = doc.n(p).parent;
                    }
                    false
                }
                Comb::Next => doc.prev_el(el).is_some_and(|p| matches(doc, p, rest)),
                Comb::Later => {
                    let mut p = doc.prev_el(el);
                    while let Some(x) = p {
                        if matches(doc, x, rest) {
                            return true;
                        }
                        p = doc.prev_el(x);
                    }
                    false
                }
            };
        }
        if !simple(doc, el, p) {
            return false;
        }
    }
    true
}

fn simple(doc: &Doc, el: u32, s: &S) -> bool {
    let n = doc.n(el);
    match s {
        S::Tag(t) => n.tag == *t,
        S::Id(i) => n.id == *i,
        S::Class(c) => doc.classes(el).contains(c),
        S::Attr(name, op, v, ci) => {
            let Some(x) = doc.attr(el, *name) else { return false };
            let (low, lowv);
            let (x, v) = if *ci {
                low = x.to_ascii_lowercase();
                lowv = v.to_ascii_lowercase();
                (&low[..], &lowv[..])
            } else {
                (x, &v[..])
            };
            match op {
                Op::Has => true,
                Op::Is => x == v,
                Op::Word => x.split_ascii_whitespace().any(|w| w == v),
                Op::Dash => x == v || x.strip_prefix(v).is_some_and(|r| r.starts_with('-')),
                Op::Start => !v.is_empty() && x.starts_with(v),
                Op::End => !v.is_empty() && x.ends_with(v),
                Op::Any => !v.is_empty() && x.contains(v),
            }
        }
        S::Root => el == HTML,
        S::Nth { a, b, last, typed } => {
            let mut k = 1;
            if !*last && !*typed {
                k = n.idx as i32;
            } else {
                let mut p = if *last { doc.next_el(el) } else { doc.prev_el(el) };
                while let Some(x) = p {
                    k += i32::from(!*typed || doc.n(x).tag == n.tag);
                    if *a == 0 && k > *b {
                        return false;
                    }
                    p = if *last { doc.next_el(x) } else { doc.prev_el(x) };
                }
            }
            if *a == 0 { k == *b } else { (k - b) % a == 0 && (k - b) / a >= 0 }
        }
        S::Only => n.idx == 1 && doc.next_el(el).is_none(),
        S::Empty => n.first == NIL,
        S::Checked => doc.has(el, a::CHECKED) || doc.has(el, a::SELECTED),
        S::Disabled(on) => matches!(n.tag, a::INPUT | a::BUTTON | a::SELECT | a::TEXTAREA | a::FIELDSET) && doc.has(el, a::DISABLED) == *on,
        S::Link => matches!(n.tag, a::A | a::AREA) && doc.has(el, a::HREF),
        S::Lang(l) => {
            let mut p = el;
            while p != NIL {
                if let Some(x) = doc.attr(p, a::LANG) {
                    let x = x.to_ascii_lowercase();
                    return x == *l || x.strip_prefix(&l[..]).is_some_and(|r| r.starts_with('-'));
                }
                p = doc.n(p).parent;
            }
            false
        }
        S::Not(l) => !l.iter().any(|s| matches(doc, el, &s.parts)),
        S::Is(l) => l.iter().any(|s| matches(doc, el, &s.parts)),
        S::Has(l) => l.iter().any(|(c, s)| match c {
            Comb::Child => doc.kids(el).any(|k| doc.n(k).tag != a::TEXT && matches(doc, k, &s.parts)),
            Comb::Below => doc.below(el).any(|k| doc.n(k).tag != a::TEXT && matches(doc, k, &s.parts)),
            Comb::Next => doc.next_el(el).is_some_and(|k| matches(doc, k, &s.parts)),
            Comb::Later => {
                let mut k = doc.next_el(el);
                while let Some(x) = k {
                    if matches(doc, x, &s.parts) {
                        return true;
                    }
                    k = doc.next_el(x);
                }
                false
            }
        }),
        S::Comb(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENV: Env = Env { w: 1000.0, h: 800.0, scale: 1.0, dark: false };

    /// The tag names a selector finds, in order.
    fn hits(html: &str, sel: &str) -> String {
        let doc = Doc::parse(html);
        let src = format!("{sel}{{color:red}}");
        let mut css = Css::default();
        css.add(&src, &doc, &ENV, None);
        let mut v = Vec::new();
        let mut out = String::new();
        for e in doc.below(HTML) {
            if doc.n(e).tag != a::TEXT {
                css.find(&doc, e, &mut v);
                if !v.is_empty() {
                    out.push_str(doc.attr(e, a::ID).unwrap_or(doc.name(doc.n(e).tag)));
                    out.push(' ');
                }
            }
        }
        out
    }

    #[test]
    fn selectors() {
        let h = "<div class='a b' id=x><p id=p1>1<p id=p2 lang=en-GB>2<span id=s title='A b'>3</span></div><p id=p3>4";
        assert_eq!(hits(h, ".a p"), "p1 p2 ");
        assert_eq!(hits(h, "#x > p + p"), "p2 ");
        assert_eq!(hits(h, "p:first-child, p:last-child"), "p1 p2 p3 ");
        assert_eq!(hits(h, "div ~ p"), "p3 ");
        assert_eq!(hits(h, "[title~=b]"), "s ");
        assert_eq!(hits(h, "p:not(:lang(en)):nth-of-type(2n+1)"), "p1 p3 ");
        assert_eq!(hits(h, "p:has(> span)"), "p2 ");
        assert_eq!(hits(h, ":is(.zz, .a.b) :where(span)"), "s ");
        assert_eq!(hits(h, ".a:not(.zz)"), "x ");
        assert_eq!(hits(h, "p:hover, .zz p, p::selection"), "");
        assert_eq!(hits(h, "p,,"), "p1 p2 p3 ");
    }

    #[test]
    fn unused_rules_are_not_linked() {
        let doc = Doc::parse("<p class=a>x");
        let mut css = Css::default();
        css.add(".a{color:red} .b{color:red} .a .b{color:red} #c, p{color:red} @media print{p{color:red}}", &doc, &ENV, None);
        assert_eq!((css.kept(), css.seen), (2, 5));
    }

    #[test]
    fn nesting() {
        let h = "<div class=a id=a><p id=p>x</p></div><p id=q class=a>y";
        assert_eq!(hits(h, ".a { & p { color: red } } .none"), "p ");
        assert_eq!(hits(h, ".a { margin: 0; &#q { color: red } } .none"), "a q ");
        assert_eq!(hits(h, ".a { @media (min-width: 9999px) { color: red } p { color: red } } .none"), "p ");
    }

    #[test]
    fn queries() {
        for (q, yes) in [
            ("screen and (min-width: 600px)", true),
            ("(max-width: 60em)", false),
            ("print, (width >= 600px)", true),
            ("(400px <= width < 900px)", false),
            ("not print", true),
            ("only screen and (max-width: 500px)", false),
            ("(prefers-color-scheme: dark)", false),
            ("not all and (min-width: 600px)", false),
            ("(orientation: landscape) and (hover: none)", true),
        ] {
            assert_eq!(media(q, &ENV), yes, "{q}");
        }
        assert!(supports("(display: grid) and (not (display: bogus))"));
        assert!(!supports("(grid-template-columns: subgrid)"));
    }

    #[test]
    fn odd_sheets() {
        assert_eq!(strip_comments("a/*x*/b'/*'c".into()), "ab'/*'c");
        assert_eq!(imports("@charset 'x'; @import url(a.css); @import 'b.css' layer(q) screen; p{} @import 'c';", &ENV).len(), 2);
        for s in ["p{", "p", "}", "p{color", "p{color:red;", "@media", "@media{", "p{a{b{", "\"", "\\", ":is(", "p:nth-child(", "[a=", "é{é:é}", "p{--a:{b};color:red}"] {
            hits("<p>x", s);
        }
        assert_eq!(hits("<p class='w-1/2 é'>x", ".w-1\\/2.é"), "p ");
    }
}
