//! Pictures decoded here. A photo is only unpacked at half or a quarter of its size where that is
//! enough, and other pictures row by row where their form allows it, so that a large one never lies
//! in memory whole.

use std::io::Cursor;

use jpeg_decoder::PixelFormat;

use super::Bitmap;

/// More than this for one picture is an attack or a mistake.
const MOST: u64 = 256 << 20;

fn is_jpeg(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8])
}

fn is_png(b: &[u8]) -> bool {
    b.starts_with(&[0x89, b'P', b'N', b'G'])
}

fn other(b: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
    let mut r = image::ImageReader::new(Cursor::new(b)).with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    l.max_alloc = Some(MOST);
    r.limits(l);
    Some(r)
}

pub fn size(b: &[u8]) -> Option<(u32, u32)> {
    let (w, h) = if is_jpeg(b) {
        let mut d = jpeg_decoder::Decoder::new(b);
        d.read_info().ok()?;
        let i = d.info()?;
        (i.width as u32, i.height as u32)
    } else if is_png(b) {
        let r = png::Decoder::new(Cursor::new(b)).read_info().ok()?;
        (r.info().width, r.info().height)
    } else {
        other(b)?.into_dimensions().ok()?
    };
    (w > 0 && h > 0).then_some((w, h))
}

pub fn decode(b: &[u8], w: u32, h: u32) -> Option<Bitmap> {
    if is_jpeg(b) { jpeg(b, w, h) } else if is_png(b) { rows(b, w, h) } else { whole(b, w, h) }
}

fn jpeg(b: &[u8], w: u32, h: u32) -> Option<Bitmap> {
    let mut d = jpeg_decoder::Decoder::new(b);
    d.set_max_decoding_buffer_size(MOST as usize);
    d.read_info().ok()?;
    let i = d.info()?;
    // The decoder is content when one side is large enough; both have to be.
    let k = (w as f32 / i.width.max(1) as f32).max(h as f32 / i.height.max(1) as f32).min(1.0);
    let (sw, sh) = d.scale((i.width as f32 * k).ceil() as u16, (i.height as f32 * k).ceil() as u16).ok()?;
    let v = d.decode().ok()?;
    let mut f = Fit::new(sw as u32, sh as u32, w, h)?;
    let n = i.pixel_format.pixel_bytes();
    for row in v.chunks_exact(n * sw as usize) {
        match i.pixel_format {
            PixelFormat::L8 => f.row(|x| [row[x], row[x], row[x], 255]),
            PixelFormat::L16 => f.row(|x| [row[x * 2 + 1], row[x * 2 + 1], row[x * 2 + 1], 255]),
            PixelFormat::RGB24 => f.row(|x| [row[x * 3], row[x * 3 + 1], row[x * 3 + 2], 255]),
            PixelFormat::CMYK32 => f.row(|x| {
                let p = &row[x * 4..x * 4 + 4];
                let m = |c: u8| ((255 - c as u32) * (255 - p[3] as u32) / 255) as u8;
                [m(p[0]), m(p[1]), m(p[2]), 255]
            }),
        }
    }
    Some(f.done())
}

fn rows(b: &[u8], w: u32, h: u32) -> Option<Bitmap> {
    let mut d = png::Decoder::new_with_limits(Cursor::new(b), png::Limits { bytes: MOST as usize });
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().ok()?;
    let (pw, ph, laced) = (r.info().width, r.info().height, r.info().interlaced);
    let n = r.output_color_type().0.samples();
    let mut f = Fit::new(pw, ph, w, h)?;
    let mut put = |row: &[u8]| {
        if row.len() < n * pw as usize {
            return;
        }
        match n {
            1 => f.row(|x| [row[x], row[x], row[x], 255]),
            2 => f.row(|x| [row[x * 2], row[x * 2], row[x * 2], row[x * 2 + 1]]),
            3 => f.row(|x| [row[x * 3], row[x * 3 + 1], row[x * 3 + 2], 255]),
            _ => f.row(|x| [row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]),
        }
    };
    if laced {
        let len = r.output_buffer_size().filter(|l| *l as u64 <= MOST)?;
        let mut v = vec![0; len];
        r.next_frame(&mut v).ok()?;
        v.chunks_exact(n * pw as usize).for_each(put);
    } else {
        for y in 0..ph {
            match r.next_row() {
                Ok(Some(row)) => put(row.data()),
                // What came before the damage is shown, as long as it is anything.
                _ if y > 0 => break,
                _ => return None,
            }
        }
    }
    Some(f.done())
}

