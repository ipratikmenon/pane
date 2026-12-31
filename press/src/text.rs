//! Fonts of the system. A character becomes a glyph and a width by two array lookups, so
//! the tape can keep plain text: glyphs are looked up again while printing.
//!
//! There is no shaping: Latin, Greek, Cyrillic, Chinese, Japanese and Korean come out right; a page
//! in a script whose letters join or reorder is handed over (`judge`).

use std::sync::{Mutex, OnceLock};

use crate::html::Map;
use crate::style::{commas, unquote};

/// What each system does its own way: finding fonts, and looking into them.
#[cfg(windows)]
#[path = "text/windows.rs"]
mod sys;
#[cfg(target_os = "macos")]
#[path = "text/mac.rs"]
mod sys;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "text/linux.rs"]
mod sys;
#[cfg(windows)]
pub use sys::factory;
#[cfg(unix)]
pub(crate) use sys::{ink, picture};

pub type FontId = u8;

#[derive(Clone, Copy, Default)]
pub struct G {
    pub gid: u16,
    /// In font units.
    adv: u16,
}

pub struct Face {
    pub face: sys::Font,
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

#[derive(Default)]
struct Known {
    count: usize,
    by_name: Map<(String, u16, bool), FontId>,
    by_list: Map<(String, u16, bool), FontId>,
    by_char: Map<(u32, bool, bool), FontId>,
}

static FACES: [OnceLock<Face>; 256] = [const { OnceLock::new() }; 256];
static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();

pub fn face(id: FontId) -> &'static Face {
    FACES[id as usize].get().unwrap_or_else(|| {
        pick("serif", 400, false);
        FACES[0].get().unwrap()
    })
}

fn known() -> std::sync::MutexGuard<'static, Known> {
    KNOWN.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The first font of a `font-family` list that this computer has.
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
        if n.is_empty() {
            continue;
        }
        let name = sys::generic(&low).unwrap_or(n);
        got = named(&mut k, name, weight, italic);
        if got.is_some() {
            break;
        }
    }
    let f = got.or_else(|| named(&mut k, sys::generic("serif").unwrap_or("serif"), weight, italic)).unwrap_or(0);
    k.by_list.insert(key, f);
    f
}

fn named(k: &mut Known, name: &str, weight: u16, italic: bool) -> Option<FontId> {
    let key = (name.to_ascii_lowercase(), weight, italic);
    if let Some(&f) = k.by_name.get(&key) {
        return (f != 255).then_some(f);
    }
    let f = sys::find(k, name, weight, italic).unwrap_or(255);
    k.by_name.insert(key, f);
    (f != 255).then_some(f)
}

fn add(k: &mut Known, f: Face) -> Option<FontId> {
    if k.count >= 255 {
        return None;
    }
    let i = k.count;
    k.count += 1;
    let _ = FACES[i].set(f);
    Some(i as FontId)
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
    fn new(face: sys::Font, upem: f32) -> Self {
        Face { face, pages: [const { OnceLock::new() }; 256], high: Mutex::default(), upem, asc: 0.0, desc: 0.0, gap: 0.0, under: 0.0, thick: 0.0, strike: 0.0, xh: 0.0, color: false, fake_bold: false }
    }

    pub fn g(&self, c: char) -> G {
        let u = c as u32;
        if is_silent(c) {
            return G { gid: u16::MAX, adv: 0 };
        }
        if u < 0x10000 {
            let page = self.pages[(u >> 8) as usize].get_or_init(|| {
                let v = sys::load(self, &std::array::from_fn::<u32, 256, _>(|i| (u & 0xFF00) | i as u32));
                let mut b = Box::new([G::default(); 256]);
                b.copy_from_slice(&v);
                b
            });
            return page[(u & 255) as usize];
        }
        *self.high.lock().unwrap_or_else(|e| e.into_inner()).entry(c).or_insert_with(|| sys::load(self, &[u])[0])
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
    let f = sys::other(c, like, bold, italic).unwrap_or(like);
    known().by_char.insert(key, f);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_widths() {
        let a = pick("No Such Font, Arial, serif", 400, false);
        assert_eq!(a, pick("arial", 420, false));
        // Elsewhere the system has its own idea of a font without serifs.
        #[cfg(windows)]
        assert_eq!(a, pick("sans-serif", 420, false));
        assert_ne!(a, pick("Arial", 700, false));
        let f = face(a);
        // Arial, and the fonts made to stand in for it: "i" is 455 and "m" 1706 of 2048 units.
        assert!((f.width("im", 2048.0, 0.0) - 2161.0).abs() < 1.0);
        assert_eq!(f.width("\u{200B}\u{AD}", 16.0, 1.0), 0.0);
        assert!(!f.has('漢'));
        assert!(face(fallback('漢', a, 400, false)).has('漢'));
        assert!(face(fallback('😀', a, 400, false)).has('😀'));
    }
}
