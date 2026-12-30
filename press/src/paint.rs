//! Prints a stretch of the tape into plain memory. The processor does all of it: a screenful is a
//! millisecond or two, and no graphics driver has to be loaded for it.

use windows::Win32::Graphics::DirectWrite::*;

use crate::html::Map;
use crate::image::Bitmap;
use crate::tape::*;
use crate::text::{self, FontId};

#[derive(Default)]
pub struct Surface {
    pub w: usize,
    pub h: usize,
    /// 0xXXRRGGBB, top row first.
    pub px: Vec<u32>,
}

impl Surface {
    pub fn resize(&mut self, w: usize, h: usize) {
        if (w, h) != (self.w, self.h) {
            (self.w, self.h) = (w, h);
            self.px = vec![0; w * h];
        }
    }

    /// Moves the picture up by `d` rows (down when negative).
    pub fn scroll(&mut self, d: isize) {
        let n = d.unsigned_abs() * self.w;
        let len = self.px.len();
        if n < len {
            if d > 0 { self.px.copy_within(n.., 0) } else { self.px.copy_within(..len - n, n) }
        }
    }
}

/// Device pixels: left, top, right, bottom.
type R = (i32, i32, i32, i32);

fn cut(a: R, b: R) -> R {
    (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3))
}

#[derive(Clone, Copy)]
struct Glyph {
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    at: u32,
    /// Has its own colours (emoji).
    own: bool,
}

/// Prepared glyphs. The text of a page uses a few hundred.
#[derive(Default)]
pub struct Glyphs {
    map: Map<(u32, u32), Glyph>,
    ink: Vec<u8>,
    own: Vec<u32>,
}

impl Glyphs {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn size(&self) -> usize {
        self.ink.capacity() + self.own.capacity() * 4 + self.map.capacity() * 28
    }

    fn get(&mut self, font: FontId, gid: u16, size: f32, sub: u32) -> Glyph {
        let key = ((font as u32) << 24 | sub << 16 | gid as u32, size.to_bits());
        if let Some(g) = self.map.get(&key) {
            return *g;
        }
        if self.ink.len() + self.own.len() * 4 > 1 << 20 {
            self.clear();
        }
        let g = self.draw(font, gid, size, sub).unwrap_or(Glyph { x: 0, y: 0, w: 0, h: 0, at: 0, own: false });
        self.map.insert(key, g);
        g
    }

    fn draw(&mut self, font: FontId, gid: u16, size: f32, sub: u32) -> Option<Glyph> {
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

/// A colour with multiplied alpha over another.
fn blend(d: u32, s: u32) -> u32 {
    let a = s >> 24;
    if a == 255 {
        return s;
    }
    let k = 256 - a;
    let rb = ((d & 0xFF_00FF) * k >> 8) & 0xFF_00FF;
    let ag = ((d >> 8 & 0xFF_00FF) * k) & 0xFF00_FF00;
    s.wrapping_add(rb | ag)
}

fn premul(c: u32) -> u32 {
    let a = c >> 24;
    if a == 255 {
        return c;
    }
    let m = |s: u32| (c >> s & 255) * a / 255;
    a << 24 | m(16) << 16 | m(8) << 8 | m(0)
}

fn fade(c: u32, k: f32) -> u32 {
    let m = |s: u32| ((c >> s & 255) as f32 * k) as u32;
    m(24) << 24 | m(16) << 16 | m(8) << 8 | m(0)
}

pub struct Scene<'a> {
    pub tape: &'a Tape,
    pub scale: f32,
    /// Device pixels above the view.
    pub top: i32,
    /// Coloured stretches of text: found words, the selection.
    pub lit: &'a [(u32, u32, u32)],
    /// Colour fringes that sharpen text on flat screens.
    pub lcd: bool,
    pub pics: &'a dyn Fn(u32, (u32, u32)) -> Option<&'a Bitmap>,
    pub nat: &'a dyn Fn(u32) -> Option<(f32, f32)>,
}

pub struct Printer {
    pub glyphs: Glyphs,
    list: Vec<u32>,
    /// Coverage as shown, for the text colour it was made for.
    curve: (u32, [u8; 256]),
}

impl Default for Printer {
    fn default() -> Self {
        Self { glyphs: Glyphs::default(), list: Vec::new(), curve: (1, [0; 256]) }
    }
}

/// The size a picture is decoded at, and where that lands: x, y, w, h in device pixels.
pub fn pic_place(o: &Op, p: &Pic, nat: Option<(f32, f32)>, scale: f32) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = (o.x * scale, o.y * scale, o.w * scale, o.h * scale);
    let n = nat.unwrap_or((w, h));
    let (nw, nh) = (n.0.max(0.01), n.1.max(0.01));
    match p.fill {
        Fill::Fill => (x, y, w, h),
        Fill::Contain | Fill::Cover => {
            let (a, b) = (w / nw, h / nh);
            let k = if p.fill == Fill::Cover { a.max(b) } else { a.min(b) };
            (x + (w - nw * k) / 2.0, y + (h - nh * k) / 2.0, nw * k, nh * k)
        }
        Fill::Tile { w: tw, h: th, x: px, y: py, pct, .. } => {
            let one = |v: f32, bit: u8, full: f32| if v < 0.0 { None } else if pct & bit != 0 { Some(v * full / 100.0) } else { Some(v * scale) };
            let (iw, ih) = match (one(tw, 1, w), one(th, 2, h)) {
                (Some(a), Some(b)) => (a, b),
                (Some(a), None) => (a, a * nh / nw),
                (None, Some(b)) => (b * nw / nh, b),
                _ => (nw * scale, nh * scale),
            };
            let at = |v: f32, bit: u8, room: f32| if pct & bit != 0 { v / 100.0 * room } else { v * scale };
            (x + at(px, 4, w - iw), y + at(py, 8, h - ih), iw, ih)
        }
    }
}