fn whole(b: &[u8], w: u32, h: u32) -> Option<Bitmap> {
    let p = other(b)?.decode().ok()?;
    let (pw, ph) = (p.width(), p.height());
    let mut f = Fit::new(pw, ph, w, h)?;
    let (p, n) = match p {
        image::DynamicImage::ImageRgb8(p) => (p.into_raw(), 3),
        p => (p.into_rgba8().into_raw(), 4),
    };
    for row in p.chunks_exact(n * pw as usize) {
        f.row(|x| [row[x * n], row[x * n + 1], row[x * n + 2], if n == 4 { row[x * 4 + 3] } else { 255 }]);
    }
    Some(f.done())
}

/// For each new pixel along one side: the first old one it is made of, and how much of each.
struct Taps {
    of: Vec<(u32, u32, u32)>,
    k: Vec<f32>,
}

impl Taps {
    fn new(from: u32, to: u32) -> Self {
        let (mut of, mut k) = (Vec::with_capacity(to as usize), Vec::new());
        let r = from as f64 / to as f64;
        for i in 0..to {
            let at = k.len() as u32;
            if from > to {
                // Smaller: what lies under the new pixel, by its share.
                let (a, b) = (i as f64 * r, (i + 1) as f64 * r);
                let (x, y) = (a.floor() as u32, (b.ceil() as u32).min(from));
                k.extend((x..y).map(|j| (((j + 1) as f64).min(b) - (j as f64).max(a)).max(0.0) as f32 / r as f32));
                of.push((x, y - x, at));
            } else {
                // Larger: between the two nearest.
                let c = ((i as f64 + 0.5) * r - 0.5).clamp(0.0, (from - 1) as f64);
                let x = c.floor() as u32;
                let t = (c - x as f64) as f32;
                if t > 0.0 {
                    k.extend([1.0 - t, t]);
                    of.push((x, 2, at));
                } else {
                    k.push(1.0);
                    of.push((x, 1, at));
                }
            }
        }
        Taps { of, k }
    }
}

/// Takes a picture row by row and makes it the size it is shown at.
struct Fit {
    x: Taps,
    y: Taps,
    from: (usize, usize),
    w: usize,
    /// Rows taken so far.
    n: u32,
    line: Vec<[f32; 4]>,
    /// New rows that still wait for old ones, the first of them being row `done`.
    open: std::collections::VecDeque<Vec<[f32; 4]>>,
    done: usize,
    out: Bitmap,
}

impl Fit {
    fn new(fw: u32, fh: u32, w: u32, h: u32) -> Option<Self> {
        if fw == 0 || fh == 0 {
            return None;
        }
        Some(Fit {
            x: Taps::new(fw, w),
            y: Taps::new(fh, h),
            from: (fw as usize, fh as usize),
            w: w as usize,
            n: 0,
            line: Vec::new(),
            open: Default::default(),
            done: 0,
            out: Bitmap { w: w as usize, h: h as usize, px: vec![0; w as usize * h as usize], solid: true },
        })
    }

