//! Fonts through DirectWrite. A character becomes a glyph and a width by two array lookups, so
//! the tape can keep plain text: glyphs are looked up again while printing.
//!
//! There is no shaping: Latin, Greek, Cyrillic, Chinese, Japanese and Korean come out right; a page
//! in a script whose letters join or reorder is handed over (`judge`).

use std::sync::{Mutex, OnceLock};

use windows::core::{implement, w, Interface, BOOL, HSTRING, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

use crate::html::Map;
use crate::style::{commas, unquote};

pub type FontId = u8;

#[derive(Clone, Copy, Default)]
pub struct G {
    pub gid: u16,
    /// In font units.
    adv: u16,
}

pub struct Face {
    pub face: IDWriteFontFace,
    /// Glyphs of 256 characters at a time, looked up when first used.
    pages: [OnceLock<Box<[G; 256]>>; 256],
    high: Mutex<Map<char, G>>,
    upem: f32,
    /// In ems.
    pub asc: f32,
    pub desc: f32,
    pub gap: f32,
    pub under: f32,
    pub thick: f32,
    pub strike: f32,
    pub xh: f32,
    pub color: bool,
    fake_bold: bool,
}

// SAFETY: font faces of a shared factory may be used from any thread.
unsafe impl Send for Face {}
unsafe impl Sync for Face {}

struct Sys {
    factory: IDWriteFactory2,
    set: IDWriteFontCollection,
    fallback: Option<IDWriteFontFallback>,
}
unsafe impl Send for Sys {}
unsafe impl Sync for Sys {}

#[derive(Default)]
struct Known {
    count: usize,
    by_name: Map<(String, u16, bool), FontId>,
    by_list: Map<(String, u16, bool), FontId>,
    by_char: Map<(u32, bool, bool), FontId>,
}

static SYS: OnceLock<Sys> = OnceLock::new();
static FACES: [OnceLock<Face>; 256] = [const { OnceLock::new() }; 256];
static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();

fn sys() -> &'static Sys {
    SYS.get_or_init(|| unsafe {
        // Every Windows this runs on has both; without fonts there is nothing to show.
        let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("DirectWrite");
        let mut set = None;
        let _ = factory.GetSystemFontCollection(&mut set, false);
        Sys { fallback: factory.GetSystemFontFallback().ok(), set: set.expect("fonts"), factory }
    })
}

pub fn factory() -> &'static IDWriteFactory2 {
    &sys().factory
}

pub fn face(id: FontId) -> &'static Face {
    FACES[id as usize].get().unwrap_or_else(|| {
        pick("serif", 400, false);
        FACES[0].get().unwrap()
    })
}

fn known() -> std::sync::MutexGuard<'static, Known> {
    KNOWN.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The first font of a `font-family` list that this PC has.
pub fn pick(list: &str, weight: u16, italic: bool) -> FontId {
    let weight = (weight.clamp(1, 1000) + 50) / 100 * 100;
    let mut k = known();
    let key = (list.to_string(), weight, italic);
    if let Some(&f) = k.by_list.get(&key) {
        return f;
    }
    let mut got = None;
    for n in commas(list) {
        let n = unquote(n);
        let low = n.to_ascii_lowercase();
        let name = match &low[..] {
            "serif" | "times" | "ui-serif" => "Times New Roman",
            "sans-serif" | "helvetica" | "ui-sans-serif" => "Arial",
            "monospace" | "ui-monospace" => "Consolas",
            "courier" => "Courier New",
            "system-ui" => "Segoe UI",
            "emoji" => "Segoe UI Emoji",
            "" => continue,
            _ => n,
        };
        got = named(&mut k, name, weight, italic);
        if got.is_some() {
            break;
        }
    }
    let f = got.or_else(|| named(&mut k, "Times New Roman", weight, italic)).unwrap_or(0);
    k.by_list.insert(key, f);
    f
}

fn named(k: &mut Known, name: &str, weight: u16, italic: bool) -> Option<FontId> {
    let key = (name.to_ascii_lowercase(), weight, italic);
    if let Some(&f) = k.by_name.get(&key) {
        return (f != 255).then_some(f);
    }
    let s = sys();
    let font = unsafe {
        let mut i = 0;
        let mut yes = BOOL(0);
        let _ = s.set.FindFamilyName(&HSTRING::from(name), &mut i, &mut yes);
        if yes.as_bool() {
            s.set.GetFontFamily(i).and_then(|f| {
                f.GetFirstMatchingFont(DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STRETCH_NORMAL, if italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL })
            })
            .ok()
        } else {
            None
        }
    };
    let f = font.and_then(|f| add(k, &f)).unwrap_or(255);
    k.by_name.insert(key, f);
    (f != 255).then_some(f)
}

