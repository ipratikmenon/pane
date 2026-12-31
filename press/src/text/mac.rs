//! Fonts through CoreText, which has the system's own font, finds stand-ins as every other program
//! does, and keeps the fonts in memory that all programs share.

use std::ffi::{c_char, c_void};
use std::ptr::null;

use super::{add, known, Face, FontId, Known, G};

/// Device pixels: left, top, right, bottom, from the pen and the baseline.
type R = (i32, i32, i32, i32);

type Ref = *const c_void;

/// Something that has to be let go.
pub struct Own(Ref);

// SAFETY: fonts, and everything else kept here, never change and may be used from any thread.
unsafe impl Send for Own {}
unsafe impl Sync for Own {}

impl Own {
    fn of(r: Ref) -> Option<Self> {
        // Not `then_some`: that would make one for nothing too, and letting nothing go ends the program.
        (!r.is_null()).then(|| Own(r))
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

pub struct Font {
    /// At `base` points. Most fonts are measured at the size of their own grid; the system's font has
    /// other widths for large letters than for small ones, so it is measured small.
    font: Own,
    base: f64,
    lean: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Pair {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Area {
    at: Pair,
    size: Pair,
}

#[repr(C)]
struct Range {
    at: isize,
    len: isize,
}

type Matrix = [f64; 6];
/// Leans letters that have no slanted form of their own.
const LEAN: Matrix = [1.0, 0.0, 0.25, 1.0, 0.0, 0.0];

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCFTypeSetCallBacks: c_void;
    fn CFRelease(r: Ref);
    fn CFStringCreateWithCharacters(alloc: Ref, s: *const u16, n: isize) -> Ref;
    fn CFStringGetCString(s: Ref, to: *mut c_char, n: isize, encoding: u32) -> u8;
    fn CFDictionaryCreate(alloc: Ref, keys: *const Ref, values: *const Ref, n: isize, k: *const c_void, v: *const c_void) -> Ref;
    fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
    fn CFSetCreate(alloc: Ref, values: *const Ref, n: isize, k: *const c_void) -> Ref;
    fn CFArrayGetCount(a: Ref) -> isize;
    fn CFArrayGetValueAtIndex(a: Ref, i: isize) -> Ref;
    fn CFNumberGetValue(n: Ref, kind: isize, to: *mut c_void) -> u8;
    fn CFNumberCreate(alloc: Ref, kind: isize, from: *const c_void) -> Ref;
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    static kCTFontFamilyNameAttribute: Ref;
    static kCTFontTraitsAttribute: Ref;
    static kCTFontWeightTrait: Ref;
    static kCTFontWidthTrait: Ref;
    static kCTFontSymbolicTrait: Ref;
    fn CTFontDescriptorCreateWithAttributes(d: Ref) -> Ref;
    fn CTFontDescriptorCreateMatchingFontDescriptors(d: Ref, must: Ref) -> Ref;
    fn CTFontDescriptorCopyAttribute(d: Ref, key: Ref) -> Ref;
    fn CTFontCreateWithFontDescriptor(d: Ref, size: f64, m: *const Matrix) -> Ref;
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, lang: Ref) -> Ref;
    fn CTFontCreateCopyWithAttributes(f: Ref, size: f64, m: *const Matrix, d: Ref) -> Ref;
    fn CTFontCreateForString(f: Ref, s: Ref, r: Range) -> Ref;
    fn CTFontCopyPostScriptName(f: Ref) -> Ref;
    fn CTFontGetUnitsPerEm(f: Ref) -> u32;
    fn CTFontGetSize(f: Ref) -> f64;
    fn CTFontGetAscent(f: Ref) -> f64;
    fn CTFontGetDescent(f: Ref) -> f64;
    fn CTFontGetLeading(f: Ref) -> f64;
    fn CTFontGetUnderlinePosition(f: Ref) -> f64;
    fn CTFontGetUnderlineThickness(f: Ref) -> f64;
    fn CTFontGetXHeight(f: Ref) -> f64;
    fn CTFontGetSymbolicTraits(f: Ref) -> u32;
    fn CTFontGetGlyphsForCharacters(f: Ref, s: *const u16, to: *mut u16, n: isize) -> u8;
    fn CTFontGetAdvancesForGlyphs(f: Ref, way: u32, g: *const u16, to: *mut Pair, n: isize) -> f64;
    fn CTFontGetBoundingRectsForGlyphs(f: Ref, way: u32, g: *const u16, to: *mut Area, n: isize) -> Area;
    fn CTFontDrawGlyphs(f: Ref, g: *const u16, at: *const Pair, n: usize, to: *mut c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, space: Ref, info: u32) -> *mut c_void;
    fn CGContextRelease(c: *mut c_void);
    fn CGContextScaleCTM(c: *mut c_void, x: f64, y: f64);
    fn CGContextSetAllowsFontSmoothing(c: *mut c_void, on: u8);
    fn CGContextSetShouldSmoothFonts(c: *mut c_void, on: u8);
    fn CGContextSetAllowsFontSubpixelPositioning(c: *mut c_void, on: u8);
    fn CGContextSetShouldSubpixelPositionFonts(c: *mut c_void, on: u8);
    fn CGContextSetAllowsFontSubpixelQuantization(c: *mut c_void, on: u8);
    fn CGContextSetShouldSubpixelQuantizeFonts(c: *mut c_void, on: u8);
    fn CGContextSetTextDrawingMode(c: *mut c_void, mode: i32);
    fn CGContextSetLineWidth(c: *mut c_void, w: f64);
}

const UTF8: u32 = 0x0800_0100;
const I64: isize = 4;
const F64: isize = 13;
const ITALIC: i64 = 1;
const COLOR: u32 = 1 << 13;

fn string(s: &str) -> Option<Own> {
    let w: Vec<u16> = s.encode_utf16().collect();
    Own::of(unsafe { CFStringCreateWithCharacters(null(), w.as_ptr(), w.len() as isize) })
}

fn dict(key: Ref, value: Ref) -> Option<Own> {
    unsafe { Own::of(CFDictionaryCreate(null(), &key, &value, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks)) }
}

fn text(s: Ref) -> String {
    let mut b = [0 as c_char; 256];
    let ok = unsafe { CFStringGetCString(s, b.as_mut_ptr(), b.len() as isize, UTF8) };
    if ok == 0 { String::new() } else { unsafe { std::ffi::CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned() }
}

/// The system's own font has no name one could ask for.
const SYSTEM: &str = "\u{1}system";

pub fn generic(low: &str) -> Option<&'static str> {
    Some(match low {
        "serif" | "times" | "ui-serif" => "Times",
        "sans-serif" | "helvetica" => "Helvetica",
        "monospace" | "ui-monospace" => "Menlo",
        "courier" => "Courier",
        "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => SYSTEM,
        "emoji" => "Apple Color Emoji",
        _ => return None,
    })
}

/// Weights as the system counts them, from 100 to 900.
const WEIGHTS: [f64; 9] = [-0.8, -0.6, -0.4, 0.0, 0.23, 0.3, 0.4, 0.56, 0.62];

fn css_weight(w: f64) -> i32 {
    (0..9).min_by(|a, b| (WEIGHTS[*a] - w).abs().total_cmp(&(WEIGHTS[*b] - w).abs())).unwrap_or(3) as i32 * 100 + 100
}

/// How far a weight is from the wanted one, in the order style sheets want them tried.
fn far(want: i32, w: i32) -> i32 {
    if want > 500 {
        if w >= want { w - want } else { 1000 + want - w }
    } else if (want..=500).contains(&w) {
        w - want
    } else if w < want {
        1000 + want - w
    } else {
        2000 + w
    }
}

pub fn find(k: &mut Known, name: &str, weight: u16, italic: bool) -> Option<FontId> {
    unsafe {
        if name == SYSTEM {
            let f = Own::of(CTFontCreateUIFontForLanguage(2, 16.0, null()))?;
            let w = WEIGHTS[(weight as usize / 100).clamp(1, 9) - 1];
            let n = Own::of(CFNumberCreate(null(), F64, (&raw const w).cast()))?;
            let d = dict(kCTFontWeightTrait, n.0).and_then(|t| dict(kCTFontTraitsAttribute, t.0)).and_then(|a| Own::of(CTFontDescriptorCreateWithAttributes(a.0)))?;
            let f = Own::of(CTFontCreateCopyWithAttributes(f.0, 16.0, if italic { &LEAN } else { null() }, d.0))?;
            return open(k, f, Some(16.0), italic, false, 1.0);
        }
        let family = string(name)?;
        let d = dict(kCTFontFamilyNameAttribute, family.0).and_then(|a| Own::of(CTFontDescriptorCreateWithAttributes(a.0)))?;
        let must = Own::of(CFSetCreate(null(), &kCTFontFamilyNameAttribute, 1, &kCFTypeSetCallBacks))?;
        let all = Own::of(CTFontDescriptorCreateMatchingFontDescriptors(d.0, must.0))?;
        let mut best: Option<(i32, Ref, i32, bool)> = None;
        for i in 0..CFArrayGetCount(all.0) {
            let d = CFArrayGetValueAtIndex(all.0, i);
            let (mut w, mut wide, mut kind) = (0f64, 0f64, 0i64);
            if let Some(t) = Own::of(CTFontDescriptorCopyAttribute(d, kCTFontTraitsAttribute)) {
                let get = |key: Ref, kind: isize, to: *mut c_void| {
                    let n = CFDictionaryGetValue(t.0, key);
                    if !n.is_null() {
                        CFNumberGetValue(n, kind, to);
                    }
                };
                get(kCTFontWeightTrait, F64, (&raw mut w).cast());
                get(kCTFontWidthTrait, F64, (&raw mut wide).cast());
                get(kCTFontSymbolicTrait, I64, (&raw mut kind).cast());
            }
            let (w, slant) = (css_weight(w), kind & ITALIC != 0);
            let score = far(weight as i32, w) + if slant != italic { 10_000 } else { 0 } + if wide.abs() > 0.05 { 100_000 } else { 0 };
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, d, w, slant));
            }
        }
        let (_, d, w, slant) = best?;
        let lean = italic && !slant;
        // One size first, to learn the grid of the font.
        let f = Own::of(CTFontCreateWithFontDescriptor(d, 16.0, if lean { &LEAN } else { null() }))?;
        // Browsers make these three a little taller, and pages are drawn with that in mind.
        let tall = if ["times", "helvetica", "courier"].contains(&&name.to_ascii_lowercase()[..]) { 1.15 } else { 1.0 };
        open(k, f, None, lean, weight >= 600 && w < 600, tall)
    }
}

