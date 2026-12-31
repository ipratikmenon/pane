//! Fonts through fontconfig, which knows what the system and its user want, and their outlines
//! through skrifa. The library is opened while running, so that building needs nothing of it: a
//! desktop without it does not exist. Fonts are mapped, never read whole.

use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use skrifa::bitmap::{BitmapData, Origin};
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::outline::{DrawSettings, Engine, GlyphStyles, HintingInstance, HintingOptions, OutlineGlyphFormat, OutlinePen, SmoothMode, Target};
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};
use zeno::Command;

#[path = "colr.rs"]
mod colr;

use super::{add, known, Face, FontId, Known, G};
use crate::html::Map;
use crate::mem::Mapped;

/// Device pixels: left, top, right, bottom, from the pen and the baseline.
type R = (i32, i32, i32, i32);

pub struct Font {
    font: FontRef<'static>,
    at: Location,
    /// Leans letters that have no slanted form of their own.
    lean: bool,
    styles: OnceLock<Option<GlyphStyles>>,
}

type P = *mut c_void;

/// The functions of fontconfig used here.
struct Fc {
    pattern: unsafe extern "C" fn() -> P,
    drop: unsafe extern "C" fn(P),
    add_str: unsafe extern "C" fn(P, *const c_char, *const c_char) -> c_int,
    add_int: unsafe extern "C" fn(P, *const c_char, c_int) -> c_int,
    add_bool: unsafe extern "C" fn(P, *const c_char, c_int) -> c_int,
    add_set: unsafe extern "C" fn(P, *const c_char, P) -> c_int,
    set: unsafe extern "C" fn() -> P,
    set_add: unsafe extern "C" fn(P, u32) -> c_int,
    set_drop: unsafe extern "C" fn(P),
    substitute: unsafe extern "C" fn(P, P, c_int) -> c_int,
    defaults: unsafe extern "C" fn(P),
    find: unsafe extern "C" fn(P, P, *mut c_int) -> P,
    get_str: unsafe extern "C" fn(P, *const c_char, c_int, *mut *mut c_char) -> c_int,
    get_int: unsafe extern "C" fn(P, *const c_char, c_int, *mut c_int) -> c_int,
    get_bool: unsafe extern "C" fn(P, *const c_char, c_int, *mut c_int) -> c_int,
    weight: unsafe extern "C" fn(c_int) -> c_int,
}

fn fc() -> Option<&'static Fc> {
    static FC: OnceLock<Option<Fc>> = OnceLock::new();
    FC.get_or_init(|| unsafe {
        let lib = [c"libfontconfig.so.1", c"libfontconfig.so"].iter().map(|n| libc::dlopen(n.as_ptr(), libc::RTLD_NOW)).find(|l| !l.is_null())?;
        macro_rules! f {
            ($n:literal) => {{
                let p = libc::dlsym(lib, $n.as_ptr());
                if p.is_null() {
                    return None;
                }
                std::mem::transmute(p)
            }};
        }
        Some(Fc {
            pattern: f!(c"FcPatternCreate"),
            drop: f!(c"FcPatternDestroy"),
            add_str: f!(c"FcPatternAddString"),
            add_int: f!(c"FcPatternAddInteger"),
            add_bool: f!(c"FcPatternAddBool"),
            add_set: f!(c"FcPatternAddCharSet"),
            set: f!(c"FcCharSetCreate"),
            set_add: f!(c"FcCharSetAddChar"),
            set_drop: f!(c"FcCharSetDestroy"),
            substitute: f!(c"FcConfigSubstitute"),
            defaults: f!(c"FcDefaultSubstitute"),
            find: f!(c"FcFontMatch"),
            get_str: f!(c"FcPatternGetString"),
            get_int: f!(c"FcPatternGetInteger"),
            get_bool: f!(c"FcPatternGetBool"),
            weight: f!(c"FcWeightFromOpenType"),
        })
    })
    .as_ref()
}

/// What fontconfig found.
struct Found {
    file: String,
    index: i32,
    names: Vec<String>,
    vars: String,
    slant: i32,
    weight: i32,
    color: bool,
}

