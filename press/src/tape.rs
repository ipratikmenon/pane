//! What is left of a page once it is made: a flat list of things to print, in order. No elements,
//! no styles, no scripts. Everything the reader can do works from this list.

use crate::text::{self, FontId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// `a` = number in `decos`.
    Box,
    /// `a` = start in `text`, `b` = bytes, `c` = number in `looks`; `y` is the baseline, `h` the size.
    Text,
    /// `a` = number in `pics`.
    Pic,
}

/// One thing to print, 36 bytes.
#[derive(Clone, Copy, Debug)]
pub struct Op {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub a: u32,
    pub b: u32,
    pub c: u16,
    pub link: u16,
    /// Number in `clips`, 0 = none.
    pub clip: u16,
    /// Later layers print over earlier ones.
    pub layer: i8,
    pub kind: Kind,
}

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub color: u32,
    pub size: f32,
    pub ls: f32,
    pub font: FontId,
    /// Lines: 1 under, 2 through, 4 over.
    pub deco: u8,
    pub deco_color: u32,
}

/// A box: background, borders, corners.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Deco {
    pub bg: u32,
    pub bg2: u32,
    /// Runs to the right instead of down.
    pub across: bool,
    pub grad: bool,
    pub bw: [f32; 4],
    pub bc: [u32; 4],
    pub radius: [f32; 4],
    pub dashed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// Stretched over the box.
    Fill,
    Contain,
    Cover,
    /// A background: own size or this one, at this place in the box.
    Tile { w: f32, h: f32, x: f32, y: f32, pct: u8, repeat: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pic {
    pub src: Src,
    pub fill: Fill,
    /// Only the shape is used, in this colour.
    pub tint: Option<u32>,
    /// The layout waits for its size.
    pub unsized_: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Src {
    Url(String),
    /// A drawing inside the page.
    Svg(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Go(String),
    /// Opens or closes a `<details>`: its number in the page.
    Toggle(u32),
    /// Needs a script or a keyboard: the other engine has to take over.
    More(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Clip {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub up: u16,
}

/// Height of a band: the unit in which the visible part is looked up.
const BAND: f32 = 256.0;

#[derive(Default)]
pub struct Tape {
    pub w: f32,
    pub h: f32,
    pub bg: u32,
    pub ops: Vec<Op>,
    pub text: String,
    pub looks: Vec<Look>,
    pub decos: Vec<Deco>,
    pub pics: Vec<Pic>,
    pub links: Vec<Link>,
    pub clips: Vec<Clip>,
    /// Places a `#name` can jump to.
    pub marks: Vec<(String, f32)>,
    pub title: String,
    pub icon: Option<String>,
    bands: Vec<u32>,
    band_ops: Vec<u32>,
}

/// The vertical reach of an op.
fn reach(o: &Op) -> (f32, f32) {
    match o.kind {
        Kind::Text => (o.y - o.h * 1.3, o.y + o.h * 0.6),
        _ => (o.y, o.y + o.h),
    }
}

impl Tape {
    /// Orders the layers, joins nested clips and builds the index. Nothing moves after this.
    pub fn finish(&mut self) {
        self.ops.retain(|o| o.a != u32::MAX);
        self.ops.sort_by_key(|o| o.layer);
        for i in 1..self.clips.len() {
            // Outer ones may come later in the list, so walk all the way up.
            let mut c = self.clips[i];
            let mut up = c.up;
            for _ in 0..64 {
                if up == 0 {
                    break;
                }
                let u = self.clips[up as usize];
                c.x0 = c.x0.max(u.x0);
                c.y0 = c.y0.max(u.y0);
                c.x1 = c.x1.min(u.x1);
                c.y1 = c.y1.min(u.y1);
                up = u.up;
            }
            self.clips[i] = Clip { up: c.up, ..c };
        }
        let clips = &self.clips;
        self.ops.retain(|o| {
            let c = if o.clip == 0 { return true } else { &clips[o.clip as usize] };
            let (t, b) = reach(o);
            o.x < c.x1 && o.x + o.w > c.x0 && t < c.y1 && b > c.y0
        });
        let n = (self.h / BAND).max(0.0) as usize + 1;
        let span = |o: &Op| {
            let (t, b) = reach(o);
            ((t / BAND).max(0.0) as usize, (b / BAND).max(0.0) as usize)
        };
        let mut count = vec![0u32; n + 1];
        for o in &self.ops {
            let (s, e) = span(o);
            for k in s..=e.min(n - 1) {
                count[k + 1] += 1;
            }
        }
        for k in 0..n {
            count[k + 1] += count[k];
        }
        let mut at = count.clone();
        let mut list = vec![0u32; count[n] as usize];
        for (i, o) in self.ops.iter().enumerate() {
            let (s, e) = span(o);
            for k in s..=e.min(n - 1) {
                list[at[k] as usize] = i as u32;
                at[k] += 1;
            }
        }
        self.bands = count;
        self.band_ops = list;
        self.ops.shrink_to_fit();
        self.text.shrink_to_fit();
        self.looks.shrink_to_fit();
        self.decos.shrink_to_fit();
        self.pics.shrink_to_fit();
        self.links.shrink_to_fit();
        self.clips.shrink_to_fit();
    }

    /// The ops that touch these rows, in printing order.
    pub fn within(&self, y0: f32, y1: f32, out: &mut Vec<u32>) {
        out.clear();
        if self.bands.len() < 2 {
            return;
        }
        let n = self.bands.len() - 1;
        let s = ((y0 / BAND).max(0.0) as usize).min(n);
        let e = ((y1 / BAND).max(0.0) as usize).min(n - 1);
        for k in s..=e {
            out.extend_from_slice(&self.band_ops[self.bands[k] as usize..self.bands[k + 1] as usize]);
        }
        out.retain(|i| {
            let (t, b) = reach(&self.ops[*i as usize]);
            t < y1 && b > y0
        });
        if e > s {
            out.sort_unstable();
            out.dedup();
        }
    }

    pub fn text_of(&self, o: &Op) -> &str {
        &self.text[o.a as usize..(o.a + o.b) as usize]
    }

    /// The link at a point.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&Link> {
        let mut v = Vec::new();
        self.within(y - 1.0, y + 1.0, &mut v);
        v.iter().rev().find_map(|i| {
            let o = &self.ops[*i as usize];
            let (t, b) = match o.kind {
                Kind::Text => (o.y - o.h, o.y + o.h * 0.3),
                _ => (o.y, o.y + o.h),
            };
            (o.link != 0 && x >= o.x && x < o.x + o.w && y >= t && y < b).then(|| &self.links[o.link as usize - 1])
        })
    }

    /// The place in `text` nearest to a point.
    pub fn text_at(&self, x: f32, y: f32) -> Option<u32> {
        let mut v = Vec::new();
        self.within(y - 200.0, y + 200.0, &mut v);
        let best = v.iter().map(|i| &self.ops[*i as usize]).filter(|o| o.kind == Kind::Text).min_by(|a, b| {
            let d = |o: &Op| {
                let dy = (o.y - o.h * 0.35 - y).abs().max(o.h * 0.6) - o.h * 0.6;
                let dx = (o.x - x).max(x - o.x - o.w).max(0.0);
                dy * 8.0 + dx
            };
            d(a).total_cmp(&d(b))
        })?;
        let l = &self.looks[best.c as usize];
        let f = text::face(l.font);
        let mut at = best.x;
        for (i, c) in self.text_of(best).char_indices() {
            let w = f.width(c.encode_utf8(&mut [0; 4]), l.size, l.ls);
            if x < at + w / 2.0 {
                return Some(best.a + i as u32);
            }
            at += w;
        }
        Some(best.a + best.b)
    }

    /// The parts of `[from, to)` inside an op: left edge and width.
    pub fn part(&self, o: &Op, from: u32, to: u32) -> Option<(f32, f32)> {
        if o.kind != Kind::Text || from >= o.a + o.b || to <= o.a {
            return None;
        }
        let l = &self.looks[o.c as usize];
        let f = text::face(l.font);
        let t = self.text_of(o);
        let mut s = from.saturating_sub(o.a) as usize;
        let mut e = ((to - o.a) as usize).min(t.len());
        while !t.is_char_boundary(s) {
            s -= 1;
        }
        while !t.is_char_boundary(e) {
            e += 1;
        }
        Some((o.x + f.width(&t[..s], l.size, l.ls), f.width(&t[s..e], l.size, l.ls)))
    }

    /// Every place a text occurs, without regard to capitals, in page order.
    pub fn find(&self, what: &str) -> Vec<(u32, u32)> {
        let what = what.to_lowercase();
        if what.is_empty() {
            return Vec::new();
        }
        // Lowercasing may change lengths, so compare character by character.
        let first = what.chars().next().unwrap();
        let mut v = Vec::new();
        for (i, c) in self.text.char_indices() {
            if c != first && !c.to_lowercase().eq([first]) {
                continue;
            }
            let mut want = what.chars();
            let mut end = i;
            let mut ok = false;
            let mut left = want.next();
            for c in self.text[i..].chars() {
                let mut same = true;
                for l in c.to_lowercase() {
                    same &= left == Some(l) || (l == '\n' && left == Some(' '));
                    left = want.next();
                }
                if !same {
                    break;
                }
                end += c.len_utf8();
                if left.is_none() {
                    ok = true;
                    break;
                }
            }
            if ok {
                v.push((i as u32, end as u32));
            }
        }
        v
    }

    /// Bytes this page holds.
    pub fn size(&self) -> usize {
        use std::mem::size_of;
        self.ops.capacity() * size_of::<Op>()
            + self.text.capacity()
            + self.looks.capacity() * size_of::<Look>()
            + self.decos.capacity() * size_of::<Deco>()
            + self.pics.capacity() * size_of::<Pic>()
            + self.pics.iter().map(|p| match &p.src { Src::Url(s) | Src::Svg(s) => s.capacity() }).sum::<usize>()
            + self.links.capacity() * size_of::<Link>()
            + self.links.iter().map(|l| if let Link::Go(s) = l { s.capacity() } else { 0 }).sum::<usize>()
            + self.clips.capacity() * size_of::<Clip>()
            + (self.bands.capacity() + self.band_ops.capacity()) * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &mut Tape, s: &str, x: f32, y: f32) {
        let a = t.text.len() as u32;
        t.text.push_str(s);
        t.ops.push(Op { x, y, w: 100.0, h: 16.0, a, b: s.len() as u32, c: 0, link: 0, clip: 0, layer: 0, kind: Kind::Text });
    }

    #[test]
    fn bands_and_find() {
        let mut t = Tape { h: 5000.0, ..Default::default() };
        t.looks.push(Look { color: 0, size: 16.0, ls: 0.0, font: 0, deco: 0, deco_color: 0 });
        t.clips.push(Clip { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0, up: 0 });
        for i in 0..100 {
            text(&mut t, &format!("Line {i}\n"), 0.0, 20.0 + i as f32 * 50.0);
        }
        t.finish();
        let mut v = Vec::new();
        t.within(1000.0, 1090.0, &mut v);
        assert_eq!(v, [20, 21]);
        t.within(0.0, 5000.0, &mut v);
        assert_eq!(v.len(), 100);
        assert_eq!(t.find("LINE 9").len(), 11);
        assert_eq!(t.find("4 line 5").len(), 2);
        assert_eq!(t.text_at(-5.0, 1015.0), Some(t.ops[20].a));
    }
}