fn open(k: &mut Known, f: Own, base: Option<f64>, lean: bool, fake: bool, tall: f64) -> Option<FontId> {
    unsafe {
        let name = Own::of(CTFontCopyPostScriptName(f.0)).map(|n| text(n.0)).unwrap_or_default();
        let key = (format!("\u{1}{name}\n{lean}{fake}"), 0, false);
        // Weights of the system's font may go by one name.
        if base.is_none() {
            if let Some(&id) = k.by_name.get(&key) {
                return Some(id);
            }
        }
        let u = CTFontGetUnitsPerEm(f.0).max(1) as f64;
        let base = base.unwrap_or(u);
        let f = if CTFontGetSize(f.0) == base { f } else { Own::of(CTFontCreateCopyWithAttributes(f.0, base, if lean { &LEAN } else { null() }, null()))? };
        let e = |v: f64| (v / base) as f32;
        let (asc, desc) = (CTFontGetAscent(f.0), CTFontGetDescent(f.0));
        let extra = ((asc + desc) * (tall - 1.0)).max(0.0);
        let (gap, under, thick, xh) = (CTFontGetLeading(f.0), CTFontGetUnderlinePosition(f.0), CTFontGetUnderlineThickness(f.0), CTFontGetXHeight(f.0));
        let color = CTFontGetSymbolicTraits(f.0) & COLOR != 0;
        let mut face = Face::new(Font { font: f, base, lean }, u as f32);
        face.asc = e(asc + extra);
        face.desc = e(desc);
        face.gap = e(gap);
        face.under = e(-under);
        face.thick = e(thick);
        face.strike = e(xh * 0.5 + thick * 0.5);
        face.xh = e(xh);
        face.color = color;
        face.fake_bold = fake;
        let id = add(k, face)?;
        k.by_name.insert(key, id);
        Some(id)
    }
}

