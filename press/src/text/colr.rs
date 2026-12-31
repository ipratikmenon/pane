//! Emoji that a font describes as drawings: shapes, gradients and layers.

use resvg::tiny_skia::{BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, SweepGradient, Transform};
use skrifa::color::{Brush, ColorPainter, ColorStop, CompositeMode, Extend};
use skrifa::instance::Size;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::types::BoundingBox;
use skrifa::{GlyphId, MetadataProvider};

use super::{Face, R};

struct Painter<'a> {
    f: &'a Face,
    /// Of the letters, for what has no colour of its own.
    colors: Vec<Color>,
    at: Vec<Transform>,
    clips: Vec<Option<Mask>>,
    layers: Vec<Pixmap>,
}

#[derive(Default)]
struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

impl Painter<'_> {
    fn now(&self) -> Transform {
        self.at.last().copied().unwrap_or_default()
    }

    fn color(&self, i: u16, alpha: f32) -> Color {
        let mut c = self.colors.get(i as usize).copied().unwrap_or(Color::BLACK);
        c.apply_opacity(alpha.clamp(0.0, 1.0));
        c
    }

    fn clip(&mut self, p: Option<Path>) {
        let (Some(top), at) = (self.layers.last(), self.now()) else { return };
        let old = self.clips.last().cloned().flatten();
        let m = match (p, old) {
            (Some(p), Some(mut m)) => {
                m.intersect_path(&p, FillRule::Winding, true, at);
                Some(m)
            }
            (p, _) => Mask::new(top.width(), top.height()).map(|mut m| {
                if let Some(p) = p {
                    m.fill_path(&p, FillRule::Winding, true, at);
                }
                m
            }),
        };
        self.clips.push(m);
    }

    fn stops(&self, s: &[ColorStop]) -> Vec<GradientStop> {
        s.iter().map(|s| GradientStop::new(s.offset, self.color(s.palette_index, s.alpha))).collect()
    }
}

fn spread(e: Extend) -> SpreadMode {
    match e {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    }
}