/// A place in device pixels. Pages may ask for boxes of any size, and sums of these have to fit.
fn at(v: f32) -> i32 {
    v.round().clamp(-1e8, 1e8) as i32
}

impl Printer {
    /// Prints rows `y0..y1` of the view.
    pub fn print(&mut self, s: &mut Surface, sc: &Scene, y0: i32, y1: i32) {
        let area = (0, y0.max(0), s.w as i32, y1.min(s.h as i32));
        if area.1 >= area.3 || s.w == 0 {
            return;
        }
        s.px[area.1 as usize * s.w..area.3 as usize * s.w].fill(sc.tape.bg);
        let mut list = std::mem::take(&mut self.list);
        sc.tape.within((area.1 + sc.top) as f32 / sc.scale, (area.3 + sc.top) as f32 / sc.scale, &mut list);
        for i in &list {
            let o = &sc.tape.ops[*i as usize];
            let mut clip = area;
            if o.clip != 0 {
                let c = sc.tape.clips[o.clip as usize];
                let r = |v: f32| at(v * sc.scale);
                clip = cut(clip, (r(c.x0), r(c.y0) - sc.top, r(c.x1), r(c.y1) - sc.top));
                if clip.0 >= clip.2 || clip.1 >= clip.3 {
                    continue;
                }
            }
            match o.kind {
                Kind::Box => self.deco(s, o, &sc.tape.decos[o.a as usize], sc, clip),
                Kind::Text => self.text(s, o, sc, clip),
                Kind::Pic => self.pic(s, o, sc, clip),
            }
        }
        self.list = list;
    }