pub fn load(f: &Face, cps: &[u32]) -> Vec<G> {
    let extra = if f.fake_bold { f.upem / 50.0 } else { 0.0 };
    let mut gids = vec![0u16; cps.len()];
    unsafe {
        if cps.iter().all(|c| *c < 0x10000) {
            let s: Vec<u16> = cps.iter().map(|c| *c as u16).collect();
            CTFontGetGlyphsForCharacters(f.face.font.0, s.as_ptr(), gids.as_mut_ptr(), s.len() as isize);
        } else {
            for (c, g) in cps.iter().zip(&mut gids) {
                let (mut s, mut two) = ([0u16; 2], [0u16; 2]);
                let n = char::from_u32(*c).map_or(0, |c| c.encode_utf16(&mut s).len());
                CTFontGetGlyphsForCharacters(f.face.font.0, s.as_ptr(), two.as_mut_ptr(), n as isize);
                *g = two[0];
            }
        }
        let mut adv = vec![Pair::default(); cps.len()];
        CTFontGetAdvancesForGlyphs(f.face.font.0, 1, gids.as_ptr(), adv.as_mut_ptr(), gids.len() as isize);
        let k = f.upem as f64 / f.face.base;
        gids.iter().zip(&adv).map(|(g, a)| G { gid: *g, adv: ((a.x * k).round() as f32 + extra).clamp(0.0, 65535.0) as u16 }).collect()
    }
}

