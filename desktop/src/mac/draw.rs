//! Colours, icons and text, the same as on Windows (`src/ui.rs`) but drawn by AppKit.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::*;
use objc2_foundation::*;

pub struct Palette {
    pub bg: u32,
    pub tab: u32,
    pub tab_line: u32,
    pub line: u32,
    pub field: u32,
    pub hover: u32,
    pub text: u32,
    pub muted: u32,
    pub dim: u32,
    pub accent: u32,
}

pub const DARK: Palette = Palette {
    bg: 0x191919, tab: 0x2a2a2a, tab_line: 0x444444, line: 0x353535, field: 0x252525,
    hover: 0x2f2f2f, text: 0xf0f0f0, muted: 0xa1a1a1, dim: 0x757575, accent: 0xd97757,
};
pub const LIGHT: Palette = Palette {
    bg: 0xfafafa, tab: 0xffffff, tab_line: 0xd0d0d0, line: 0xe2e2e2, field: 0xeeeeee,
    hover: 0xe8e8e8, text: 0x1a1a1a, muted: 0x666666, dim: 0x9a9a9a, accent: 0xc6613f,
};

/// Group colours, soft enough to carry dark text on either theme.
pub const GROUPS: [u32; 8] = [0xd97757, 0x8fb8de, 0x9cc79a, 0xe3c16f, 0xc3a6dc, 0xe39bb0, 0x86c5c0, 0xb5b1a6];
pub const GROUP_NAMES: [&str; 8] = ["Clay", "Blue", "Green", "Yellow", "Purple", "Pink", "Teal", "Grey"];

// Icons on a 20-unit grid: `M`, `L` and `C` with absolute points, `Z` closes. One 1.4-unit round pen draws them all.
pub const PLUS: &str = "M10 3.5L10 16.5M3.5 10L16.5 10";
pub const CROSS: &str = "M5 5L15 15M15 5L5 15";
pub const BACK: &str = "M17 10L3 10M8.5 4.5L3 10L8.5 15.5";
pub const FORWARD: &str = "M3 10L17 10M11.5 4.5L17 10L11.5 15.5";
pub const RELOAD: &str = "M17 3L17 7.5L12.5 7.5M17 7.5C15.8 4.8 13.1 3 10 3C6.1 3 3 6.1 3 10C3 13.9 6.1 17 10 17C13.2 17 15.8 15 16.7 12.2";
pub const ENGINE: &str = "M4 2.5L16 2.5C16.8 2.5 17.5 3.2 17.5 4L17.5 16C17.5 16.8 16.8 17.5 16 17.5L4 17.5C3.2 17.5 2.5 16.8 2.5 16L2.5 4C2.5 3.2 3.2 2.5 4 2.5ZM2.5 10L17.5 10M9 6.3L13.5 6.3M9 13.7L13.5 13.7";
pub const GLOBE: &str = "M10 2C14.4 2 18 5.6 18 10C18 14.4 14.4 18 10 18C5.6 18 2 14.4 2 10C2 5.6 5.6 2 10 2ZM10 2C12 4.2 13 7 13 10C13 13 12 15.8 10 18C8 15.8 7 13 7 10C7 7 8 4.2 10 2ZM2 10L18 10";
pub const DOWN: &str = "M4.5 7.5L10 13L15.5 7.5";
pub const UP: &str = "M4.5 12.5L10 7L15.5 12.5";
pub const RIGHT: &str = "M7.5 4.5L13 10L7.5 15.5";
pub const FIND: &str = "M8.5 2.5C11.8 2.5 14.5 5.2 14.5 8.5C14.5 11.8 11.8 14.5 8.5 14.5C5.2 14.5 2.5 11.8 2.5 8.5C2.5 5.2 5.2 2.5 8.5 2.5ZM13 13L17.5 17.5";
pub const VERTICAL: &str = "M4 3L16 3C16.8 3 17.5 3.7 17.5 4.5L17.5 15.5C17.5 16.3 16.8 17 16 17L4 17C3.2 17 2.5 16.3 2.5 15.5L2.5 4.5C2.5 3.7 3.2 3 4 3ZM7.8 3L7.8 17M4.6 6.2L5.8 6.2M4.6 9L5.8 9M4.6 11.8L5.8 11.8";
pub const ORGANIZE: &str = "M3 5.5L8 5.5M3 10L8 10M3 14.5L8 14.5M12 4L17 4L17 8.5L12 8.5ZM12 11.5L17 11.5L17 16L12 16Z";
pub const SPACES: &str = "M3.5 3.5L8.5 3.5L8.5 8.5L3.5 8.5ZM11.5 3.5L16.5 3.5L16.5 8.5L11.5 8.5ZM3.5 11.5L8.5 11.5L8.5 16.5L3.5 16.5ZM11.5 11.5L16.5 11.5L16.5 16.5L11.5 16.5Z";
pub const PEN: &str = "M3.5 16.5L4.5 12.5L13.5 3.5L16.5 6.5L7.5 15.5ZM11.5 5.5L14.5 8.5";
pub const BIN: &str = "M3.5 5.5L16.5 5.5M7.5 5.5L7.5 3.5L12.5 3.5L12.5 5.5M5 5.5L5.8 16.5L14.2 16.5L15 5.5M8.3 8.5L8.3 13.5M11.7 8.5L11.7 13.5";

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn has(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x && p.x < r.origin.x + r.size.width && p.y >= r.origin.y && p.y < r.origin.y + r.size.height
}

pub fn color(c: u32) -> Retained<NSColor> {
    let f = |s: u32| f64::from((c >> s) & 255) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(f(16), f(8), f(0), 1.0)
}