    fn deco(&mut self, s: &mut Surface, o: &Op, d: &Deco, sc: &Scene, clip: R) {
        let k = sc.scale;
        let e = |v: f32| at(v * k);
        let r: R = (e(o.x), e(o.y) - sc.top, e(o.x + o.w), e(o.y + o.h) - sc.top);
        let c = cut(r, clip);
        if c.0 >= c.2 || c.1 >= c.3 {
            return;
        }
        let bw = d.bw.map(|b| if b > 0.0 { at(b * k).max(1) } else { 0 });
        let short = (r.2 - r.0).min(r.3 - r.1) as f32;
        let mut rad = d.radius.map(|q| if q < 0.0 { -q / 100.0 * short } else { q * k }.min(short / 2.0));
        if rad.iter().all(|q| *q < 0.8) {
            rad = [0.0; 4];
        }
        let bg = premul(d.bg);
        let shade = |x: i32, y: i32| {
            if !d.grad {
                return bg;
            }
            let t = if d.across { (x - r.0) as f32 / (r.2 - r.0) as f32 } else { (y - r.1) as f32 / (r.3 - r.1) as f32 };
            let m = |s: u32| ((d.bg >> s & 255) as f32 * (1.0 - t) + (d.bg2 >> s & 255) as f32 * t) as u32;
            premul(m(24) << 24 | m(16) << 16 | m(8) << 8 | m(0))
        };
        let inner: R = (r.0 + bw[3], r.1 + bw[0], r.2 - bw[1], r.3 - bw[2]);
        if rad == [0.0; 4] {
            if d.bg >> 24 != 0 || d.grad {
                if d.grad {
                    for y in c.1..c.3 {
                        for x in c.0..c.2 {
                            let p = &mut s.px[y as usize * s.w + x as usize];
                            *p = blend(*p, shade(x, y));
                        }
                    }
                } else {
                    fill(s, c, bg);
                }
            }
            let sides: [R; 4] = [(r.0, r.1, r.2, inner.1), (inner.2, r.1, r.2, r.3), (r.0, inner.3, r.2, r.3), (r.0, r.1, inner.0, r.3)];
            for i in 0..4 {
                if bw[i] > 0 && d.bc[i] >> 24 != 0 {
                    let q = cut(sides[i], c);
                    if d.dashed {
                        let step = (bw[i] * 2).max(3);
                        for y in q.1..q.3 {
                            for x in q.0..q.2 {
                                let along = if i % 2 == 0 { x - r.0 } else { y - r.1 };
                                if along / step % 2 == 0 {
                                    let p = &mut s.px[y as usize * s.w + x as usize];
                                    *p = blend(*p, premul(d.bc[i]));
                                }
                            }
                        }
                    } else {
                        fill(s, q, premul(d.bc[i]));
                    }
                }
            }
            return;
        }
        // Round corners: exact only near them.
        let thick = *bw.iter().max().unwrap() as f32;
        let top = (0..4).max_by_key(|i| bw[*i]).unwrap();
        let bc = premul(d.bc[top]);
        let big = rad.iter().fold(0.0, |a: f32, b| a.max(*b)).min(1e8).ceil() as i32 + 1;
        for y in c.1..c.3 {
            let near = y < r.1 + big.max(bw[0]) || y >= r.3 - big.max(bw[2]);
            let row = y as usize * s.w;
            if !near && !d.grad {
                let mut x = c.0;
                while x < c.2 {
                    let (col, to) = if x < inner.0 { (premul(d.bc[3]), inner.0) } else if x >= inner.2 { (premul(d.bc[1]), r.2) } else { (bg, inner.2) };
                    let to = to.min(c.2).max(x + 1);
                    if col >> 24 != 0 {
                        s.px[row + x as usize..row + to as usize].iter_mut().for_each(|p| *p = blend(*p, col));
                    }
                    x = to;
                }
                continue;
            }
            for x in c.0..c.2 {
                let out = cover(x, y, r, rad, 0.0);
                if out <= 0.0 {
                    continue;
                }
                let inn = if thick > 0.0 && bc >> 24 != 0 { cover(x, y, inner, rad, thick) } else { out };
                let p = &mut s.px[row + x as usize];
                if bc >> 24 != 0 && thick > 0.0 && out > inn {
                    *p = blend(*p, fade(bc, out - inn));
                }
                let b = shade(x, y);
                if b >> 24 != 0 {
                    *p = blend(*p, fade(b, inn));
                }
            }
        }
    }

