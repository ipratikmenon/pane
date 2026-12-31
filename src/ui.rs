//! The browser frame: sizes, colours, icons, hit-testing and drawing.
//!
//! Sizes and dark colours are measured from the Claude desktop browser pane, in DIPs. Everything
//! is drawn with Direct2D in software, so the frame loads no GPU driver and no second web engine.

use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Vector2;

use crate::tabmenu::{end_button, places};
use crate::tabs::{Icon, Line};

pub const TABS_H: f32 = 43.0;
/// Tab row, hairline, toolbar, hairline.
pub const FRAME_H: f32 = 81.0;
const CAPTION_W: f32 = 46.0;
const TAB_MAX: f32 = 200.0;
/// Icon, gaps and close button around a tab's title.
const TAB_PAD: f32 = 64.0;

#[derive(Clone, Copy)]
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    Tab(usize),
    Group(usize),
    CloseTab(usize),
    NewTab,
    /// Opens the tab menu.
    Tabs,
    Mini,
    Expand,
    Panel,
    Minimize,
    Maximize,
    Close,
    Back,
    Forward,
    Reload,
    Address,
    Pick,
    Engine,
    More,
    /// A line of the side panel.
    Row(usize),
    /// The delete button at its end.
    Remove(usize),
}

impl Hit {
    /// A number for each button that there is only one of.
    pub fn button(self) -> i32 {
        use Hit::*;
        [NewTab, Mini, Expand, Panel, Minimize, Maximize, Close, Back, Forward, Reload, Address, Pick, Engine, More, Tabs].iter().position(|h| *h == self).map_or(0, |i| i as i32 + 1)
    }
}

/// The side panel, line by line.
pub enum Row {
    /// The site, and a word about it.
    Title(String, String),
    Head(&'static str),
    /// Something to know, with a value at the end.
    Note(String, String),
    Switch(String, bool),
    /// Something to press, with a value at the end.
    Press(String, String),
    /// Something kept, which can be deleted.
    Kept(String, String),
    /// Something that deletes. Bright once it has been pressed and waits for the second press.
    Delete(String, bool),
}

impl Row {
    /// The line as it would be read out.
    pub fn words(&self) -> String {
        match self {
            Row::Head(s) => (*s).into(),
            Row::Switch(s, _) => s.clone(),
            Row::Delete(s, sure) => if *sure { format!("{s}, press again to do it") } else { s.clone() },
            Row::Title(a, b) | Row::Note(a, b) | Row::Press(a, b) | Row::Kept(a, b) => if b.is_empty() { a.clone() } else { format!("{a}, {b}") },
        }
    }