fn ask(names: &[&str], c: Option<char>, weight: u16, italic: bool) -> Option<Found> {
    let fc = fc()?;
    unsafe {
        let p = (fc.pattern)();
        for n in names {
            if let Ok(n) = CString::new(*n) {
                (fc.add_str)(p, c"family".as_ptr(), n.as_ptr());
            }
        }
        (fc.add_int)(p, c"weight".as_ptr(), (fc.weight)(weight as c_int));
        (fc.add_int)(p, c"slant".as_ptr(), if italic { 100 } else { 0 });
        match c {
            Some(c) => {
                let s = (fc.set)();
                (fc.set_add)(s, c as u32);
                (fc.add_set)(p, c"charset".as_ptr(), s);
                (fc.set_drop)(s);
            }
            None => {
                (fc.add_bool)(p, c"scalable".as_ptr(), 1);
            }
        }
        (fc.substitute)(std::ptr::null_mut(), p, 0);
        (fc.defaults)(p);
        let mut how = 0;
        let m = (fc.find)(std::ptr::null_mut(), p, &mut how);
        (fc.drop)(p);
        if m.is_null() {
            return None;
        }
        let text = |what: &CStr, n| {
            let mut s = std::ptr::null_mut();
            ((fc.get_str)(m, what.as_ptr(), n, &mut s) == 0 && !s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
        };
        let int = |what: &CStr| {
            let mut n = 0;
            (fc.get_int)(m, what.as_ptr(), 0, &mut n);
            n
        };
        let mut color = 0;
        (fc.get_bool)(m, c"color".as_ptr(), 0, &mut color);
        let f = text(c"file", 0).map(|file| Found {
            file,
            index: int(c"index"),
            names: (0..).map_while(|n| text(c"family", n)).collect(),
            vars: text(c"fontvariations", 0).unwrap_or_default(),
            slant: int(c"slant"),
            weight: int(c"weight"),
            color: color != 0,
        });
        (fc.drop)(m);
        f
    }
}

const KINDS: [&str; 5] = ["serif", "sans-serif", "monospace", "system-ui", "emoji"];

/// The name fontconfig knows a kind of font by. Which font that is, is for the system to say.
pub fn generic(low: &str) -> Option<&'static str> {
    Some(match low {
        "serif" | "ui-serif" => "serif",
        "sans-serif" | "ui-sans-serif" => "sans-serif",
        "monospace" | "ui-monospace" => "monospace",
        "system-ui" => "system-ui",
        "emoji" => "emoji",
        _ => return None,
    })
}

/// Fonts that are drawn to the same measures as a well-known one, and stand in for it.
fn twins(low: &str) -> &'static [&'static str] {
    match low {
        "arial" | "helvetica" => &["Arial", "Liberation Sans", "Arimo", "Nimbus Sans"],
        "times new roman" | "times" => &["Times New Roman", "Liberation Serif", "Tinos", "Nimbus Roman"],
        "courier new" | "courier" => &["Courier New", "Liberation Mono", "Cousine", "Nimbus Mono PS"],
        "arial narrow" => &["Liberation Sans Narrow"],
        "calibri" => &["Carlito"],
        "cambria" => &["Caladea"],
        "georgia" => &["Gelasio"],
        _ => &[],
    }
}

pub fn find(k: &mut Known, name: &str, weight: u16, italic: bool) -> Option<FontId> {
    let mut names = vec![name];
    names.extend(twins(&name.to_ascii_lowercase()));
    let f = ask(&names, None, weight, italic)?;
    // Something always comes back: it only counts when it is what was asked for.
    if !KINDS.contains(&name) && !f.names.iter().any(|n| names.iter().any(|m| n.eq_ignore_ascii_case(m))) {
        return None;
    }
    open(k, &f, weight, italic)
}

fn open(k: &mut Known, f: &Found, weight: u16, italic: bool) -> Option<FontId> {
    static FILES: Mutex<Option<Map<String, &'static [u8]>>> = Mutex::new(None);
    let lean = italic && f.slant == 0;
    // The scale of fontconfig: 100 is medium, 180 semi-bold.
    let fake = weight >= 600 && f.weight <= 100;
    let key = (format!("{}\n{}\n{}\n{lean}{fake}", f.file, f.index, f.vars), 0, false);
    if let Some(&id) = k.by_name.get(&key) {
        return Some(id);
    }
    let bytes = {
        let mut files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        let files = files.get_or_insert_with(Map::default);
        match files.get(&f.file) {
            Some(b) => b,
            None => {
                // Never unmapped: a font that was opened stays in use.
                let m: &'static Mapped = Box::leak(Box::new(Mapped::open(Path::new(&f.file))?));
                files.insert(f.file.clone(), m.as_ref());
                m.as_ref()
            }
        }
    };
    let font = FontRef::from_index(bytes, f.index as u32 & 0xFFFF).ok()?;
    // Behind the number of the font may be that of one of its named forms.
    let form = (f.index as u32 >> 16) as usize;
    let at = if !f.vars.is_empty() {
        let set = f.vars.split(',').filter_map(|v| {
            let (t, n) = v.trim().split_once('=')?;
            Some((Tag::new_checked(t.trim().as_bytes()).ok()?, n.trim().parse::<f32>().ok()?))
        });
        font.axes().location(set)
    } else if let Some(i) = form.checked_sub(1).filter(|_| form < 0x7FFF).and_then(|i| font.named_instances().get(i)) {
        i.location()
    } else {
        Location::default()
    };
    let m = font.metrics(Size::unscaled(), &at);
    let u = m.units_per_em.max(1) as f32;
    let color = font.table_data(Tag::new(b"COLR")).is_some() || !font.bitmap_strikes().is_empty();
    let mut face = Face::new(Font { font, at, lean, styles: OnceLock::new() }, u);
    face.asc = m.ascent / u;
    face.desc = -m.descent / u;
    face.gap = m.leading / u;
    (face.under, face.thick) = m.underline.map_or((0.1, 0.05), |d| (-d.offset / u, d.thickness / u));
    face.strike = m.strikeout.map_or(0.3, |d| d.offset / u);
    face.xh = m.x_height.filter(|x| *x > 0.0).unwrap_or(u / 2.0) / u;
    face.color = color;
    face.fake_bold = fake;
    let id = add(k, face)?;
    k.by_name.insert(key, id);
    Some(id)
}

