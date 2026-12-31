//! Glyphs drawn by DirectWrite.

use windows::Win32::Graphics::DirectWrite::*;

use super::{blend, Glyph, Glyphs, R};
use crate::text::{self, FontId};

impl Glyphs {
    pub(super) fn draw(&mut self, font: FontId, gid: u16, size: f32, sub: u32) -> Option<Glyph> {
        let face = text::face(font);
        let adv = 0.0;
        let off = DWRITE_GLYPH_OFFSET::default();
        let run = DWRITE_GLYPH_RUN {
            fontFace: std::mem::ManuallyDrop::new(Some(face.face.clone())),
            fontEmSize: size,
            glyphCount: 1,
            glyphIndices: &gid,
            glyphAdvances: &adv,
            glyphOffsets: &off,
            isSideways: false.into(),
            bidiLevel: 0,
        };
        let r = if face.color { self.emoji(&run) } else { None }.or_else(|| {
            let (r, ink) = ink(&run, sub as f32 / 4.0)?;
            let at = self.ink.len() as u32;
            self.ink.extend_from_slice(&ink);
            Some(Glyph { x: r.0 as i16, y: r.1 as i16, w: (r.2 - r.0) as u16, h: (r.3 - r.1) as u16, at, own: false })
        });
        drop(std::mem::ManuallyDrop::into_inner(run.fontFace));
        r
    }

    /// Emoji are drawn as layers, one colour each.
    fn emoji(&mut self, run: &DWRITE_GLYPH_RUN) -> Option<Glyph> {
        unsafe {
            let e = text::factory().TranslateColorGlyphRun(0.0, 0.0, run, None, DWRITE_MEASURING_MODE_NATURAL, None, 0).ok()?;
            let mut all: Option<R> = None;
            let mut layers = Vec::new();
            while e.MoveNext().is_ok_and(|b| b.as_bool()) {
                let c = &*e.GetCurrentRun().ok()?;
                if let Some((r, ink)) = ink(&c.glyphRun, 0.0) {
                    all = Some(all.map_or(r, |a| (a.0.min(r.0), a.1.min(r.1), a.2.max(r.2), a.3.max(r.3))));
                    let col = if c.paletteIndex == 0xFFFF { [0.0, 0.0, 0.0, 1.0] } else { [c.runColor.r, c.runColor.g, c.runColor.b, c.runColor.a] };
                    layers.push((r, ink, col));
                }
            }
            let a = all?;
            let (w, h) = ((a.2 - a.0) as usize, (a.3 - a.1) as usize);
            let at = self.own.len();
            self.own.resize(at + w * h, 0);
            for (r, ink, c) in layers {
                let lw = (r.2 - r.0) as usize;
                for (i, p) in ink.chunks_exact(3).enumerate() {
                    let cov = (p[0] as f32 + p[1] as f32 + p[2] as f32) / 765.0 * c[3];
                    let q = at + ((r.1 - a.1) as usize + i / lw) * w + (r.0 - a.0) as usize + i % lw;
                    let s = |k: usize| (c[k] * cov * 255.0 + 0.5) as u32;
                    self.own[q] = blend(self.own[q], ((cov * 255.0) as u32) << 24 | s(0) << 16 | s(1) << 8 | s(2));
                }
            }
            Some(Glyph { x: a.0 as i16, y: a.1 as i16, w: w as u16, h: h as u16, at: at as u32, own: true })
        }
    }
}

/// Coverage of a glyph, three bytes per pixel: one for each of a screen pixel's stripes.
fn ink(run: &DWRITE_GLYPH_RUN, sub: f32) -> Option<(R, Vec<u8>)> {
    unsafe {
        let f: &IDWriteFactory = text::factory();
        let a = f.CreateGlyphRunAnalysis(run, 1.0, None, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL, sub, 0.0).ok()?;
        let r = a.GetAlphaTextureBounds(DWRITE_TEXTURE_CLEARTYPE_3x1).ok()?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 || w > 2000 || h > 2000 {
            return None;
        }
        let mut b = vec![0u8; (w * h * 3) as usize];
        a.CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1, &r, &mut b).ok()?;
        Some(((r.left, r.top, r.right, r.bottom), b))
    }
}