    fn height(&self) -> f32 {
        match self {
            Row::Title(..) => 58.0,
            Row::Head(_) => 42.0,
            Row::Note(..) => 24.0,
            _ => 32.0,
        }
    }
}

pub const PANEL_W: f32 = 300.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rc {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rc {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

pub struct TabItem {
    pub title: String,
    pub icon: Option<ID2D1Bitmap>,
    pub loading: bool,
    pub asleep: bool,
    /// Colour of the tab's group.
    pub group: Option<u32>,
}

/// What the frame shows right now.
pub struct Model {
    pub tabs: Vec<TabItem>,
    /// Name, colour, collapsed.
    pub groups: Vec<(String, u32, bool)>,
    pub active: usize,
    pub address: String,
    pub editing: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub maximized: bool,
    pub mini: bool,
    pub panel: bool,
    pub picking: bool,
    /// The page runs in the reading engine.
    pub reading: bool,
    pub has_page: bool,
    pub hover: Hit,
    pub spin: f32,
}

/// One entry of the tab strip, in order. Tabs of a collapsed group are left out by the caller.
#[derive(Clone, Copy)]
pub enum Entry {
    /// Tab index, width of its title, whether it is in a group.
    Tab(usize, f32, bool),
    /// Group index, width of its name.
    Group(usize, f32),
}

pub struct Layout {
    pub items: Vec<(Hit, Rc)>,
    /// Bottom of the frame above the page.
    pub top: f32,
    /// Width of the vertical tab column; 0 with tabs on top.
    pub side: f32,
    /// Width of the side panel; 0 when it is closed.
    pub panel: f32,
    rows: Vec<Rc>,
}

impl Layout {
    /// Tabs on top, as in the reference.
    pub fn new(width: f32, strip: &[Entry]) -> Self {
        let mut items = Vec::with_capacity(strip.len() * 2 + 14);
        let tools = captions(&mut items, width);
        let room = (tools - 37.0 - 40.0).max(0.0) - 4.0 * strip.len() as f32;
        let want: Vec<f32> = strip
            .iter()
            .map(|e| match e {
                Entry::Tab(_, t, _) => (t + TAB_PAD).min(TAB_MAX),
                Entry::Group(_, t) => (t + 20.0).min(140.0),
            })
            .collect();
        // Too many tabs: long ones give way first, all the way down to an icon.
        let cap = fit(&want, room);
        items.push((Hit::Tabs, Rc::new(5.0, 7.0, 28.0, 28.0)));
        let mut x = 37.0;
        for (e, w) in strip.iter().zip(&want) {
            let w = w.min(cap);
            match *e {
                Entry::Tab(i, ..) => tab(&mut items, i, Rc::new(x, 7.0, w, 28.0)),
                Entry::Group(i, _) => items.push((Hit::Group(i), Rc::new(x, 10.0, w, 22.0))),
            }
            x += w + 4.0;
        }
        items.push((Hit::NewTab, Rc::new(x, 7.0, 28.0, 28.0)));
        toolbar(&mut items, 48.0, width);
        Self { items, top: FRAME_H, side: 0.0, panel: 0.0, rows: Vec::new() }
    }

    /// Tabs down the left. The toolbar moves up beside the window buttons, so the page gains the
    /// height of a row. `scroll` is how far the list is scrolled.
    pub fn vertical(width: f32, height: f32, side: f32, scroll: f32, strip: &[Entry]) -> Self {
        let mut items = Vec::with_capacity(strip.len() * 2 + 14);
        let tools = captions(&mut items, width);
        toolbar(&mut items, 7.0, tools);
        items.push((Hit::Tabs, Rc::new(6.0, TABS_H + 7.0, 28.0, 28.0)));
        items.push((Hit::NewTab, Rc::new(38.0, TABS_H + 7.0, side - 44.0, 28.0)));
        let first = TABS_H + 41.0;
        let mut y = first - scroll;
        for e in strip {
            let shown = y >= first - 0.5 && y + 28.0 <= height;
            match *e {
                Entry::Tab(i, _, grouped) if shown => {
                    let inset = if grouped && side > 80.0 { 12.0 } else { 0.0 };
                    tab(&mut items, i, Rc::new(6.0 + inset, y, side - 12.0 - inset, 28.0));
                }
                Entry::Group(i, _) if shown => {
                    items.push((Hit::Group(i), Rc::new(6.0, y + 3.0, side - 12.0, 22.0)));
                }
                _ => {}
            }
            y += 32.0;
        }
        Self { items, top: TABS_H + 1.0, side, panel: 0.0, rows: Vec::new() }
    }

    /// Opens the side panel on the right, below the frame. `scroll` is how far it is scrolled.
    pub fn open_panel(&mut self, width: f32, height: f32, scroll: f32, rows: &[Row]) {
        self.panel = PANEL_W;
        let (x, mut y) = (width - PANEL_W, self.top + 6.0 - scroll);
        for (i, row) in rows.iter().enumerate() {
            let r = Rc::new(x + 9.0, y, PANEL_W - 17.0, row.height());
            self.rows.push(r);
            y += r.h;
            // What has scrolled under the frame cannot be pressed.
            if r.y < self.top - 1.0 || r.y >= height {
                continue;
            }
            if let Row::Kept(..) = row {
                self.items.push((Hit::Remove(i), Rc::new(r.x + r.w - 28.0, r.y + 4.0, 24.0, 24.0)));
            }
            if matches!(row, Row::Switch(..) | Row::Press(..) | Row::Kept(..) | Row::Delete(..)) {
                self.items.push((Hit::Row(i), r));
            }
        }
    }

    /// How far the side panel can scroll.
    pub fn panel_overflow(top: f32, height: f32, rows: &[Row]) -> f32 {
        (rows.iter().map(Row::height).sum::<f32>() + 18.0 - (height - top)).max(0.0)
    }

    pub fn hit(&self, x: f32, y: f32) -> Hit {
        self.items.iter().find(|(_, r)| r.has(x, y)).map_or(Hit::None, |i| i.0)
    }

    /// The place of a line in the side panel.
    pub fn row(&self, i: usize) -> Option<Rc> {
        self.rows.get(i).copied()
    }

    pub fn rect(&self, h: Hit) -> Option<Rc> {
        self.items.iter().find(|i| i.0 == h).map(|i| i.1)
    }
}

/// Window buttons and the three view buttons; returns the left edge of the latter.
fn captions(items: &mut Vec<(Hit, Rc)>, width: f32) -> f32 {
    let caption = width - 3.0 * CAPTION_W;
    for (i, h) in [Hit::Minimize, Hit::Maximize, Hit::Close].into_iter().enumerate() {
        items.push((h, Rc::new(caption + CAPTION_W * i as f32, 0.0, CAPTION_W, TABS_H - 1.0)));
    }
    let tools = caption - 107.0;
    for (i, h) in [Hit::Mini, Hit::Expand, Hit::Panel].into_iter().enumerate() {
        items.push((h, Rc::new(tools + 32.0 * i as f32, 7.0, 28.0, 28.0)));
    }
    tools
}

fn toolbar(items: &mut Vec<(Hit, Rc)>, y: f32, right: f32) {
    for (i, h) in [Hit::Back, Hit::Forward, Hit::Reload].into_iter().enumerate() {
        items.push((h, Rc::new(9.0 + 32.0 * i as f32, y, 28.0, 28.0)));
    }
    for (i, h) in [Hit::Pick, Hit::Engine, Hit::More].into_iter().enumerate() {
        items.push((h, Rc::new(right - 100.0 + 32.0 * i as f32, y, 28.0, 28.0)));
    }
    items.push((Hit::Address, Rc::new(105.0, y, (right - 209.0).max(0.0), 28.0)));
}

fn tab(items: &mut Vec<(Hit, Rc)>, i: usize, r: Rc) {
    // The close button comes first so it wins over the tab beneath it.
    if r.w >= 60.0 {
        items.push((Hit::CloseTab(i), Rc::new(r.x + r.w - 26.0, r.y + 4.0, 20.0, 20.0)));
    }
    items.push((Hit::Tab(i), r));
}

/// The largest width cap that lets every tab fit in `room`.
fn fit(want: &[f32], room: f32) -> f32 {
    let mut sorted = want.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut left = room.max(0.0);
    for (i, w) in sorted.iter().enumerate() {
        let share = left / (sorted.len() - i) as f32;
        if *w > share {
            return share;
        }
        left -= w;
    }
    f32::MAX
}

const PLUS: &str = "M10 3.5L10 16.5M3.5 10L16.5 10";
const DOWN: &str = "M5 7.5L10 12.5L15 7.5";
const UP: &str = "M5 12.5L10 7.5L15 12.5";
const CROSS: &str = "M5 5L15 15M15 5L5 15";
const LENS: &str = "M8.5 2.5C11.8 2.5 14.5 5.2 14.5 8.5C14.5 11.8 11.8 14.5 8.5 14.5C5.2 14.5 2.5 11.8 2.5 8.5C2.5 5.2 5.2 2.5 8.5 2.5ZM13 13L17.5 17.5";

/// Icons of the tab menu.
fn sign(i: Icon) -> &'static str {
    match i {
        Icon::Vertical => "M4 3L16 3C16.8 3 17.5 3.7 17.5 4.5L17.5 15.5C17.5 16.3 16.8 17 16 17L4 17C3.2 17 2.5 16.3 2.5 15.5L2.5 4.5C2.5 3.7 3.2 3 4 3ZM7.5 3L7.5 17M10.5 6.5L14.5 6.5",
        Icon::Organize => "M7 6L16 6C16.8 6 17.5 6.7 17.5 7.5L17.5 16C17.5 16.8 16.8 17.5 16 17.5L7 17.5C6.2 17.5 5.5 16.8 5.5 16L5.5 7.5C5.5 6.7 6.2 6 7 6ZM2.5 13L2.5 4.5C2.5 3.4 3.4 2.5 4.5 2.5L13.5 2.5M9 11.7L14 11.7",
        Icon::Spaces => "M10 2.5L17.5 6.5L10 10.5L2.5 6.5ZM2.5 10L10 14L17.5 10M2.5 13.5L10 17.5L17.5 13.5",
        Icon::Back => "M12 4.5L6.5 10L12 15.5",
        Icon::Plus => PLUS,
        Icon::Pen => "M3 17L4 13L13.5 3.5L16.5 6.5L7 16Z",
        Icon::Bin => "M3.5 5.5L16.5 5.5M8 5.5L8 3L12 3L12 5.5M5 5.5L5.8 17L14.2 17L15 5.5",
        Icon::None => "",
    }
}

/// Icons on a 20-unit grid: `M`, `L` and `C` with absolute points, `Z` closes. One 1.4-unit round
/// pen draws them all.
fn icon(h: Hit, m: &Model) -> &'static str {
    match h {
        Hit::NewTab => PLUS,
        Hit::Tabs => DOWN,
        Hit::CloseTab(_) => "M5 5L15 15M15 5L5 15",
        Hit::Mini => "M9 15L3.5 15C2.4 15 1.5 14.1 1.5 13L1.5 5.5C1.5 4.4 2.4 3.5 3.5 3.5L15 3.5C16.1 3.5 17 4.4 17 5.5L17 8.5M12 11.5L18.5 11.5L18.5 16.5L12 16.5Z",
        Hit::Expand => "M11.8 8.2L16.5 3.5M12.3 3.5L16.5 3.5L16.5 7.7M8.2 11.8L3.5 16.5M7.7 16.5L3.5 16.5L3.5 12.3",
        Hit::Panel => "M3.5 3.5L16.5 3.5C17.6 3.5 18.5 4.4 18.5 5.5L18.5 14.5C18.5 15.6 17.6 16.5 16.5 16.5L3.5 16.5C2.4 16.5 1.5 15.6 1.5 14.5L1.5 5.5C1.5 4.4 2.4 3.5 3.5 3.5ZM14.8 7L14.8 13",
        Hit::Back => "M17 10L3 10M8.5 4.5L3 10L8.5 15.5",
        Hit::Forward => "M3 10L17 10M11.5 4.5L17 10L11.5 15.5",
        Hit::Reload if m.tabs.get(m.active).is_some_and(|t| t.loading) => "M5 5L15 15M15 5L5 15",
        Hit::Reload => "M17 3L17 7.5L12.5 7.5M17 7.5C15.8 4.8 13.1 3 10 3C6.1 3 3 6.1 3 10C3 13.9 6.1 17 10 17C13.2 17 15.8 15 16.7 12.2",
        Hit::Pick => "M3 3L17 8L10.8 10.8L8 17Z",
        Hit::Engine => "M4 2.5L16 2.5C16.8 2.5 17.5 3.2 17.5 4L17.5 16C17.5 16.8 16.8 17.5 16 17.5L4 17.5C3.2 17.5 2.5 16.8 2.5 16L2.5 4C2.5 3.2 3.2 2.5 4 2.5ZM2.5 10L17.5 10M9 6.3L13.5 6.3M9 13.7L13.5 13.7",
        _ => "",
    }
}

/// Group colours, soft enough to carry dark text on either theme.
pub const GROUPS: [u32; 8] = [
    0xd97757, 0x8fb8de, 0x9cc79a, 0xe3c16f, 0xc3a6dc, 0xe39bb0, 0x86c5c0, 0xb5b1a6,
];

const GLOBE: &str = "M10 2C14.4 2 18 5.6 18 10C18 14.4 14.4 18 10 18C5.6 18 2 14.4 2 10C2 5.6 5.6 2 10 2ZM10 2C12 4.2 13 7 13 10C13 13 12 15.8 10 18C8 15.8 7 13 7 10C7 7 8 4.2 10 2ZM2 10L18 10";

pub struct Painter {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    pub rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    pen: ID2D1StrokeStyle,
    ui: IDWriteTextFormat,
    field: IDWriteTextFormat,
    small: IDWriteTextFormat,
}

impl Painter {
    pub fn new() -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let rt = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                ..Default::default()
            })?;
            let brush = rt.CreateSolidColorBrush(&color(0), None)?;
            let pen = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            let format = |size: f32| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    w!("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""),
                )?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let dots = dw.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(
                    &DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() },
                    &dots,
                )?;
                Ok(f)
            };
            let (ui, field, small) = (format(13.0)?, format(14.0)?, format(11.5)?);
            Ok(Self { d2d, dw, rt, brush, pen, ui, field, small })
        }
    }

    pub fn title_width(&self, s: &str) -> f32 {
        let t: Vec<u16> = s.encode_utf16().take(80).collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if let Ok(l) = self.dw.CreateTextLayout(&t, &self.ui, 1000.0, 20.0) {
                let _ = l.GetMetrics(&mut m);
            }
        }
        m.widthIncludingTrailingWhitespace.ceil()
    }

    /// Draws the frame into the top of the window.
    pub fn frame(&self, dc: HDC, px_w: i32, dpi: f32, p: &Palette, m: &Model, l: &Layout) -> Result<()> {
        unsafe {
            let bounds = RECT { left: 0, top: 0, right: px_w, bottom: (l.top * dpi / 96.0).round() as i32 };
            self.rt.BindDC(dc, &bounds)?;
            self.rt.SetDpi(dpi, dpi);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(p.bg)));
            let width = px_w as f32 * 96.0 / dpi;
            if l.side == 0.0 {
                self.fill(Rc::new(0.0, TABS_H, width, 1.0), 0.0, p.line);
            }
            self.fill(Rc::new(0.0, l.top - 1.0, width, 1.0), 0.0, p.line);
            for (h, r) in l.items.iter().rev().filter(|i| !matches!(i.0, Hit::Row(_) | Hit::Remove(_))) {
                self.item(*h, *r, p, m);
            }
            self.rt.EndDraw(None, None)
        }
    }

    /// Draws the vertical tab column, below the frame.
    pub fn column(&self, dc: HDC, px_h: i32, dpi: f32, p: &Palette, m: &Model, l: &Layout) -> Result<()> {
        let px = |v: f32| (v * dpi / 96.0).round() as i32;
        let bounds = RECT { left: 0, top: px(l.top), right: px(l.side), bottom: px_h };
        unsafe {
            self.rt.BindDC(dc, &bounds)?;
            self.rt.SetDpi(dpi, dpi);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(p.bg)));
            self.rt.SetTransform(&windows_numerics::Matrix3x2::translation(0.0, -l.top));
            self.fill(Rc::new(l.side - 1.0, l.top, 1.0, px_h as f32 * 96.0 / dpi), 0.0, p.line);
            for (h, r) in l.items.iter().rev().filter(|i| i.1.y >= l.top && !matches!(i.0, Hit::Row(_) | Hit::Remove(_))) {
                self.item(*h, *r, p, m);
            }
            self.rt.SetTransform(&windows_numerics::Matrix3x2::identity());
            self.rt.EndDraw(None, None)
        }
    }

    /// Draws the side panel, below the frame.
    pub fn panel(&self, dc: HDC, px: (i32, i32), dpi: f32, p: &Palette, hover: Hit, l: &Layout, rows: &[Row]) -> Result<()> {
        let k = dpi / 96.0;
        let left = px.0 - (l.panel * k).round() as i32;
        let bounds = RECT { left, top: (l.top * k).round() as i32, right: px.0, bottom: px.1 };
        unsafe {
            self.rt.BindDC(dc, &bounds)?;
            self.rt.SetDpi(dpi, dpi);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(p.bg)));
            self.rt.SetTransform(&windows_numerics::Matrix3x2::translation(-(left as f32) / k, -l.top));
            self.fill(Rc::new(left as f32 / k, l.top, 1.0, px.1 as f32 / k), 0.0, p.line);
            for (i, (row, r)) in rows.iter().zip(&l.rows).enumerate() {
                self.row(row, *r, p, hover == Hit::Row(i), hover == Hit::Remove(i));
            }
            self.rt.SetTransform(&windows_numerics::Matrix3x2::identity());
            self.rt.EndDraw(None, None)
        }
    }

    /// Draws the tab menu into its own window. `hot` is the line under the mouse and whether it is over the
    /// button at its end, `at` the line that the arrow keys stand on.
    pub fn tab_menu(&self, dc: HDC, px: (i32, i32), dpi: f32, p: &Palette, lines: &[Line], scroll: f32, hot: Option<(usize, bool)>, at: Option<usize>, icon: &dyn Fn(&str) -> Option<ID2D1Bitmap>) -> Result<()> {
        let l = places(lines, scroll);
        unsafe {
            self.rt.BindDC(dc, &RECT { left: 0, top: 0, right: px.0, bottom: px.1 })?;
            self.rt.SetDpi(dpi, dpi);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(p.bg)));
            let high = px.1 as f32 * 96.0 / dpi;
            for i in (l.stay..lines.len()).chain(0..l.stay) {
                if i == 0 && l.stay > 0 {
                    // The lines that stay lie over those that scroll.
                    self.fill(Rc::new(0.0, 0.0, px.0 as f32, l.fixed), 0.0, p.bg);
                }
                let r = l.rows[i];
                if r.y < high && r.y + r.h > 0.0 {
                    let (over, end) = hot.filter(|h| h.0 == i).map_or((false, false), |h| (true, h.1));
                    self.menu_line(&lines[i], r, p, over, end, at == Some(i), icon);
                }
            }
            self.rt.EndDraw(None, None)
        }
    }

    unsafe fn menu_line(&self, line: &Line, r: Rc, p: &Palette, hot: bool, end: bool, at: bool, icon: &dyn Fn(&str) -> Option<ID2D1Bitmap>) {
        if hot || at {
            self.fill(r, 7.0, p.hover);
        }
        if at {
            self.outline(r, 7.0, p.accent);
        }
        match line {
            Line::Do { icon, text, on, .. } => {
                self.icon(sign(*icon), r.x + 11.0, r.y + (r.h - 18.0) / 2.0, 18.0, if *on { p.text } else { p.dim });
                self.text(text, &self.field, Rc::new(r.x + 42.0, r.y, r.w - 50.0, r.h), if *on { p.text } else { p.dim });
            }
            Line::Rule => self.fill(Rc::new(r.x + 4.0, r.y + 8.0, r.w - 8.0, 1.0), 0.0, p.line),
            Line::Search => {
                let b = Rc::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 6.0);
                self.fill(b, 7.0, p.field);
                self.outline(b, 7.0, p.accent);
                self.icon(LENS, r.x + 11.0, r.y + 10.5, 17.0, p.muted);
                self.text("Ctrl+Shift+A", &self.ui, Rc::new(r.x + r.w - 88.0, b.y, 80.0, b.h), p.muted);
            }
            Line::Head { text, open, .. } => {
                self.text(text, &self.ui, Rc::new(r.x + 11.0, r.y, r.w - 50.0, r.h), p.text);
                self.icon(if *open { UP } else { DOWN }, r.x + r.w - 27.0, r.y + (r.h - 14.0) / 2.0, 14.0, p.text);
            }
            Line::Page { title, site, below, extra, chosen, .. } => {
                let tile = Rc::new(r.x + 7.0, r.y + 5.0, 30.0, 30.0);
                match icon(site) {
                    Some(b) => {
                        self.fill(tile, 7.0, p.field);
                        self.rt.DrawBitmap(&b, Some(&Rc::new(tile.x + 7.0, tile.y + 7.0, 16.0, 16.0).d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                    }
                    None => match site.chars().next() {
                        Some(c) => {
                            let tint = GROUPS[site.bytes().map(usize::from).sum::<usize>() % 8];
                            self.fill(tile, 7.0, tint);
                            let c = c.to_uppercase().to_string();
                            let w = self.title_width(&c);
                            self.text(&c, &self.ui, Rc::new(tile.x + (30.0 - w) / 2.0, tile.y, w + 2.0, 30.0), 0x191919);
                        }
                        None => {
                            self.fill(tile, 7.0, p.field);
                            self.icon(GLOBE, tile.x + 6.0, tile.y + 6.0, 18.0, p.muted);
                        }
                    },
                }
                let w = r.w - 54.0 - if extra.is_some() { 32.0 } else { 0.0 };
                self.text(title, &self.ui, Rc::new(r.x + 47.0, r.y + 3.0, w, 18.0), if *chosen { p.accent } else { p.text });
                self.text(below, &self.small, Rc::new(r.x + 47.0, r.y + 20.0, w, 16.0), p.muted);
                if extra.is_some() && (hot || at) {
                    let b = end_button(&r);
                    if end {
                        self.fill(b, 6.0, p.tab_line);
                    }
                    self.icon(CROSS, b.x + 4.0, b.y + 4.0, 16.0, p.text);
                }
            }
            Line::Note(s) => self.text(s, &self.ui, Rc::new(r.x + 11.0, r.y, r.w - 20.0, r.h), p.muted),
        }
    }

    unsafe fn row(&self, row: &Row, r: Rc, p: &Palette, hot: bool, remove: bool) {
        let (x, w) = (r.x + 10.0, r.w - 20.0);
        let line = Rc::new(x, r.y, w, r.h);
        if hot {
            self.fill(r, 6.0, p.hover);
        }
        // A name on the left and its value on the right; the name gives way.
        let pair = |a: &str, b: &str, w: f32, ink: u32| {
            let v = if b.is_empty() { 0.0 } else { self.title_width(b).min(w * 0.6) + 1.0 };
            self.text(a, &self.ui, Rc::new(x, r.y, w - v - if v > 0.0 { 10.0 } else { 0.0 }, r.h), ink);
            self.text(b, &self.ui, Rc::new(x + w - v, r.y, v, r.h), p.muted);
        };
        match row {
            Row::Title(a, b) => {
                self.text(a, &self.field, Rc::new(x, r.y + 8.0, w, 22.0), p.text);
                self.text(b, &self.ui, Rc::new(x, r.y + 29.0, w, 20.0), p.muted);
            }
            Row::Head(a) => {
                self.fill(Rc::new(r.x, r.y + 8.0, r.w, 1.0), 0.0, p.line);
                self.text(a, &self.ui, Rc::new(x, r.y + 14.0, w, 24.0), p.muted);
            }
            Row::Note(a, b) => pair(a, b, w, p.muted),
            Row::Press(a, b) => pair(a, b, w, p.text),
            Row::Kept(a, b) => {
                pair(a, b, w - 26.0, p.text);
                self.icon("M5 5L15 15M15 5L5 15", r.x + r.w - 24.0, r.y + 8.0, 16.0, if remove { p.text } else { p.dim });
            }
            Row::Delete(a, sure) => self.text(a, &self.ui, line, if *sure { p.accent } else { p.text }),
            Row::Switch(a, on) => {
                self.text(a, &self.ui, Rc::new(x, r.y, w - 42.0, r.h), p.text);
                let s = Rc::new(x + w - 30.0, r.y + 8.0, 30.0, 16.0);
                self.fill(s, 8.0, if *on { p.accent } else { p.tab_line });
                self.fill(Rc::new(if *on { s.x + 16.0 } else { s.x + 2.0 }, s.y + 2.0, 12.0, 12.0), 6.0, 0xffffff);
            }
        }
    }

    unsafe fn item(&self, h: Hit, r: Rc, p: &Palette, m: &Model) {
        let hot = m.hover == h;
        match h {
            Hit::Tab(i) => self.tab(i, r, p, m),
            Hit::Group(i) => {
                let (name, tint, _) = &m.groups[i];
                self.fill(r, 6.0, *tint);
                self.text(name, &self.ui, Rc::new(r.x + 10.0, r.y, r.w - 20.0, r.h), 0x191919);
            }
            Hit::Address => {
                self.fill(r, 7.0, p.field);
                if m.editing {
                    self.outline(r, 7.0, p.tab_line);
                } else if m.address.is_empty() {
                    self.text("Type a URL", &self.field, Rc::new(r.x + 10.0, r.y, r.w - 20.0, r.h), p.muted);
                } else {
                    self.text(&m.address, &self.field, Rc::new(r.x + 10.0, r.y, r.w - 20.0, r.h), p.text);
                }
            }
            Hit::Minimize | Hit::Maximize | Hit::Close => {
                let ink = if hot && h == Hit::Close { 0xffffff } else { p.text };
                if hot {
                    self.fill(r, 0.0, if h == Hit::Close { 0xc42b1c } else { p.hover });
                }
                let (x, y) = ((r.x + r.w / 2.0).floor() - 4.5, 16.5);
                let line = |a: (f32, f32), b: (f32, f32)| self.line(x + a.0, y + a.1, x + b.0, y + b.1, ink);
                match h {
                    Hit::Minimize => line((0.0, 4.0), (9.0, 4.0)),
                    Hit::Close => {
                        line((0.0, 0.0), (9.0, 9.0));
                        line((9.0, 0.0), (0.0, 9.0));
                    }
                    _ if m.maximized => {
                        self.outline(Rc::new(x - 0.5, y + 1.5, 8.0, 8.0), 1.5, ink);
                        line((2.0, 0.0), (9.0, 0.0));
                        line((9.0, 0.0), (9.0, 7.0));
                    }
                    _ => self.outline(Rc::new(x - 0.5, y - 0.5, 10.0, 10.0), 1.5, ink),
                }
            }
            _ => {
                let (on, lit) = match h {
                    Hit::Back => (m.can_back, false),
                    Hit::Forward => (m.can_forward, false),
                    Hit::Reload => (m.has_page, false),
                    Hit::Pick => (m.has_page, m.picking),
                    Hit::Mini => (m.has_page, m.mini),
                    Hit::Engine => (m.has_page, m.reading),
                    Hit::Panel => (true, m.panel),
                    _ => (true, false),
                };
                if (hot && on) || (lit && h == Hit::Panel) {
                    self.fill(r, 6.0, p.hover);
                }
                let ink = if lit { p.accent } else if on { p.text } else { p.dim };
                if h == Hit::More {
                    self.brush.SetColor(&color(ink));
                    for dx in [-5.0, 0.0, 5.0] {
                        let c = Vector2 { X: r.x + 14.0 + dx, Y: r.y + 14.0 };
                        self.rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: 1.4, radiusY: 1.4 }, &self.brush);
                    }
                    return;
                }
                let size = match h {
                    Hit::CloseTab(_) => 16.0,
                    Hit::Expand => 18.0,
                    _ => 20.0,
                };
                self.icon(icon(h, m), r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0, size, ink);
            }
        }
    }

    unsafe fn tab(&self, i: usize, r: Rc, p: &Palette, m: &Model) {
        let t = &m.tabs[i];
        let active = i == m.active;
        if let Some(tint) = t.group {
            self.fill(Rc::new(r.x + 8.0, r.y + r.h + 1.0, (r.w - 16.0).max(4.0), 2.0), 1.0, tint);
        }
        if active {
            self.fill(r, 8.0, p.tab);
            self.outline(r, 8.0, p.tab_line);
        } else if matches!(m.hover, Hit::Tab(h) | Hit::CloseTab(h) if h == i) {
            self.fill(r, 8.0, p.hover);
        }
        let ink = if active { p.text } else if t.asleep { p.dim } else { p.muted };
        let ix = if r.w < 40.0 { r.x + (r.w - 18.0) / 2.0 } else { r.x + 10.0 };
        if t.loading {
            self.spinner(ix + 9.0, r.y + 14.0, m.spin, p.accent);
        } else if let Some(b) = &t.icon {
            let to = Rc::new(ix + 1.0, r.y + 6.0, 16.0, 16.0).d2d();
            let fade = if t.asleep { 0.5 } else { 1.0 };
            self.rt.DrawBitmap(b, Some(&to), fade, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        } else {
            self.icon(GLOBE, ix, r.y + 5.0, 18.0, ink);
        }
        if r.w >= 60.0 {
            self.text(&t.title, &self.ui, Rc::new(r.x + 35.0, r.y, r.w - TAB_PAD + 3.0, r.h), ink);
        }
    }

    unsafe fn spinner(&self, x: f32, y: f32, turn: f32, c: u32) {
        self.brush.SetColor(&color(c));
        // Twelve short strokes of a three-quarter circle.
        let at = |deg: f32| { let a = deg.to_radians(); Vector2 { X: x + 6.5 * a.cos(), Y: y + 6.5 * a.sin() } };
        for i in 0..12 {
            let d = turn + 22.0 * i as f32;
            self.rt.DrawLine(at(d), at(d + 22.0), &self.brush, 1.6, &self.pen);
        }
    }

    /// Decodes a page icon, scaled for sharp drawing at any display scale up to 200%.
    pub fn bitmap(&self, png: &[u8]) -> Option<ID2D1Bitmap> {
        if png.is_empty() {
            return None;
        }
        unsafe {
            let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let s = f.CreateStream().ok()?;
            s.InitializeFromMemory(png).ok()?;
            let d = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
            let scaled = f.CreateBitmapScaler().ok()?;
            scaled.Initialize(&d.GetFrame(0).ok()?, 32, 32, WICBitmapInterpolationModeFant).ok()?;
            let c = f.CreateFormatConverter().ok()?;
            c.Initialize(&scaled, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            self.rt.CreateBitmapFromWicBitmap(&c, Some(&props)).ok()
        }
    }

    unsafe fn fill(&self, r: Rc, radius: f32, c: u32) {
        self.brush.SetColor(&color(c));
        self.rt.FillRoundedRectangle(&round(r, radius), &self.brush);
    }

    unsafe fn outline(&self, r: Rc, radius: f32, c: u32) {
        self.brush.SetColor(&color(c));
        let r = Rc::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0);
        self.rt.DrawRoundedRectangle(&round(r, radius), &self.brush, 1.0, None);
    }

    unsafe fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: u32) {
        self.brush.SetColor(&color(c));
        self.rt.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, &self.brush, 1.0, None);
    }

    unsafe fn text(&self, s: &str, f: &IDWriteTextFormat, r: Rc, c: u32) {
        self.brush.SetColor(&color(c));
        let t = HSTRING::from(s);
        self.rt.DrawText(&t, f, &r.d2d(), &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }

    unsafe fn icon(&self, path: &str, x: f32, y: f32, size: f32, c: u32) {
        self.brush.SetColor(&color(c));
        let k = size / 20.0;
        if let Ok(g) = self.geometry(path, x, y, k) {
            self.rt.DrawGeometry(&g, &self.brush, 1.4, &self.pen);
        }
    }

    unsafe fn geometry(&self, path: &str, x: f32, y: f32, k: f32) -> Result<ID2D1PathGeometry> {
        let g = self.d2d.CreatePathGeometry()?;
        let s = g.Open()?;
        let mut open = false;
        for (op, n) in parse(path) {
            let at = |i: usize| Vector2 { X: x + n[i] * k, Y: y + n[i + 1] * k };
            match op {
                'M' => {
                    if open {
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    s.BeginFigure(at(0), D2D1_FIGURE_BEGIN_HOLLOW);
                    open = true;
                }
                'L' => s.AddLine(at(0)),
                'C' => s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: at(0), point2: at(2), point3: at(4) }),
                _ => {
                    s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
            }
        }
        if open {
            s.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        s.Close()?;
        Ok(g)
    }
}

fn parse(path: &str) -> Vec<(char, Vec<f32>)> {
    let mut out = Vec::new();
    for (i, c) in path.char_indices().filter(|(_, c)| c.is_ascii_uppercase()) {
        let rest = &path[i + 1..];
        let end = rest.find(|c: char| c.is_ascii_uppercase()).unwrap_or(rest.len());
        out.push((c, rest[..end].split_whitespace().filter_map(|n| n.parse().ok()).collect()));
    }
    out
}

fn round(r: Rc, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }
}