/// The font the system would use for a character that `like` cannot draw.
pub fn other(c: char, like: FontId, bold: bool, italic: bool) -> Option<FontId> {
    let from = super::face(like);
    // Signs that are both text and emoji are text here, unless there is no such font. Hearts are red.
    let ways: &[&str] = if c < '\u{1F000}' && c != '❤' { &["\u{FE0E}", ""] } else { &["\u{FE0F}", ""] };
    for w in ways {
        let s = string(&format!("{c}{w}"))?;
        let f = unsafe { Own::of(CTFontCreateForString(from.face.font.0, s.0, Range { at: 0, len: (c.len_utf16() + w.encode_utf16().count()) as isize })) }?;
        let name = unsafe { Own::of(CTFontCopyPostScriptName(f.0)) }.map(|n| text(n.0)).unwrap_or_default();
        if name.contains("LastResort") || name == "AppleColorEmoji" && *w == "\u{FE0E}" {
            continue;
        }
        let traits = unsafe { CTFontGetSymbolicTraits(f.0) };
        let lean = italic && traits & 1 == 0 && traits & COLOR == 0;
        let fake = bold && traits & 2 == 0 && traits & COLOR == 0;
        // The size of the font it stands in for says nothing about its own grid.
        let id = open(&mut known(), f, None, lean, fake, 1.0)?;
        if super::face(id).has(c) {
            return Some(id);
        }
    }
    None
}

// ---- drawing ----