pub fn font(size: f64, bold: bool) -> Retained<NSFont> {
    // SAFETY: a constant of AppKit.
    NSFont::systemFontOfSize_weight(size, unsafe { if bold { NSFontWeightSemibold } else { NSFontWeightRegular } })
}

pub fn fill(r: NSRect, radius: f64, c: u32) {
    color(c).setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).fill();
}

pub fn outline(r: NSRect, radius: f64, c: u32) {
    color(c).setStroke();
    let r = rect(r.origin.x + 0.5, r.origin.y + 0.5, r.size.width - 1.0, r.size.height - 1.0);
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).stroke();
}

fn attributes(f: &NSFont, c: u32) -> Retained<NSDictionary<NSString, AnyObject>> {
    let p = NSMutableParagraphStyle::new();
    p.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let ink = color(c);
    // SAFETY: constants of AppKit, each with an object of its own kind.
    unsafe { NSDictionary::from_slices(&[NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName], &[f.as_ref() as &AnyObject, ink.as_ref(), p.as_ref()]) }
}

pub fn width(s: &str, f: &NSFont) -> f64 {
    // SAFETY: the attributes are of the right kind.
    unsafe { NSString::from_str(s).sizeWithAttributes(Some(&attributes(f, 0))) }.width.ceil()
}

/// One line of text, in the middle of the height and cut with dots at the end.
pub fn text(s: &str, f: &NSFont, r: NSRect, c: u32) {
    if s.is_empty() || r.size.width < 4.0 {
        return;
    }
    let h = (f.ascender() - f.descender()).ceil();
    let r = rect(r.origin.x, r.origin.y + ((r.size.height - h) / 2.0).round(), r.size.width, h);
    // A page may send a title of any length.
    let s: String = s.chars().take(300).map(|c| if c.is_control() { ' ' } else { c }).collect();
    // SAFETY: the attributes are of the right kind.
    unsafe { NSString::from_str(&s).drawInRect_withAttributes(r, Some(&attributes(f, c))) };
}

pub fn icon(path: &str, x: f64, y: f64, size: f64, c: u32) {
    let k = size / 20.0;
    let p = NSBezierPath::bezierPath();
    for (op, n) in parse(path) {
        let at = |i: usize| NSPoint::new(x + n[i] * k, y + n[i + 1] * k);
        match op {
            'M' => p.moveToPoint(at(0)),
            'L' => p.lineToPoint(at(0)),
            'C' => p.curveToPoint_controlPoint1_controlPoint2(at(4), at(0), at(2)),
            _ => p.closePath(),
        }
    }
    p.setLineWidth(1.4);
    p.setLineCapStyle(NSLineCapStyle::Round);
    p.setLineJoinStyle(NSLineJoinStyle::Round);
    color(c).setStroke();
    p.stroke();
}

/// An icon in the middle of a button.
pub fn middle(path: &str, r: NSRect, size: f64, c: u32) {
    icon(path, r.origin.x + (r.size.width - size) / 2.0, r.origin.y + (r.size.height - size) / 2.0, size, c);
}

pub fn picture(i: &NSImage, r: NSRect, fade: f64) {
    // SAFETY: no hints are given.
    unsafe { i.drawInRect_fromRect_operation_fraction_respectFlipped_hints(r, NSRect::ZERO, NSCompositingOperation::SourceOver, fade, true, None) };
}

/// Three quarters of a circle, turned by so many degrees.
pub fn spinner(x: f64, y: f64, turn: f64, c: u32) {
    let p = NSBezierPath::bezierPath();
    p.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(NSPoint::new(x, y), 6.5, turn, turn + 264.0);
    p.setLineWidth(1.6);
    p.setLineCapStyle(NSLineCapStyle::Round);
    color(c).setStroke();
    p.stroke();
}

/// The picture of a site: its icon, or its first letter on a colour made from its name.
pub fn tile(site: &str, i: Option<&NSImage>, r: NSRect, p: &Palette) {
    if let Some(i) = i {
        return picture(i, rect(r.origin.x + 1.0, r.origin.y + 1.0, r.size.width - 2.0, r.size.height - 2.0), 1.0);
    }
    let Some(c) = site.chars().find(|c| c.is_alphanumeric()) else { return middle(GLOBE, r, r.size.width - 2.0, p.muted) };
    let n = site.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    fill(r, 5.0, GROUPS[n as usize % GROUPS.len()]);
    let s: String = c.to_uppercase().collect();
    let f = font(12.0, true);
    text(&s, &f, rect(r.origin.x + ((r.size.width - width(&s, &f)) / 2.0), r.origin.y, r.size.width, r.size.height), 0x191919);
}

fn parse(path: &str) -> Vec<(char, Vec<f64>)> {
    path.char_indices().filter(|(_, c)| c.is_ascii_uppercase()).map(|(i, c)| {
        let rest = &path[i + 1..];
        let end = rest.find(|c: char| c.is_ascii_uppercase()).unwrap_or(rest.len());
        (c, rest[..end].split_whitespace().filter_map(|n| n.parse().ok()).collect())
    }).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn icons_have_all_their_points() {
        for p in [super::PLUS, super::RELOAD, super::ENGINE, super::GLOBE, super::FIND, super::VERTICAL, super::ORGANIZE, super::SPACES, super::PEN, super::BIN] {
            for (op, n) in super::parse(p) {
                assert_eq!(n.len(), match op { 'M' | 'L' => 2, 'C' => 6, _ => 0 }, "{op} in {p}");
            }
        }
    }
}