fn color(c: u32) -> D2D1_COLOR_F {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a: 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positions read off the 930-pixel-wide reference screenshot. The tab menu came later: its button moved the tabs by 32.
    #[test]
    fn matches_the_reference() {
        let l = Layout::new(930.0, &[Entry::Tab(0, 51.0, false)]);
        assert_eq!(l.rect(Hit::Tab(0)), Some(Rc::new(37.0, 7.0, 115.0, 28.0)));
        assert_eq!(l.rect(Hit::Address), Some(Rc::new(105.0, 48.0, 721.0, 28.0)));
        for (x, y, h) in [
            (137.0, 21.0, Hit::CloseTab(0)), (92.0, 21.0, Hit::Tab(0)), (170.0, 21.0, Hit::NewTab), (19.0, 21.0, Hit::Tabs),
            (699.0, 21.0, Hit::Mini), (731.0, 21.0, Hit::Expand), (763.0, 21.0, Hit::Panel),
            (815.0, 21.0, Hit::Minimize), (861.0, 21.0, Hit::Maximize), (907.0, 21.0, Hit::Close),
            (23.0, 62.0, Hit::Back), (55.0, 62.0, Hit::Forward), (87.0, 62.0, Hit::Reload),
            (844.0, 62.0, Hit::Pick), (876.0, 62.0, Hit::Engine), (908.0, 62.0, Hit::More),
            (400.0, 21.0, Hit::None),
        ] {
            assert_eq!(l.hit(x, y), h, "at {x},{y}");
        }
    }

    #[test]
    fn the_panel_scrolls_under_the_frame() {
        let rows: Vec<Row> = (0..40).map(|i| Row::Kept(format!("{i}"), String::new())).collect();
        let mut l = Layout::new(1000.0, &[]);
        l.open_panel(1000.0, 600.0, 0.0, &rows);
        assert_eq!(l.hit(750.0, FRAME_H + 10.0), Hit::Row(0));
        assert_eq!(l.hit(980.0, FRAME_H + 20.0), Hit::Remove(0));
        assert_eq!(l.hit(690.0, FRAME_H + 10.0), Hit::None);
        let far = Layout::panel_overflow(FRAME_H, 600.0, &rows);
        let mut l = Layout::new(1000.0, &[]);
        l.open_panel(1000.0, 600.0, far, &rows);
        assert_eq!(l.hit(750.0, 580.0), Hit::Row(39));
        assert_eq!(l.hit(946.0, 62.0), Hit::Engine);
    }

    #[test]
    fn many_tabs_never_reach_the_buttons() {
        for n in [1, 5, 20, 60] {
            let l = Layout::new(930.0, &(0..n).map(|i| Entry::Tab(i, 150.0, false)).collect::<Vec<_>>());
            let plus = l.rect(Hit::NewTab).unwrap();
            let mini = l.rect(Hit::Mini).unwrap();
            assert!(plus.x + plus.w <= mini.x, "{n} tabs");
        }
    }

    #[test]
    fn vertical_tabs_scroll_under_the_new_tab_button() {
        let strip: Vec<_> = std::iter::once(Entry::Group(0, 30.0)).chain((0..40).map(|i| Entry::Tab(i, 90.0, i < 3))).collect();
        let l = Layout::vertical(1000.0, 600.0, 220.0, 0.0, &strip);
        assert_eq!(l.hit(50.0, l.rect(Hit::Group(0)).unwrap().y + 5.0), Hit::Group(0));
        assert_eq!(l.rect(Hit::Tab(0)).unwrap().x, 18.0);
        assert_eq!(l.rect(Hit::Tab(3)).unwrap().x, 6.0);
        assert!(l.rect(Hit::Tab(39)).is_none());
        let l = Layout::vertical(1000.0, 600.0, 220.0, 32.0 * 41.0 - 516.0, &strip);
        assert!(l.rect(Hit::Tab(39)).is_some() && l.rect(Hit::Group(0)).is_none());
        let more = l.rect(Hit::More).unwrap();
        assert!(more.x + more.w <= l.rect(Hit::Mini).unwrap().x);
    }
}