/// The font at the size it is drawn at, and what a glyph covers there with some room around it.
fn place(f: &Face, gid: u16, size: f32, sub: f32, room: f64) -> Option<(Own, R)> {
    unsafe {
        let font = Own::of(CTFontCreateCopyWithAttributes(f.face.font.0, size as f64, if f.face.lean { &LEAN } else { null() }, null()))?;
        let mut a = Area::default();
        CTFontGetBoundingRectsForGlyphs(font.0, 1, &gid, &mut a, 1);
        if a.size.x <= 0.0 || a.size.y <= 0.0 || a.size.x > 2000.0 || a.size.y > 2000.0 {
            return None;
        }
        let x = a.at.x + sub as f64;
        Some((font, ((x - room).floor() as i32, (-(a.at.y + a.size.y) - room).floor() as i32, (x + a.size.x + room).ceil() as i32, (-a.at.y + room).ceil() as i32)))
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(font: &Own, k: f64, gid: u16, sub: f32, r: R, bold: f64, data: *mut c_void, row: usize, space: Ref, info: u32) -> bool {
    unsafe {
        let c = CGBitmapContextCreate(data, (r.2 - r.0) as usize, (r.3 - r.1) as usize, 8, row, space, info);
        if c.is_null() {
            return false;
        }
        // Without the system's own thickening: `paint` gives dark text its weight.
        CGContextSetAllowsFontSmoothing(c, 0);
        CGContextSetShouldSmoothFonts(c, 0);
        CGContextSetAllowsFontSubpixelPositioning(c, 1);
        CGContextSetShouldSubpixelPositionFonts(c, 1);
        CGContextSetAllowsFontSubpixelQuantization(c, 0);
        CGContextSetShouldSubpixelQuantizeFonts(c, 0);
        if bold > 0.0 {
            CGContextSetTextDrawingMode(c, 2);
            CGContextSetLineWidth(c, bold);
        }
        // Up is up here, and the first row in memory is the top one.
        CGContextScaleCTM(c, k, k);
        CTFontDrawGlyphs(font.0, &gid, &Pair { x: (sub as f64 - r.0 as f64) / k, y: r.3 as f64 / k }, 1, c);
        CGContextRelease(c);
        true
    }
}

/// Coverage of a glyph, three equal bytes per pixel: screens of Macs have no use for their stripes.
pub fn ink(f: &Face, gid: u16, size: f32, sub: f32, _lcd: bool) -> Option<(R, Vec<u8>)> {
    let bold = if f.fake_bold { size as f64 / 28.0 } else { 0.0 };
    let (font, r) = place(f, gid, size, sub, 1.0 + bold)?;
    let (w, h) = ((r.2 - r.0) as usize, (r.3 - r.1) as usize);
    let mut a = vec![0u8; w * h];
    // 7: alpha only.
    draw(&font, 1.0, gid, sub, r, bold, a.as_mut_ptr().cast(), w, null(), 7).then(|| (r, a.iter().flat_map(|p| [*p; 3]).collect()))
}

/// A glyph that has its own colours (emoji), as 0xAARRGGBB with the colour multiplied by alpha.
pub fn picture(f: &Face, gid: u16, size: f32) -> Option<(R, Vec<u32>)> {
    // The emoji font makes small ones wider than their size says, and they were measured in a large
    // one: drawn large and shrunk they fit in their places.
    let large = size.max(64.0);
    let k = (size / large) as f64;
    let (font, r) = place(f, gid, large, 0.0, 1.0)?;
    let less = |v: i32| v as f64 * k;
    let r: R = (less(r.0).floor() as i32, less(r.1).floor() as i32, less(r.2).ceil() as i32, less(r.3).ceil() as i32);
    let (w, h) = ((r.2 - r.0) as usize, (r.3 - r.1) as usize);
    let mut px = vec![0u32; w * h];
    let space = Own::of(unsafe { CGColorSpaceCreateDeviceRGB() })?;
    // Alpha first and multiplied in (2), as numbers of 32 bits in the order of the processor (2 << 12).
    draw(&font, k, gid, 0.0, r, 0.0, px.as_mut_ptr().cast(), w * 4, space.0, 2 | 2 << 12).then_some((r, px))
}