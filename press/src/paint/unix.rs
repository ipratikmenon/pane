//! Glyphs drawn from the outlines and pictures that `text` finds in the fonts.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::{Glyph, Glyphs};
use crate::text::{self, FontId};

/// Whether the screen's stripes are used. Without them a glyph is drawn sharper, not three times.
static LCD: AtomicBool = AtomicBool::new(false);

pub(super) fn lcd(on: bool) {
    LCD.store(on, Relaxed);
}

impl Glyphs {
    pub(super) fn draw(&mut self, font: FontId, gid: u16, size: f32, sub: u32) -> Option<Glyph> {
        let face = text::face(font);
        let good = |r: (i32, i32, i32, i32)| r.2 > r.0 && r.3 > r.1 && r.2 - r.0 <= 2000 && r.3 - r.1 <= 2000;
        if face.color {
            if let Some((r, px)) = text::picture(face, gid, size).filter(|p| good(p.0)) {
                let at = self.own.len() as u32;
                self.own.extend_from_slice(&px);
                return Some(Glyph { x: r.0 as i16, y: r.1 as i16, w: (r.2 - r.0) as u16, h: (r.3 - r.1) as u16, at, own: true });
            }
        }
        let (r, ink) = text::ink(face, gid, size, sub as f32 / 4.0, LCD.load(Relaxed)).filter(|p| good(p.0))?;
        let at = self.ink.len() as u32;
        self.ink.extend_from_slice(&ink);
        Some(Glyph { x: r.0 as i16, y: r.1 as i16, w: (r.2 - r.0) as u16, h: (r.3 - r.1) as u16, at, own: false })
    }
}