/// Characters that are shown in colour everywhere, though some fonts for text have them in black.
fn is_emoji(c: u32) -> bool {
    matches!(c, 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F7E0..=0x1F7EB | 0x1F900..=0x1F9FF | 0x1FA70..=0x1FAFF | 0x2705 | 0x274C | 0x2764 | 0x2B50)
}

/// Whether this system has a font for them. Asked without `known`, which may be in use.
fn has_emoji() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| ask(&["emoji"], Some('😀'), 400, false).is_some_and(|f| f.color))
}

pub fn load(f: &Face, cps: &[u32]) -> Vec<G> {
    let font = &f.face;
    let (map, m) = (font.font.charmap(), font.font.glyph_metrics(Size::unscaled(), &font.at));
    let extra = if f.fake_bold { f.upem / 50.0 } else { 0.0 };
    cps.iter()
        .map(|c| {
            let g = if !f.color && is_emoji(*c) && has_emoji() { GlyphId::NOTDEF } else { map.map(*c).unwrap_or_default() };
            let gid = u16::try_from(g.to_u32()).unwrap_or(0);
            G { gid, adv: (m.advance_width(GlyphId::from(gid)).unwrap_or(0.0) + extra) as u16 }
        })
        .collect()
}

/// The font the system would use for a character that `like` cannot draw.
pub fn other(c: char, _like: FontId, bold: bool, italic: bool) -> Option<FontId> {
    // Asking takes a while, and a character that no font has may be all over a page.
    static NONE: Mutex<Option<HashSet<char>>> = Mutex::new(None);
    let mut none = NONE.lock().unwrap_or_else(|e| e.into_inner());
    let none = none.get_or_insert_with(HashSet::new);
    if none.contains(&c) {
        return None;
    }
    let weight = if bold { 700 } else { 400 };
    let kind = if c >= '\u{1F000}' || is_emoji(c as u32) { "emoji" } else { "sans-serif" };
    let f = ask(&[kind], Some(c), weight, italic).and_then(|f| open(&mut known(), &f, weight, italic));
    let f = f.filter(|f| super::face(*f).has(c));
    if f.is_none() {
        none.insert(c);
    }
    f
}

// ---- drawing ----

struct Pen {
    path: Vec<Command>,
    lean: f32,
    dx: f32,
}

