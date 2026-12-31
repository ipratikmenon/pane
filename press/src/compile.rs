//! Source in, tape out. Everything made on the way is gone when this returns.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Instant;

use crate::cascade::{cascade, BASE};
use crate::css::{imports, media, strip_comments, Css, Env};
use crate::html::{a, Doc, Map, NIL};
use crate::judge::{judge, Facts, Verdict};
use crate::layout::Lay;
use crate::tape::Tape;
use crate::url;

/// Bytes kept packed: a page waits as it came over the wire, about a tenth of its size.
pub struct Blob {
    gz: bool,
    bytes: Vec<u8>,
    /// From the `Content-Type` header.
    charset: Option<String>,
}

impl Blob {
    pub fn new(bytes: Vec<u8>, gz: bool, ctype: &str) -> Self {
        let charset = ctype.to_ascii_lowercase().split("charset=").nth(1).map(|c| c.trim_matches(['"', '\'', ' ', ';']).to_string());
        let (gz, mut bytes) = if gz || bytes.len() < 4096 {
            (gz, bytes)
        } else {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            match e.write_all(&bytes).and_then(|()| e.finish()) {
                Ok(v) => (true, v),
                Err(_) => (false, bytes),
            }
        };
        bytes.shrink_to_fit();
        Blob { gz, bytes, charset }
    }

    pub fn size(&self) -> usize {
        self.bytes.capacity()
    }

    pub fn text(&self) -> String {
        let raw = if self.gz { unpack(&self.bytes) } else { self.bytes.clone() };
        decode(raw, self.charset.as_deref())
    }
}

/// Also takes the start of a stream that is still arriving.
pub fn unpack(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() * 5);
    // A page that unpacks to more than this is an attack or a mistake.
    let _ = flate2::read::MultiGzDecoder::new(b).take(64 << 20).read_to_end(&mut out);
    out
}

pub fn decode(raw: Vec<u8>, charset: Option<&str>) -> String {
    let mut name = charset.map(str::to_string);
    let raw = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) { raw[3..].to_vec() } else { raw };
    if name.is_none() {
        let head = String::from_utf8_lossy(&raw[..raw.len().min(2048)]).to_ascii_lowercase();
        name = head.split("charset=").nth(1).map(|c| c.trim_start_matches(['"', '\'']).split(['"', '\'', ' ', '>', '/', ';']).next().unwrap_or("").to_string());
    }
    let page = match name.as_deref().unwrap_or("utf-8") {
        "iso-8859-1" | "latin1" | "windows-1252" | "ascii" | "us-ascii" => 1252,
        "windows-1250" => 1250,
        "windows-1251" => 1251,
        "windows-1253" => 1253,
        "windows-1254" | "iso-8859-9" => 1254,
        "iso-8859-2" => 28592,
        "iso-8859-15" => 28605,
        "koi8-r" => 20866,
        "shift_jis" | "shift-jis" | "sjis" => 932,
        "euc-jp" => 51932,
        "gb2312" | "gbk" => 936,
        "gb18030" => 54936,
        "big5" => 950,
        "euc-kr" | "ks_c_5601-1987" => 949,
        _ => 0,
    };
    #[cfg(unix)]
    if let Some(e) = name.as_deref().filter(|_| page != 0).and_then(|n| encoding_rs::Encoding::for_label(n.as_bytes())) {
        return e.decode_without_bom_handling(&raw).0.into_owned();
    }
    #[cfg(windows)]
    if page != 0 {
        use windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
        let f = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        let n = unsafe { MultiByteToWideChar(page, f, &raw, None) };
        if n > 0 {
            let mut w = vec![0u16; n as usize];
            unsafe { MultiByteToWideChar(page, f, &raw, Some(&mut w)) };
            return String::from_utf16_lossy(&w);
        }
    }
    String::from_utf8(raw).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// All that has to be kept to make a page again: at another width, or after it was put to sleep.
#[derive(Clone)]
pub struct Source {
    pub url: String,
    pub html: Arc<Blob>,
    pub css: Map<String, Arc<Blob>>,
    pub status: u32,
}

impl Source {
    pub fn size(&self) -> usize {
        self.html.size() + self.css.values().map(|b| b.size()).sum::<usize>()
    }
}

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub parse_ms: f32,
    pub link_ms: f32,
    pub cascade_ms: f32,
    pub layout_ms: f32,
    pub nodes: usize,
    pub styles: usize,
    pub selectors: usize,
    pub kept: usize,
    pub facts: Facts,
}

/// The address links on a page are relative to.
pub fn base_of(doc: &Doc, page: &str) -> String {
    doc.kids(doc.head).find(|k| doc.n(*k).tag == a::BASE).and_then(|k| doc.attr(k, a::HREF)).map_or_else(|| page.to_string(), |h| url::join(page, h))
}

fn is_sheet(doc: &Doc, n: u32, env: &Env) -> bool {
    doc.n(n).tag == a::LINK
        && doc.attr(n, a::REL).is_some_and(|r| {
            let r = r.to_ascii_lowercase();
            r.split_whitespace().any(|w| w == "stylesheet") && !r.contains("alternate")
        })
        && !doc.has(n, a::DISABLED)
        // `media=print` that a script flips on load is a common trick; it is meant for the screen.
        && (doc.attr(n, a::MEDIA).is_none_or(|m| media(m, env)) || doc.attrs(n).any(|(k, _)| doc.name(k) == "onload"))
}