    fn row(&mut self, px: impl Fn(usize) -> [u8; 4]) {
        let y = self.n;
        self.n += 1;
        if y as usize >= self.from.1 {
            return;
        }
        let whole = |p: [u8; 4]| {
            let a = p[3] as u32;
            let m = |c: u8| if a == 255 { c as u32 } else { (c as u32 * a + 127) / 255 };
            (a, m(p[0]), m(p[1]), m(p[2]))
        };
        if self.from == (self.w, self.out.h) {
            let to = &mut self.out.px[y as usize * self.w..][..self.w];
            for (x, d) in to.iter_mut().enumerate() {
                let (a, r, g, b) = whole(px(x));
                self.out.solid &= a == 255;
                *d = a << 24 | r << 16 | g << 8 | b;
            }
            self.done = y as usize + 1;
            return;
        }
        self.line.clear();
        for (x, n, at) in &self.x.of {
            let mut s = [0f32; 4];
            for i in 0..*n {
                let (a, r, g, b) = whole(px((x + i) as usize));
                let k = self.x.k[(at + i) as usize];
                s[0] += a as f32 * k;
                s[1] += r as f32 * k;
                s[2] += g as f32 * k;
                s[3] += b as f32 * k;
            }
            self.line.push(s);
        }
        let mut i = self.done;
        while let Some((from, n, at)) = self.y.of.get(i).copied().filter(|o| o.0 <= y) {
            if i - self.done == self.open.len() {
                self.open.push_back(vec![[0.0; 4]; self.w]);
            }
            if y < from + n {
                let k = self.y.k[(at + y - from) as usize];
                for (s, p) in self.open[i - self.done].iter_mut().zip(&self.line) {
                    for c in 0..4 {
                        s[c] += p[c] * k;
                    }
                }
            }
            i += 1;
        }
        while self.y.of.get(self.done).is_some_and(|o| o.0 + o.1 <= y + 1) {
            self.close();
        }
    }

    /// The first open row has all it is made of.
    fn close(&mut self) {
        let Some(s) = self.open.pop_front() else { return };
        for (d, p) in self.out.px[self.done * self.w..].iter_mut().zip(&s) {
            let [a, r, g, b] = p.map(|v| (v + 0.5) as u32);
            self.out.solid &= a >= 255;
            *d = a.min(255) << 24 | r.min(255) << 16 | g.min(255) << 8 | b.min(255);
        }
        self.done += 1;
    }

    fn done(mut self) -> Bitmap {
        while !self.open.is_empty() {
            self.close();
        }
        // Rows that never came are left clear.
        self.out.solid &= self.done >= self.out.h;
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        let make = |w: u32, h: u32, to: (u32, u32), c: [u8; 4]| {
            let mut f = Fit::new(w, h, to.0, to.1).unwrap();
            (0..h).for_each(|_| f.row(|_| c));
            f.done()
        };
        for to in [(7, 5), (3, 2), (1, 1), (20, 30), (20, 2), (3, 11)] {
            let b = make(7, 5, to, [200, 100, 50, 255]);
            assert!(b.solid && b.px.len() as u32 == to.0 * to.1 && b.px.iter().all(|p| *p == 0xFFC8_6432), "{to:?} {:x}", b.px[0]);
            let b = make(7, 5, to, [255, 0, 0, 128]);
            assert!(!b.solid && b.px.iter().all(|p| *p == 0x8080_0000), "{to:?} {:x}", b.px[0]);
        }
        // Half black, half white: in the middle it is grey.
        let mut f = Fit::new(4, 1, 1, 1).unwrap();
        f.row(|x| if x < 2 { [0, 0, 0, 255] } else { [255; 4] });
        assert_eq!(f.done().px[0], 0xFF80_8080);
    }

    #[test]
    fn a_png_comes_back() {
        let mut s = crate::paint::Surface::default();
        s.resize(9, 6);
        for (i, p) in s.px.iter_mut().enumerate() {
            *p = 0xFF00_0000 | i as u32 * 7919;
        }
        let b = crate::paint::png(&s);
        assert_eq!(size(&b), Some((9, 6)));
        let d = decode(&b, 9, 6).unwrap();
        assert!(d.solid && d.px == s.px);
        assert!(decode(&b[..40], 9, 6).is_none());
        // The smallest GIF there is.
        let g = b"GIF89a\x02\0\x02\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x02\0\x02\0\0\x02\x02\x84Q\0;";
        assert_eq!(size(g), Some((2, 2)));
        assert!(decode(g, 1, 1).is_some());
    }
}