impl ColorPainter for Painter<'_> {
    fn push_transform(&mut self, t: skrifa::color::Transform) {
        let new = self.now().pre_concat(Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy));
        self.at.push(new);
    }

    fn pop_transform(&mut self) {
        self.at.pop();
    }

    fn push_clip_glyph(&mut self, g: GlyphId) {
        let mut pen = Pen::default();
        let ok = self.f.face.font.outline_glyphs().get(g).is_some_and(|o| o.draw(DrawSettings::unhinted(Size::unscaled(), &self.f.face.at), &mut pen).is_ok());
        self.clip(if ok { pen.0.finish() } else { None });
    }

    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        self.clip(Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max).map(PathBuilder::from_rect));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, b: Brush<'_>) {
        let at = self.now();
        let p = |p: skrifa::raw::types::Point<f32>| Point::from_xy(p.x, p.y);
        let shader = match b {
            Brush::Solid { palette_index, alpha } => Some(Shader::SolidColor(self.color(palette_index, alpha))),
            Brush::LinearGradient { p0, p1, color_stops, extend } => LinearGradient::new(p(p0), p(p1), self.stops(color_stops), spread(extend), at),
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => RadialGradient::new(p(c0), r0.max(0.0), p(c1), r1.max(0.0), self.stops(color_stops), spread(extend), at),
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => SweepGradient::new(p(c0), start_angle, end_angle, self.stops(color_stops), spread(extend), at),
        };
        let (Some(shader), Some(to)) = (shader, self.layers.last_mut()) else { return };
        let Some(all) = Rect::from_xywh(0.0, 0.0, to.width() as f32, to.height() as f32) else { return };
        let paint = Paint { shader, anti_alias: false, ..Default::default() };
        to.fill_rect(all, &paint, Transform::identity(), self.clips.last().and_then(|c| c.as_ref()));
    }

    fn push_layer(&mut self, _: CompositeMode) {
        // As many as an emoji needs; more is a broken font.
        if let Some(l) = self.layers.last().filter(|_| self.layers.len() < 32).and_then(|l| Pixmap::new(l.width(), l.height())) {
            self.layers.push(l);
        }
    }

    fn pop_layer_with_mode(&mut self, m: CompositeMode) {
        if self.layers.len() < 2 {
            return;
        }
        let Some(l) = self.layers.pop() else { return };
        let blend_mode = match m {
            CompositeMode::Clear => BlendMode::Clear,
            CompositeMode::Src => BlendMode::Source,
            CompositeMode::Dest => BlendMode::Destination,
            CompositeMode::DestOver => BlendMode::DestinationOver,
            CompositeMode::SrcIn => BlendMode::SourceIn,
            CompositeMode::DestIn => BlendMode::DestinationIn,
            CompositeMode::SrcOut => BlendMode::SourceOut,
            CompositeMode::DestOut => BlendMode::DestinationOut,
            CompositeMode::SrcAtop => BlendMode::SourceAtop,
            CompositeMode::DestAtop => BlendMode::DestinationAtop,
            CompositeMode::Xor => BlendMode::Xor,
            CompositeMode::Plus => BlendMode::Plus,
            CompositeMode::Screen => BlendMode::Screen,
            CompositeMode::Overlay => BlendMode::Overlay,
            CompositeMode::Darken => BlendMode::Darken,
            CompositeMode::Lighten => BlendMode::Lighten,
            CompositeMode::ColorDodge => BlendMode::ColorDodge,
            CompositeMode::ColorBurn => BlendMode::ColorBurn,
            CompositeMode::HardLight => BlendMode::HardLight,
            CompositeMode::SoftLight => BlendMode::SoftLight,
            CompositeMode::Difference => BlendMode::Difference,
            CompositeMode::Exclusion => BlendMode::Exclusion,
            CompositeMode::Multiply => BlendMode::Multiply,
            _ => BlendMode::SourceOver,
        };
        let paint = PixmapPaint { opacity: 1.0, blend_mode, quality: FilterQuality::Nearest };
        if let Some(to) = self.layers.last_mut() {
            to.draw_pixmap(0, 0, l.as_ref(), &paint, Transform::identity(), self.clips.last().and_then(|c| c.as_ref()));
        }
    }
}

pub fn picture(f: &Face, gid: u16, size: f32) -> Option<(R, Vec<u32>)> {
    let font = &f.face.font;
    let g = font.color_glyphs().get(GlyphId::from(gid))?;
    let k = size / f.upem;
    // Without a box of its own a glyph gets all the room of a line.
    let b = g.bounding_box(&f.face.at, Size::new(size)).unwrap_or_else(|| {
        let adv = font.glyph_metrics(Size::new(size), &f.face.at).advance_width(GlyphId::from(gid)).unwrap_or(size);
        BoundingBox { x_min: -0.1 * size, y_min: -f.desc * size - 1.0, x_max: adv + 0.1 * size, y_max: f.asc * size + 1.0 }
    });
    let r: R = (b.x_min.floor() as i32, (-b.y_max).floor() as i32, b.x_max.ceil() as i32, (-b.y_min).ceil() as i32);
    if r.2 <= r.0 || r.3 <= r.1 || r.2 - r.0 > 1000 || r.3 - r.1 > 1000 {
        return None;
    }
    let page = Pixmap::new((r.2 - r.0) as u32, (r.3 - r.1) as u32)?;
    let colors = font.color_palettes().get(0).map(|p| p.colors().iter().map(|c| Color::from_rgba8(c.red, c.green, c.blue, c.alpha)).collect()).unwrap_or_default();
    let at = Transform::from_row(k, 0.0, 0.0, -k, -r.0 as f32, -r.1 as f32);
    let mut p = Painter { f, colors, at: vec![at], clips: Vec::new(), layers: vec![page] };
    g.paint(&f.face.at, &mut p).ok()?;
    let page = p.layers.swap_remove(0);
    Some((r, page.data().chunks_exact(4).map(|c| u32::from_le_bytes([c[2], c[1], c[0], c[3]])).collect()))
}