/// Style sheets the page names, in order.
pub fn sheets(doc: &Doc, base: &str, env: &Env) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for n in doc.below(crate::html::HTML) {
        if is_sheet(doc, n, env) {
            if let Some(h) = doc.attr(n, a::HREF) {
                v.push(url::join(base, h));
            }
        } else if doc.n(n).tag == a::STYLE {
            v.extend(imports(doc.text(n), env).into_iter().map(|i| url::join(base, &i.0)));
        }
    }
    v
}

struct Piece {
    text: String,
    layer: Option<String>,
}

fn collect(at: &str, text: String, layer: Option<String>, css: &Map<String, Arc<Blob>>, env: &Env, out: &mut Vec<Piece>, depth: u8) {
    let text = strip_comments(text);
    if depth < 5 {
        for (u, l) in imports(&text, env) {
            let u = url::join(at, &u);
            if let Some(b) = css.get(&u) {
                collect(&u, b.text(), l.or(layer.clone()), css, env, out, depth + 1);
            }
        }
    }
    // Addresses in a sheet are relative to the sheet, and only here is it known where that is.
    let text = if depth == 0 && layer.is_none() && at.is_empty() { text } else { absolute(&text, at) };
    out.push(Piece { text, layer });
}

fn absolute(css: &str, at: &str) -> String {
    let mut o = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(p) = rest.find("url(") {
        o.push_str(&rest[..p + 4]);
        rest = &rest[p + 4..];
        let t = rest.trim_start();
        let q = t.chars().next().filter(|c| matches!(c, '"' | '\''));
        let end = match q {
            Some(q) => t[1..].find(q).map(|e| e + 2),
            None => t.find(')'),
        };
        let Some(end) = end else { continue };
        let inner = t[..end].trim_matches(['"', '\'']).trim();
        if inner.starts_with("data:") || inner.starts_with('#') {
            o.push_str(&t[..end]);
        } else {
            o.push('"');
            o.push_str(&url::join(at, inner));
            o.push('"');
        }
        rest = &t[end..];
    }
    o.push_str(rest);
    o
}

/// Where [`Source::css`] keeps what hides advertisements and the like. Not an address a page can name.
pub const HIDE: &str = "pane hides";

pub struct Input<'a> {
    pub url: &'a str,
    pub css: &'a Map<String, Arc<Blob>>,
    pub env: Env,
    pub sizes: &'a Map<String, (f32, f32)>,
    /// `<details>` the reader has clicked.
    pub toggled: &'a HashSet<u32>,
    pub status: u32,
    /// The page is still arriving.
    pub partial: bool,
}

pub fn compile(html: &str, i: &Input) -> (Tape, Report, Verdict) {
    let mut r = Report::default();
    let t = Instant::now();
    let ms = |t: Instant| t.elapsed().as_secs_f32() * 1000.0;
    crate::style::DARK.with(|d| d.set(i.env.dark));
    let mut doc = Doc::parse(html);
    for d in i.toggled {
        doc.toggle(*d, a::OPEN);
    }
    r.parse_ms = ms(t);

    let t = Instant::now();
    let base = base_of(&doc, i.url);
    let mut parts = Vec::new();
    for n in doc.below(crate::html::HTML) {
        if doc.n(n).tag == a::STYLE {
            if doc.attr(n, a::MEDIA).is_none_or(|m| media(m, &i.env)) {
                collect(&base, doc.text(n).to_string(), None, i.css, &i.env, &mut parts, 0);
            }
        } else if is_sheet(&doc, n, &i.env) {
            let u = url::join(&base, doc.attr(n, a::HREF).unwrap_or(""));
            if let Some(b) = i.css.get(&u) {
                collect(&u, b.text(), None, i.css, &i.env, &mut parts, 0);
            }
        }
    }
    let mut css = Css::default();
    css.add_base(BASE, &doc, &i.env);
    for p in &parts {
        css.add(&p.text, &doc, &i.env, p.layer.as_deref());
    }
    let hide = i.css.get(HIDE).map(|b| b.text()).unwrap_or_default();
    css.add(&hide, &doc, &i.env, None);
    r.link_ms = ms(t);
    r.selectors = css.seen;
    r.kept = css.kept();

    let t = Instant::now();
    let styled = cascade(&mut doc, &css, &i.env);
    r.cascade_ms = ms(t);
    drop(css);
    drop(parts);
    r.nodes = doc.nodes.len();
    r.styles = styled.list.len();

    let t = Instant::now();
    let mut lay = Lay::new(&doc, &styled, &i.env, &base, i.sizes);
    lay.page();
    let (shown, hidden, lost) = (lay.shown_chars, lay.hidden_chars, lay.lost_chars);
    let mut tape = std::mem::take(&mut lay.tape);
    drop(lay);
    for k in doc.kids(doc.head) {
        match doc.n(k).tag {
            a::TITLE if tape.title.is_empty() => tape.title = doc.text(k).split_whitespace().collect::<Vec<_>>().join(" "),
            a::LINK if doc.attr(k, a::REL).is_some_and(|r| r.split_whitespace().any(|w| w == "icon")) => {
                tape.icon = doc.attr(k, a::HREF).map(|h| url::join(&base, h));
            }
            _ => {}
        }
    }
    tape.finish();
    r.layout_ms = ms(t);
    r.facts = Facts::gather(&doc, &styled, &tape, shown, hidden, lost);
    let v = judge(&doc, &r.facts, i);
    let _ = NIL;
    (tape, r, v)
}