fn add(k: &mut Known, font: &IDWriteFont) -> Option<FontId> {
    if k.count >= 255 {
        return None;
    }
    unsafe {
        let face = font.CreateFontFace().ok()?;
        let mut m = DWRITE_FONT_METRICS::default();
        face.GetMetrics(&mut m);
        let u = m.designUnitsPerEm.max(1) as f32;
        let color = face.cast::<IDWriteFontFace2>().is_ok_and(|f| f.IsColorFont().as_bool());
        let f = Face {
            pages: [const { OnceLock::new() }; 256],
            high: Mutex::default(),
            upem: u,
            asc: m.ascent as f32 / u,
            desc: m.descent as f32 / u,
            gap: m.lineGap as f32 / u,
            under: -m.underlinePosition as f32 / u,
            thick: m.underlineThickness as f32 / u,
            strike: m.strikethroughPosition as f32 / u,
            xh: m.xHeight as f32 / u,
            color,
            fake_bold: face.GetSimulations().0 & DWRITE_FONT_SIMULATIONS_BOLD.0 != 0,
            face,
        };
        let i = k.count;
        k.count += 1;
        let _ = FACES[i].set(f);
        Some(i as FontId)
    }
}

/// The font of the same family in another weight or slant.
pub fn like(id: FontId, weight: u16, italic: bool) -> FontId {
    let name = {
        let k = known();
        let of = k.by_name.iter().find(|(_, f)| **f == id).map(|(n, _)| n.0.clone());
        of
    };
    name.map_or(id, |n| pick(&n, weight, italic))
}

/// Characters that take no room and no ink.
/// Opens the usual fonts. The first use of each costs Windows some time, which is better spent while
/// the network is still busy.
pub fn warm() {
    let word = |f: FontId| face(f).width("Ag 1", 16.0, 0.0);
    for list in ["sans-serif", "serif", "system-ui", "monospace", "Verdana", "Georgia"] {
        word(pick(list, 400, false));
        word(pick(list, 700, false));
    }
    let f = pick("sans-serif", 400, false);
    for c in ['▾', '▲', '•'] {
        word(fallback(c, f, 400, false));
    }
}

/// Fonts of symbols, where a word stands for a picture. Without the font the word means nothing.
pub fn is_icons(list: &str) -> bool {
    let first = list.split(',').next().unwrap_or("").to_ascii_lowercase();
    ["icon", "symbols", "awesome", "glyph"].iter().any(|w| first.contains(w)) && !first.contains("segoe")
}

pub fn is_silent(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{AD}' | '\u{FE00}'..='\u{FE0F}' | '\0'..='\u{1F}' | '\u{7F}' | '\u{E000}'..='\u{F8FF}')
}

impl Face {
    fn load(&self, cps: &[u32]) -> Vec<G> {
        let mut gids = vec![0u16; cps.len()];
        let mut m = vec![DWRITE_GLYPH_METRICS::default(); cps.len()];
        unsafe {
            let _ = self.face.GetGlyphIndices(cps.as_ptr(), cps.len() as u32, gids.as_mut_ptr());
            let _ = self.face.GetDesignGlyphMetrics(gids.as_ptr(), cps.len() as u32, m.as_mut_ptr(), false);
        }
        let extra = if self.fake_bold { self.upem / 50.0 } else { 0.0 };
        gids.iter().zip(&m).map(|(g, m)| G { gid: *g, adv: (m.advanceWidth as f32 + extra) as u16 }).collect()
    }

    pub fn g(&self, c: char) -> G {
        let u = c as u32;
        if is_silent(c) {
            return G { gid: u16::MAX, adv: 0 };
        }
        if u < 0x10000 {
            let page = self.pages[(u >> 8) as usize].get_or_init(|| {
                let v = self.load(&std::array::from_fn::<u32, 256, _>(|i| (u & 0xFF00) | i as u32));
                let mut b = Box::new([G::default(); 256]);
                b.copy_from_slice(&v);
                b
            });
            return page[(u & 255) as usize];
        }
        *self.high.lock().unwrap_or_else(|e| e.into_inner()).entry(c).or_insert_with(|| self.load(&[u])[0])
    }