impl Pen {
    /// Down is up in fonts.
    fn at(&self, x: f32, y: f32) -> zeno::Vector {
        zeno::Vector::new(x + y * self.lean + self.dx, -y)
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.push(Command::MoveTo(self.at(x, y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.push(Command::LineTo(self.at(x, y)));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.path.push(Command::QuadTo(self.at(a, b), self.at(x, y)));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.path.push(Command::CurveTo(self.at(a, b), self.at(c, d), self.at(x, y)));
    }
    fn close(&mut self) {
        self.path.push(Command::Close);
    }
}

/// Fits outlines to the rows of pixels, never sideways: that keeps text sharp without moving
/// anything. Made for one font at one size, and the last few are kept.
fn hinted(f: &Face, gid: GlyphId, size: f32, pen: &mut Pen) -> bool {
    static LAST: Mutex<Vec<(usize, u32, HintingInstance)>> = Mutex::new(Vec::new());
    let all = f.face.font.outline_glyphs();
    let Some(o) = all.get(gid) else { return false };
    let engine = if all.format() == Some(OutlineGlyphFormat::Glyf) {
        // This looks at every glyph of the font, which the huge ones are not worth.
        let styles = f.face.styles.get_or_init(|| (f.face.font.metrics(Size::unscaled(), LocationRef::default()).glyph_count < 15_000).then(|| GlyphStyles::new(&all)));
        let Some(s) = styles else { return false };
        Engine::Auto(Some(s.clone()))
    } else {
        Engine::Interpreter
    };
    let key = (f as *const Face as usize, size.to_bits());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let i = match last.iter().position(|l| (l.0, l.1) == key) {
        Some(i) => i,
        None => {
            let target = Target::Smooth { mode: SmoothMode::Light, symmetric_rendering: true, preserve_linear_metrics: true };
            let Ok(h) = HintingInstance::new(&all, Size::new(size), &f.face.at, HintingOptions { engine, target }) else { return false };
            if last.len() >= 6 {
                last.remove(0);
            }
            last.push((key.0, key.1, h));
            last.len() - 1
        }
    };
    o.draw(DrawSettings::hinted(&last[i].2, false), pen).is_ok()
}

/// Coverage of a glyph, three bytes per pixel: one for each of a screen pixel's stripes.
pub fn ink(f: &Face, gid: u16, size: f32, sub: f32, lcd: bool) -> Option<(R, Vec<u8>)> {
    let gid = GlyphId::from(gid);
    let mut pen = Pen { path: Vec::new(), lean: if f.face.lean { 0.25 } else { 0.0 }, dx: sub };
    if !hinted(f, gid, size, &mut pen) {
        pen.path.clear();
        f.face.font.outline_glyphs().get(gid)?.draw(DrawSettings::unhinted(Size::new(size), &f.face.at), &mut pen).ok()?;
    }
    let mut path = pen.path;
    if f.fake_bold {
        // Drawn twice, a little apart.
        let d = zeno::Vector::new(size / 28.0, 0.0);
        let again: Vec<Command> = path.iter().map(|c| c.transform(&zeno::Transform::translation(d.x, d.y))).collect();
        path.extend(again);
    }
    let mut r = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut see = |v: &zeno::Vector| r = (r.0.min(v.x), r.1.min(v.y), r.2.max(v.x), r.3.max(v.y));
    for c in &path {
        match c {
            Command::MoveTo(a) | Command::LineTo(a) => see(a),
            Command::QuadTo(a, b) => [a, b].into_iter().for_each(&mut see),
            Command::CurveTo(a, b, c) => [a, b, c].into_iter().for_each(&mut see),
            Command::Close => {}
        }
    }
    if r.0 > r.2 || r.2 - r.0 > 2000.0 || r.3 - r.1 > 2000.0 {
        return None;
    }
    // The stripes look a third of a pixel to each side.
    let side = if lcd { 0.34 } else { 0.0 };
    let r: R = ((r.0 - side).floor() as i32, r.1.floor() as i32, (r.2 + side).ceil() as i32, r.3.ceil() as i32);
    let (w, h) = ((r.2 - r.0).max(0) as u32, (r.3 - r.1).max(0) as u32);
    if w == 0 || h == 0 {
        return None;
    }
    let mut m = zeno::Mask::new(&path[..]);
    // The offsets move the glyph, not the eye: red sits on the left of its pixel.
    m.size(w, h).offset((-r.0 as f32, -r.1 as f32)).format(if lcd { zeno::Format::CustomSubpixel([0.333, 0.0, -0.333]) } else { zeno::Format::Alpha });
    let (px, _) = m.render();
    let out = if lcd { px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect() } else { px.iter().flat_map(|p| [*p; 3]).collect() };
    Some((r, out))
}

/// A glyph that has its own colours (emoji), as 0xAARRGGBB with the colour multiplied by alpha.
pub fn picture(f: &Face, gid: u16, size: f32) -> Option<(R, Vec<u32>)> {
    let Some(g) = f.face.font.bitmap_strikes().glyph_for_size(Size::new(size), GlyphId::from(gid)) else { return colr::picture(f, gid, size) };
    let k = size / g.ppem_y.max(1.0);
    let (w, h) = ((g.width as f32 * k).round().max(1.0), (g.height as f32 * k).round().max(1.0));
    let x = ((g.bearing_x + g.inner_bearing_x) * k).round() as i32;
    let up = (g.bearing_y + g.inner_bearing_y) * k;
    let y = if matches!(g.placement_origin, Origin::TopLeft) { -up.round() as i32 } else { (-up - h).round() as i32 };
    let BitmapData::Png(b) = g.data else { return None };
    let b = crate::image::decode(b, w as u32, h as u32)?;
    Some(((x, y, x + b.w as i32, y + b.h as i32), b.px))
}