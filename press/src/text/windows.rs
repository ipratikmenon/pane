//! Fonts through DirectWrite.

use std::sync::OnceLock;

use windows::core::{implement, w, Interface, BOOL, HSTRING, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

use super::{add, named, Face, FontId, Known, G};

pub type Font = IDWriteFontFace;

struct Sys {
    factory: IDWriteFactory2,
    set: IDWriteFontCollection,
    fallback: Option<IDWriteFontFallback>,
}
unsafe impl Send for Sys {}
unsafe impl Sync for Sys {}

static SYS: OnceLock<Sys> = OnceLock::new();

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

/// The font for a name that stands for a kind of font.
pub fn generic(low: &str) -> Option<&'static str> {
    Some(match low {
        "serif" | "times" | "ui-serif" => "Times New Roman",
        "sans-serif" | "helvetica" | "ui-sans-serif" => "Arial",
        "monospace" | "ui-monospace" => "Consolas",
        "courier" => "Courier New",
        "system-ui" => "Segoe UI",
        "emoji" => "Segoe UI Emoji",
        _ => return None,
    })
}

pub fn find(k: &mut Known, name: &str, weight: u16, italic: bool) -> Option<FontId> {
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
    font.and_then(|f| open(k, &f))
}

fn open(k: &mut Known, font: &IDWriteFont) -> Option<FontId> {
    unsafe {
        let face = font.CreateFontFace().ok()?;
        let mut m = DWRITE_FONT_METRICS::default();
        face.GetMetrics(&mut m);
        let u = m.designUnitsPerEm.max(1) as f32;
        let color = face.cast::<IDWriteFontFace2>().is_ok_and(|f| f.IsColorFont().as_bool());
        let fake_bold = face.GetSimulations().0 & DWRITE_FONT_SIMULATIONS_BOLD.0 != 0;
        let mut f = Face::new(face, u);
        f.asc = m.ascent as f32 / u;
        f.desc = m.descent as f32 / u;
        f.gap = m.lineGap as f32 / u;
        f.under = -m.underlinePosition as f32 / u;
        f.thick = m.underlineThickness as f32 / u;
        f.strike = m.strikethroughPosition as f32 / u;
        f.xh = m.xHeight as f32 / u;
        f.color = color;
        f.fake_bold = fake_bold;
        add(k, f)
    }
}

pub fn load(f: &Face, cps: &[u32]) -> Vec<G> {
    let mut gids = vec![0u16; cps.len()];
    let mut m = vec![DWRITE_GLYPH_METRICS::default(); cps.len()];
    unsafe {
        let _ = f.face.GetGlyphIndices(cps.as_ptr(), cps.len() as u32, gids.as_mut_ptr());
        let _ = f.face.GetDesignGlyphMetrics(gids.as_ptr(), cps.len() as u32, m.as_mut_ptr(), false);
    }
    let extra = if f.fake_bold { f.upem / 50.0 } else { 0.0 };
    gids.iter().zip(&m).map(|(g, m)| G { gid: *g, adv: (m.advanceWidth as f32 + extra) as u16 }).collect()
}

/// The font the system would use for a character that `_like` cannot draw.
pub fn other(c: char, _like: FontId, bold: bool, italic: bool) -> Option<FontId> {
    let fb = sys().fallback.as_ref()?;
    let mut buf = [0u16; 2];
    let text = c.encode_utf16(&mut buf).to_vec();
    let n = text.len() as u32;
    let src: IDWriteTextAnalysisSource = One(text).into();
    let mut font = None;
    let (mut len, mut scale) = (0, 0.0);
    unsafe {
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
        .ok()?;
        // The same font comes back for many characters: find it again by its name.
        let names = font?.GetFontFamily().and_then(|f| f.GetFamilyNames()).ok()?;
        let mut b = [0u16; 128];
        names.GetString(0, &mut b).ok()?;
        let name = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
        named(&mut super::known(), &name, if bold { 700 } else { 400 }, italic)
    }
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