    /// Whether the font can draw it.
    pub fn has(&self, c: char) -> bool {
        self.g(c).gid != 0
    }

    pub fn adv(&self, g: G, size: f32) -> f32 {
        g.adv as f32 * size / self.upem
    }

    pub fn width(&self, s: &str, size: f32, ls: f32) -> f32 {
        let mut w = 0u32;
        let mut n = 0;
        for c in s.chars() {
            let g = self.g(c);
            w += g.adv as u32;
            n += u32::from(g.gid != u16::MAX);
        }
        w as f32 * size / self.upem + n as f32 * ls
    }

    pub fn line(&self, size: f32) -> f32 {
        // Whole pixels, as other browsers do: it keeps lines at even distances.
        (self.asc * size).round() + (self.desc * size).round() + self.gap * size
    }
}

/// A font that can draw a character the chosen one cannot.
pub fn fallback(c: char, like: FontId, weight: u16, italic: bool) -> FontId {
    let bold = weight >= 600;
    let key = (c as u32 >> 6, bold, italic);
    if let Some(&f) = known().by_char.get(&key) {
        if face(f).has(c) {
            return f;
        }
    }
    let Some(fb) = &sys().fallback else { return like };
    let mut buf = [0u16; 2];
    let text = c.encode_utf16(&mut buf).to_vec();
    let n = text.len() as u32;
    let src: IDWriteTextAnalysisSource = One(text).into();
    let mut font = None;
    let (mut len, mut scale) = (0, 0.0);
    let ok = unsafe {
        fb.MapCharacters(
            &src,
            0,
            n,
            None,
            PCWSTR::null(),
            DWRITE_FONT_WEIGHT(if bold { 700 } else { 400 }),
            if italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL },
            DWRITE_FONT_STRETCH_NORMAL,
            &mut len,
            &mut font,
            &mut scale,
        )
    };
    let mut k = known();
    let f = font.filter(|_| ok.is_ok()).and_then(|f| {
        // The same font comes back for many characters: find it again by its name.
        let name = unsafe {
            let names = f.GetFontFamily().and_then(|f| f.GetFamilyNames()).ok()?;
            let mut b = [0u16; 128];
            names.GetString(0, &mut b).ok()?;
            String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)])
        };
        named(&mut k, &name, if bold { 700 } else { 400 }, italic)
    });
    let f = f.unwrap_or(like);
    k.by_char.insert(key, f);
    f
}

/// One character, in the form DirectWrite asks for text.
#[implement(IDWriteTextAnalysisSource)]
struct One(Vec<u16>);

impl IDWriteTextAnalysisSource_Impl for One_Impl {
    fn GetTextAtPosition(&self, at: u32, text: *mut *mut u16, len: *mut u32) -> windows::core::Result<()> {
        unsafe {
            let in_it = (at as usize) < self.0.len();
            *text = if in_it { self.0.as_ptr().add(at as usize).cast_mut() } else { std::ptr::null_mut() };
            *len = if in_it { self.0.len() as u32 - at } else { 0 };
        }
        Ok(())
    }
    fn GetTextBeforePosition(&self, _: u32, text: *mut *mut u16, len: *mut u32) -> windows::core::Result<()> {
        unsafe {
            *text = std::ptr::null_mut();
            *len = 0;
        }
        Ok(())
    }
    fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }
    fn GetLocaleName(&self, _: u32, len: *mut u32, name: *mut *mut u16) -> windows::core::Result<()> {
        unsafe {
            *len = self.0.len() as u32;
            *name = w!("en-us").0.cast_mut();
        }
        Ok(())
    }
    fn GetNumberSubstitution(&self, _: u32, len: *mut u32, out: windows::core::OutRef<IDWriteNumberSubstitution>) -> windows::core::Result<()> {
        unsafe {
            *len = self.0.len() as u32;
        }
        out.write(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_widths() {
        let a = pick("No Such Font, Arial, serif", 400, false);
        assert_eq!(a, pick("sans-serif", 420, false));
        assert_ne!(a, pick("Arial", 700, false));
        let f = face(a);
        // Arial: "i" is 455 and "m" 1706 of 2048 units.
        assert!((f.width("im", 2048.0, 0.0) - 2161.0).abs() < 1.0);
        assert_eq!(f.width("\u{200B}\u{AD}", 16.0, 1.0), 0.0);
        assert!(!f.has('漢'));
        assert!(face(fallback('漢', a, 400, false)).has('漢'));
        assert!(face(fallback('😀', a, 400, false)).has('😀'));
    }
}