    fn text(&mut self, s: &mut Surface, o: &Op, sc: &Scene, clip: R) {
        let l = &sc.tape.looks[o.c as usize];
        let face = text::face(l.font);
        let size = l.size * sc.scale;
        let base = at(o.y * sc.scale) - sc.top;
        let mut x = o.x * sc.scale;
        for (a, b, c) in sc.lit {
            if let Some((px, pw)) = sc.tape.part(o, *a, *b) {
                let (up, dn) = (at(face.asc * size), at(face.desc * size));
                fill(s, cut((at(px * sc.scale - 0.5), base - up, at((px + pw) * sc.scale + 0.5), base + dn), clip), premul(*c));
            }
        }
        if l.color != self.curve.0 {
            self.curve = (l.color, curve(l.color));
        }
        let alpha = l.color >> 24;
        let ls = l.ls * sc.scale;
        for c in sc.tape.text_of(o).chars() {
            let g = face.g(c);
            if g.gid == u16::MAX {
                continue;
            }
            let adv = face.adv(g, size) + ls;
            if x < clip.2 as f32 + size && x + adv > clip.0 as f32 - size && c != ' ' {
                let q = (x * 4.0).round();
                let sub = (q as i32).rem_euclid(4) as u32;
                let gx = (q as i32).div_euclid(4);
                let gl = self.glyphs.get(l.font, g.gid, size, sub);
                self.glyph(s, gl, gx, base, l.color, alpha, sc.lcd, clip);
            }
            x += adv;
        }
        if l.deco != 0 {
            let th = at(face.thick * size).max(1);
            let (x0, x1) = (at(o.x * sc.scale), at((o.x + o.w) * sc.scale));
            for (bit, y) in [(1, base + at(face.under * size).max(1)), (2, base - at(face.strike * size)), (4, base - at(face.asc * size))] {
                if l.deco & bit != 0 {
                    fill(s, cut((x0, y, x1, y + th), clip), premul(l.deco_color));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph(&self, s: &mut Surface, g: Glyph, x: i32, y: i32, color: u32, alpha: u32, lcd: bool, clip: R) {
        let r: R = (x + g.x as i32, y + g.y as i32, x + g.x as i32 + g.w as i32, y + g.y as i32 + g.h as i32);
        let c = cut(r, clip);
        if c.0 >= c.2 || c.1 >= c.3 {
            return;
        }
        let w = g.w as usize;
        let (cr, cg, cb) = ((color >> 16 & 255) as i32, (color >> 8 & 255) as i32, (color & 255) as i32);
        for yy in c.1..c.3 {
            let from = (yy - r.1) as usize * w + (c.0 - r.0) as usize;
            let n = (c.2 - c.0) as usize;
            let row = yy as usize * s.w + c.0 as usize;
            let dst = &mut s.px[row..row + n];
            if g.own {
                let src = &self.glyphs.own[g.at as usize + from..][..n];
                dst.iter_mut().zip(src).for_each(|(d, p)| *d = blend(*d, *p));
                continue;
            }
            let src = &self.glyphs.ink[g.at as usize + from * 3..][..n * 3];
            for (d, p) in dst.iter_mut().zip(src.chunks_exact(3)) {
                if p[0] | p[1] | p[2] == 0 {
                    continue;
                }
                let (mut a, mut b, mut e) = (self.curve.1[p[0] as usize] as i32, self.curve.1[p[1] as usize] as i32, self.curve.1[p[2] as usize] as i32);
                if !lcd {
                    a = (a + b + e) / 3;
                    (b, e) = (a, a);
                }
                if alpha != 255 {
                    let k = alpha as i32;
                    (a, b, e) = (a * k / 255, b * k / 255, e * k / 255);
                }
                let mix = |d: i32, c: i32, a: i32| (d + ((c - d) * a * 257 + 32768 >> 16)) as u32;
                *d = 0xFF00_0000 | mix((*d >> 16 & 255) as i32, cr, a) << 16 | mix((*d >> 8 & 255) as i32, cg, b) << 8 | mix((*d & 255) as i32, cb, e);
            }
        }
    }

    fn pic(&mut self, s: &mut Surface, o: &Op, sc: &Scene, clip: R) {
        let p = &sc.tape.pics[o.a as usize];
        let (x, y, w, h) = pic_place(o, p, (sc.nat)(o.a), sc.scale);
        let want = ((w.round() as u32).max(1), (h.round() as u32).max(1));
        let Some(b) = (sc.pics)(o.a, want) else { return };
        let e = |v: f32| at(v * sc.scale);
        let area = cut((e(o.x), e(o.y) - sc.top, e(o.x + o.w), e(o.y + o.h) - sc.top), clip);
        let (x, y) = (at(x), at(y) - sc.top);
        let (bw, bh) = (b.w as i32, b.h as i32);
        let repeat = matches!(p.fill, Fill::Tile { repeat: true, .. });
        let tint = p.tint.map(premul);
        let faint = (o.c != 0).then(|| (255 - o.c.min(255)) as f32 / 255.0);
        for yy in area.1..area.3 {
            let mut sy = yy - y;
            if repeat {
                sy = sy.rem_euclid(bh);
            }
            if sy < 0 || sy >= bh {
                continue;
            }
            let src = &b.px[(sy * bw) as usize..((sy + 1) * bw) as usize];
            let row = yy as usize * s.w;
            let (x0, x1) = if repeat { (area.0, area.2) } else { (area.0.max(x), area.2.min(x + bw)) };
            if x0 >= x1 {
                continue;
            }
            if b.solid && !repeat && tint.is_none() && faint.is_none() {
                s.px[row + x0 as usize..row + x1 as usize].copy_from_slice(&src[(x0 - x) as usize..(x1 - x) as usize]);
                continue;
            }
            for xx in x0..x1 {
                let mut p = src[(xx - x).rem_euclid(bw) as usize];
                if let Some(t) = tint {
                    p = fade(t, (p >> 24) as f32 / 255.0);
                }
                if let Some(k) = faint {
                    p = fade(p, k);
                }
                let d = &mut s.px[row + xx as usize];
                *d = blend(*d, p);
            }
        }
    }
}

fn fill(s: &mut Surface, r: R, c: u32) {
    if r.0 >= r.2 || c >> 24 == 0 {
        return;
    }
    for y in r.1..r.3 {
        let row = &mut s.px[y as usize * s.w + r.0 as usize..y as usize * s.w + r.2 as usize];
        if c >> 24 == 255 { row.fill(c) } else { row.iter_mut().for_each(|p| *p = blend(*p, c)) }
    }
}

/// How much of a pixel lies inside a rounded box.
fn cover(x: i32, y: i32, r: R, rad: [f32; 4], less: f32) -> f32 {
    if x < r.0 || x >= r.2 || y < r.1 || y >= r.3 {
        return 0.0;
    }
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (l, t, rt, b) = (r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32);
    let left = px < (l + rt) / 2.0;
    let up = py < (t + b) / 2.0;
    let q = (rad[match (up, left) {
        (true, true) => 0,
        (true, false) => 1,
        (false, false) => 2,
        _ => 3,
    }] - less)
        .max(0.0);
    let dx = if left { l + q - px } else { px - (rt - q) };
    let dy = if up { t + q - py } else { py - (b - q) };
    if dx <= 0.0 || dy <= 0.0 {
        return 1.0;
    }
    (q - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
}

/// Dark text on light gets a little weight, as Windows' own text drawing gives it.
fn curve(c: u32) -> [u8; 256] {
    let l = ((c >> 16 & 255) as f32 * 0.30 + (c >> 8 & 255) as f32 * 0.59 + (c & 255) as f32 * 0.11) / 255.0;
    let k = 0.9 * (3.0 - 4.0 * l).clamp(0.0, 1.0) + 0.1;
    std::array::from_fn(|i| {
        let a = i as f32 / 255.0;
        (a * (k + 1.0) / (a * k + 1.0) * 255.0 + 0.5) as u8
    })
}

/// Writes a PNG file.
pub fn png(s: &Surface) -> Vec<u8> {
    write_png(s.w, s.h, 2, s.px.iter().map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]))
}

/// The same for a picture one can partly see through.
pub fn png_of(b: &crate::image::Bitmap) -> Vec<u8> {
    write_png(b.w, b.h, 6, b.px.iter().map(|p| {
        let a = p >> 24;
        // The colours come multiplied by alpha, and a PNG wants them plain.
        let c = |s: u32| ((p >> s & 255) * 255 / a.max(1)).min(255) as u8;
        [c(16), c(8), c(0), a as u8]
    }))
}

fn write_png<const N: usize>(w: usize, h: usize, kind: u8, px: impl Iterator<Item = [u8; N]>) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::with_capacity((w * N + 1) * h);
    for (i, p) in px.enumerate() {
        if i % w.max(1) == 0 {
            raw.push(0);
        }
        raw.extend_from_slice(&p);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = z.write_all(&raw);
    let z = z.finish().unwrap_or_default();
    let mut o = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    let mut part = |kind: &[u8], body: &[u8]| {
        o.extend((body.len() as u32).to_be_bytes());
        let mut c = flate2::Crc::new();
        c.update(kind);
        c.update(body);
        o.extend_from_slice(kind);
        o.extend_from_slice(body);
        o.extend(c.sum().to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, kind, 0, 0, 0]);
    part(b"IHDR", &head);
    part(b"IDAT", &z);
    part(b"IEND", &[]);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_equal_the_whole() {
        // Scrolling reprints only a strip: it must match a full print to the pixel.
        let (t, _) = crate::layout::tests::make("<p style='background:#eee;border:1px solid red;border-radius:9px'>Some <a href=x>text</a> to print 😀</p>".repeat(20).as_str(), 200.0);
        let none = |_: u32, _: (u32, u32)| None;
        let nat = |_: u32| None;
        let sc = |top| Scene { tape: &t, scale: 1.5, top, lit: &[], lcd: true, pics: &none, nat: &nat };
        let mut p = Printer::default();
        let mut a = Surface::default();
        a.resize(300, 200);
        p.print(&mut a, &sc(0), 0, 200);
        a.scroll(37);
        p.print(&mut a, &sc(37), 163, 200);
        a.scroll(-11);
        p.print(&mut a, &sc(26), 0, 11);
        let mut b = Surface::default();
        b.resize(300, 200);
        p.print(&mut b, &sc(26), 0, 200);
        assert!(a.px == b.px);
        assert!(b.px.iter().any(|p| *p != t.bg));
        assert_eq!(png(&b)[..4], [0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn mixing() {
        assert_eq!(blend(0xFFFF_FFFF, premul(0x8000_0000)) & 0xFF, 0x7F);
        assert_eq!(blend(0xFF12_3456, 0xFFAB_CDEF), 0xFFAB_CDEF);
        assert_eq!(cover(0, 0, (0, 0, 20, 20), [10.0; 4], 0.0), 0.0);
        assert!(cover(10, 0, (0, 0, 20, 20), [10.0; 4], 0.0) > 0.98);
    }
}
