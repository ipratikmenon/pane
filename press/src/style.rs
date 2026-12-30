//! Property values: from the text of a declaration to the numbers layout works with.

/// 0xAARRGGBB.
pub type Rgba = u32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Auto,
    Px(f32),
    /// Percent of the base, 100 = all of it.
    Pct(f32),
    Mix(f32, f32),
    /// `min(px, pct)`
    Min(f32, f32),
    Max(f32, f32),
    MinC,
    MaxC,
    Fit,
}

pub const ZERO: Len = Len::Px(0.0);

impl Len {
    /// `None` for `auto`, and for percentages of an unknown base.
    pub fn of(self, base: Option<f32>) -> Option<f32> {
        Some(match self {
            Len::Px(p) => p,
            Len::Pct(c) => base? * c / 100.0,
            Len::Mix(p, c) => p + base? * c / 100.0,
            Len::Min(p, c) => base.map_or(p, |b| p.min(b * c / 100.0)),
            Len::Max(p, c) => base.map_or(p, |b| p.max(b * c / 100.0)),
            _ => return None,
        })
    }
    pub fn px(self, base: f32) -> f32 {
        self.of(Some(base)).unwrap_or(0.0)
    }
    pub fn is_auto(self) -> bool {
        self == Len::Auto
    }
}

macro_rules! kw {
    ($($n:ident { $($v:ident $s:literal),* $(,)? })*) => { $(
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum $n { $($v),* }
        impl $n {
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$v),)* _ => None }
            }
        }
    )* };
}

kw! {
    Display { Inline "inline", Block "block", InlineBlock "inline-block", Flex "flex", InlineFlex "inline-flex", Grid "grid",
        InlineGrid "inline-grid", FlowRoot "flow-root", ListItem "list-item", Table "table", InlineTable "inline-table",
        Row "table-row", Cell "table-cell", RowGroup "table-row-group", HeadGroup "table-header-group", FootGroup "table-footer-group",
        Caption "table-caption", Column "table-column", ColGroup "table-column-group", Contents "contents", None "none" }
    Position { Static "static", Relative "relative", Absolute "absolute", Fixed "fixed", Sticky "sticky" }
    Float { None "none", Left "left", Right "right" }
    Clear { None "none", Left "left", Right "right", Both "both" }
    White { Normal "normal", Nowrap "nowrap", Pre "pre", PreWrap "pre-wrap", PreLine "pre-line", BreakSpaces "break-spaces" }
    Dir { Row "row", RowReverse "row-reverse", Column "column", ColumnReverse "column-reverse" }
    Wrap { No "nowrap", Yes "wrap", Reverse "wrap-reverse" }
    Al { Auto "auto", Normal "normal", Start "start", End "end", Center "center", Stretch "stretch", Baseline "baseline", Between "space-between",
        Around "space-around", Evenly "space-evenly" }
    TextAl { Start "start", Left "left", Right "right", Center "center", End "end", Justify "justify" }
    Case { None "none", Upper "uppercase", Lower "lowercase", Cap "capitalize" }
    Marker { None "none", Disc "disc", Circle "circle", Square "square", Decimal "decimal", Zero "decimal-leading-zero", LowerAlpha "lower-alpha",
        UpperAlpha "upper-alpha", LowerRoman "lower-roman", UpperRoman "upper-roman" }
    Over { Visible "visible", Hidden "hidden", Auto "auto", Scroll "scroll", Clip "clip" }
    Fitting { Fill "fill", Contain "contain", Cover "cover", None "none", Down "scale-down" }
    BgSize { Auto "auto", Contain "contain", Cover "cover" }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VAlign {
    Baseline,
    Sub,
    Super,
    Middle,
    Top,
    Bottom,
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lh {
    Normal,
    Num(f32),
    Px(f32),
}

/// Where a grid item goes: a line, a span or a name (number of a kept string).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Auto,
    At(i16),
    Span(u16),
    Name(u32),
}

/// Kept strings are numbers into [`Strs`]; 0 is none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    // Inherited.
    pub color: Rgba,
    /// Of drawings.
    pub fill: Option<Rgba>,
    pub size: f32,
    pub family: u32,
    pub weight: u16,
    pub italic: bool,
    pub lh: Lh,
    pub ls: f32,
    pub white: White,
    pub talign: TextAl,
    pub indent: Len,
    pub case: Case,
    pub marker: Marker,
    pub marker_in: bool,
    pub visible: bool,
    pub breaks: bool,
    pub spacing: f32,
    pub collapse: bool,
    /// Not inherited in CSS, but drawn by the descendants: bit 0 under, 1 through, 2 over.
    pub deco: u8,
    pub deco_color: Option<Rgba>,
    // Not inherited.
    pub opacity: f32,
    pub display: Display,
    pub pos: Position,
    pub float: Float,
    pub clear: Clear,
    pub border_box: bool,
    pub w: Len,
    pub h: Len,
    pub minw: Len,
    pub minh: Len,
    pub maxw: Len,
    pub maxh: Len,
    /// Top, right, bottom, left.
    pub m: [Len; 4],
    pub p: [Len; 4],
    pub bw: [f32; 4],
    pub bon: [bool; 4],
    pub bc: [Option<Rgba>; 4],
    pub dashed: bool,
    pub radius: [Len; 4],
    pub inset: [Len; 4],
    pub z: Option<i16>,
    pub bg: Rgba,
    pub bg_img: u32,
    pub bg_size: BgSize,
    pub bg_dim: [Len; 2],
    pub bg_repeat: bool,
    pub bg_pos: [Len; 2],
    pub grad: Option<(Rgba, Rgba, bool)>,
    pub mask: u32,
    pub over: [Over; 2],
    pub hidden_clip: bool,
    pub shift: [Len; 2],
    pub valign: VAlign,
    pub ellipsis: bool,
    pub clamp: u16,
    pub ratio: f32,
    pub fit: Fitting,
    pub dir: Dir,
    pub wrap: Wrap,
    pub grow: f32,
    pub shrink: f32,
    pub basis: Len,
    pub order: i16,
    pub justify: Al,
    pub align: Al,
    pub content_al: Al,
    pub self_al: Al,
    pub jitems: Al,
    pub jself: Al,
    pub gap: [Len; 2],
    pub cols: u32,
    pub rows: u32,
    pub areas: u32,
    pub auto_rows: u32,
    pub auto_cols: u32,
    pub flow_col: bool,
    /// Column start, end, row start, end.
    pub place: [Line; 4],
    pub fixed_table: bool,
    pub columns: Len,
    pub content: u32,
}

impl Style {
    pub fn root(color: Rgba) -> Self {
        Style {
            color,
            fill: None,
            size: 16.0,
            family: 0,
            weight: 400,
            italic: false,
            lh: Lh::Normal,
            ls: 0.0,
            white: White::Normal,
            talign: TextAl::Start,
            indent: ZERO,
            case: Case::None,
            marker: Marker::Disc,
            marker_in: false,
            visible: true,
            breaks: false,
            spacing: 2.0,
            collapse: false,
            deco: 0,
            deco_color: None,
            opacity: 1.0,
            display: Display::Inline,
            pos: Position::Static,
            float: Float::None,
            clear: Clear::None,
            border_box: false,
            w: Len::Auto,
            h: Len::Auto,
            minw: Len::Auto,
            minh: Len::Auto,
            maxw: Len::Auto,
            maxh: Len::Auto,
            m: [ZERO; 4],
            p: [ZERO; 4],
            bw: [3.0; 4],
            bon: [false; 4],
            bc: [None; 4],
            dashed: false,
            radius: [ZERO; 4],
            inset: [Len::Auto; 4],
            z: None,
            bg: 0,
            bg_img: 0,
            bg_size: BgSize::Auto,
            bg_dim: [Len::Auto; 2],
            bg_repeat: true,
            bg_pos: [ZERO; 2],
            grad: None,
            mask: 0,
            over: [Over::Visible; 2],
            hidden_clip: false,
            shift: [ZERO; 2],
            valign: VAlign::Baseline,
            ellipsis: false,
            clamp: 0,
            ratio: 0.0,
            fit: Fitting::Fill,
            dir: Dir::Row,
            wrap: Wrap::No,
            grow: 0.0,
            shrink: 1.0,
            basis: Len::Auto,
            order: 0,
            justify: Al::Normal,
            align: Al::Normal,
            content_al: Al::Normal,
            self_al: Al::Auto,
            jitems: Al::Normal,
            jself: Al::Auto,
            gap: [ZERO; 2],
            cols: 0,
            rows: 0,
            areas: 0,
            auto_rows: 0,
            auto_cols: 0,
            flow_col: false,
            place: [Line::Auto; 4],
            fixed_table: false,
            columns: Len::Auto,
            content: 0,
        }
    }

    /// What a child starts from.
    pub fn child(&self) -> Self {
        let r = Style::root(self.color);
        Style {
            size: self.size,
            family: self.family,
            weight: self.weight,
            italic: self.italic,
            lh: self.lh,
            ls: self.ls,
            white: self.white,
            talign: self.talign,
            indent: self.indent,
            case: self.case,
            marker: self.marker,
            marker_in: self.marker_in,
            visible: self.visible,
            breaks: self.breaks,
            spacing: self.spacing,
            collapse: self.collapse,
            deco: self.deco,
            deco_color: self.deco_color,
            fill: self.fill,
            // Multiplied down: the tape has no layers.
            opacity: self.opacity,
            ..r
        }
    }

    pub fn border(&self, side: usize) -> f32 {
        if self.bon[side] { self.bw[side] } else { 0.0 }
    }

    pub fn line_height(&self, normal: f32) -> f32 {
        match self.lh {
            Lh::Normal => normal,
            Lh::Num(n) => n * self.size,
            Lh::Px(p) => p,
        }
    }

    /// The colour as painted, with the element's opacity in it.
    pub fn faded(&self, c: Rgba) -> Rgba {
        if self.opacity >= 0.999 {
            return c;
        }
        ((((c >> 24) as f32) * self.opacity.max(0.0)) as u32) << 24 | (c & 0xFF_FFFF)
    }
}

#[derive(Default)]
pub struct Strs {
    pub list: Vec<String>,
    map: crate::html::Map<String, u32>,
}

impl Strs {
    pub fn keep(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.map.get(s) {
            return i;
        }
        self.list.push(s.into());
        let i = self.list.len() as u32;
        self.map.insert(s.into(), i);
        i
    }
    pub fn get(&self, i: u32) -> &str {
        if i == 0 { "" } else { &self.list[i as usize - 1] }
    }
}

/// What relative units stand for.
#[derive(Clone, Copy, Debug)]
pub struct Units {
    pub em: f32,
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    Is(Rgba),
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wide {
    Inherit,
    Initial,
    Unset,
}

/// A length as written: the simple ones are read once, sums wait for the element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lx<'a> {
    Is(Len),
    Em(f32),
    Rem(f32),
    Expr(&'a str),
}

impl Lx<'_> {
    pub fn get(self, u: &Units) -> Len {
        match self {
            Lx::Is(l) => l,
            Lx::Em(e) => Len::Px(e * u.em),
            Lx::Rem(e) => Len::Px(e * u.rem),
            Lx::Expr(s) => eval(s, u).unwrap_or(Len::Auto),
        }
    }
}

/// One simple change to a style. Shorthands become several.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set<'a> {
    Wide(&'a str, Wide),
    /// Holds `var()`: read again for each element.
    Raw(&'a str, &'a str),
    Custom(&'a str, &'a str),
    /// `color-scheme` names dark.
    DarkOk(bool),
    Size(Lx<'a>),
    /// `larger` and `smaller`
    Scale(f32),
    Color(Color),
    Fill(Color),
    Family(&'a str),
    Weight(u16),
    Bolder(bool),
    Italic(bool),
    LhNum(f32),
    LhNormal,
    Lh(Lx<'a>),
    Ls(Lx<'a>),
    White(White),
    TextAl(TextAl),
    Indent(Lx<'a>),
    Case(Case),
    Marker(Marker),
    MarkerIn(bool),
    Visible(bool),
    Breaks(bool),
    Spacing(Lx<'a>),
    Collapse(bool),
    Deco(u8),
    DecoColor(Color),
    Opacity(f32),
    Display(Display),
    Pos(Position),
    Float(Float),
    Clear(Clear),
    BorderBox(bool),
    W(Lx<'a>),
    H(Lx<'a>),
    MinW(Lx<'a>),
    MinH(Lx<'a>),
    MaxW(Lx<'a>),
    MaxH(Lx<'a>),
    M(u8, Lx<'a>),
    P(u8, Lx<'a>),
    Bw(u8, Lx<'a>),
    Bon(u8, bool),
    Dashed(bool),
    Bc(u8, Color),
    Radius(u8, Lx<'a>),
    Inset(u8, Lx<'a>),
    Z(Option<i16>),
    Bg(Color),
    BgImg(&'a str),
    BgSize(BgSize),
    BgDim(Lx<'a>, Lx<'a>),
    BgRepeat(bool),
    BgPos(Lx<'a>, Lx<'a>),
    Grad(Option<(Rgba, Rgba, bool)>),
    Mask(&'a str),
    Over(u8, Over),
    HiddenClip(bool),
    Shift(Lx<'a>, Lx<'a>),
    VAlign(VAlign),
    VAlignLen(Lx<'a>),
    Ellipsis(bool),
    Clamp(u16),
    Ratio(f32),
    Fit(Fitting),
    Dir(Dir),
    Wrap(Wrap),
    Grow(f32),
    Shrink(f32),
    Basis(Lx<'a>),
    Order(i16),
    Justify(Al),
    Align(Al),
    ContentAl(Al),
    SelfAl(Al),
    JItems(Al),
    JSelf(Al),
    Gap(u8, Lx<'a>),
    Cols(&'a str),
    Rows(&'a str),
    Areas(&'a str),
    AutoRows(&'a str),
    AutoCols(&'a str),
    FlowCol(bool),
    Place(u8, Option<&'a str>),
    FixedTable(bool),
    Columns(Lx<'a>),
    Content(&'a str),
}

/// What stands before and after a slash outside brackets and quotes.
pub fn slash(v: &str) -> (&str, Option<&str>) {
    let front = split(v, |c| c == b'/').next().unwrap_or("");
    let e = front.as_ptr() as usize + front.len() - v.as_ptr() as usize;
    (front, v.get(e + 1..))
}

/// Splits at spaces outside brackets and quotes.
pub fn words(v: &str) -> impl Iterator<Item = &str> {
    split(v, |c| c.is_ascii_whitespace())
}

pub fn commas(v: &str) -> impl Iterator<Item = &str> {
    split(v, |c| c == b',')
}

pub fn split(v: &str, is: impl Fn(u8) -> bool) -> impl Iterator<Item = &str> {
    let b = v.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() && (is(b[i]) || b[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        let s = i;
        let mut depth = 0;
        while i < b.len() {
            match b[i] {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                q @ (b'"' | b'\'') => {
                    i += 1;
                    while i < b.len() && b[i] != q {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                }
                c if depth <= 0 && is(c) => break,
                _ => {}
            }
            i += 1;
        }
        // An escape at the very end may step past it, or into a character.
        i = i.min(b.len());
        while !v.is_char_boundary(i) {
            i += 1;
        }
        Some(v[s..i].trim())
    })
}

/// The inside of `name(...)`.
pub fn call<'a>(v: &'a str, name: &str) -> Option<&'a str> {
    v.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')
}

pub fn unquote(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| s.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(s)
}

fn number(s: &str) -> Option<(f32, &str)> {
    let b = s.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let d = i;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i == d {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let s = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > s {
            i = j;
        }
    }
    Some((s[..i].parse().ok()?, &s[i..]))
}

fn num(s: &str) -> Option<f32> {
    number(s).filter(|x| x.1.is_empty()).map(|x| x.0)
}

pub fn len(s: &str) -> Option<Lx<'_>> {
    Some(match s {
        "auto" | "none" | "normal" => Lx::Is(Len::Auto),
        "0" => Lx::Is(ZERO),
        "min-content" => Lx::Is(Len::MinC),
        "max-content" => Lx::Is(Len::MaxC),
        "fit-content" | "-moz-fit-content" => Lx::Is(Len::Fit),
        "-webkit-fill-available" | "-moz-available" | "stretch" => Lx::Is(Len::Auto),
        _ => {
            let Some((n, unit)) = number(s) else {
                let f = s.split('(').next()?;
                return (s.ends_with(')') && matches!(f, "calc" | "min" | "max" | "clamp" | "-webkit-calc")).then_some(Lx::Expr(s));
            };
            match unit {
                "px" => Lx::Is(Len::Px(n)),
                "%" => Lx::Is(Len::Pct(n)),
                "em" => Lx::Em(n),
                "rem" => Lx::Rem(n),
                "" => (n == 0.0).then_some(Lx::Is(ZERO))?,
                "pt" => Lx::Is(Len::Px(n * 4.0 / 3.0)),
                "in" => Lx::Is(Len::Px(n * 96.0)),
                "cm" => Lx::Is(Len::Px(n * 96.0 / 2.54)),
                "mm" => Lx::Is(Len::Px(n * 96.0 / 25.4)),
                "pc" => Lx::Is(Len::Px(n * 16.0)),
                "ex" | "ch" => Lx::Em(n * 0.5),
                "lh" => Lx::Em(n * 1.2),
                "rlh" => Lx::Rem(n * 1.2),
                _ if view_unit(unit).is_some() => Lx::Expr(s),
                _ => return None,
            }
        }
    })
}

/// 0 width, 1 height, 2 the smaller, 3 the larger.
fn view_unit(u: &str) -> Option<u8> {
    Some(match u {
        "vw" | "dvw" | "svw" | "lvw" | "vi" | "cqw" | "cqi" => 0,
        "vh" | "dvh" | "svh" | "lvh" | "vb" | "cqh" => 1,
        "vmin" | "cqmin" => 2,
        "vmax" | "cqmax" => 3,
        _ => return None,
    })
}

/// A value on the way through `calc()`: px, percent, and whether it is a plain number.
#[derive(Clone, Copy, Debug)]
struct V {
    px: f32,
    pct: f32,
    plain: bool,
    /// 1 min, 2 max of `px` and `pct`, when they could not be compared yet.
    pick: u8,
}

pub fn eval(s: &str, u: &Units) -> Option<Len> {
    let v = Calc { b: s.as_bytes(), s, i: 0, u }.sum(0)?;
    Some(match (v.pick, v.px, v.pct) {
        (1, p, c) => Len::Min(p, c),
        (2, p, c) => Len::Max(p, c),
        (_, p, 0.0) => Len::Px(p),
        (_, 0.0, c) => Len::Pct(c),
        (_, p, c) => Len::Mix(p, c),
    })
}

fn eval_num(s: &str) -> Option<f32> {
    num(s).or_else(|| {
        let v = Calc { b: s.as_bytes(), s, i: 0, u: &Units { em: 0.0, rem: 0.0, vw: 0.0, vh: 0.0 } }.sum(0)?;
        v.plain.then_some(v.px)
    })
}

struct Calc<'a> {
    b: &'a [u8],
    s: &'a str,
    i: usize,
    u: &'a Units,
}

impl Calc<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }
    fn sum(&mut self, depth: u8) -> Option<V> {
        if depth > 20 {
            return None;
        }
        let mut l = self.product(depth)?;
        loop {
            self.ws();
            let op = *self.b.get(self.i).unwrap_or(&0);
            if op != b'+' && op != b'-' {
                return Some(l);
            }
            self.i += 1;
            let r = self.product(depth)?;
            let k = if op == b'+' { 1.0 } else { -1.0 };
            if l.pick != 0 || r.pick != 0 {
                // A sum with an open min or max: take the fixed part.
                l = V { px: l.px + k * r.px, pct: 0.0, plain: false, pick: 0 };
            } else {
                l = V { px: l.px + k * r.px, pct: l.pct + k * r.pct, plain: l.plain && r.plain, pick: 0 };
            }
        }
    }
    fn product(&mut self, depth: u8) -> Option<V> {
        let mut l = self.atom(depth)?;
        loop {
            self.ws();
            match self.b.get(self.i) {
                Some(b'*') => {
                    self.i += 1;
                    let r = self.atom(depth)?;
                    let (v, k) = if r.plain { (l, r.px) } else { (r, l.px) };
                    l = V { px: v.px * k, pct: v.pct * k, ..v };
                }
                Some(b'/') => {
                    self.i += 1;
                    let r = self.atom(depth)?;
                    if !r.plain || r.px == 0.0 {
                        return None;
                    }
                    l = V { px: l.px / r.px, pct: l.pct / r.px, ..l };
                }
                _ => return Some(l),
            }
        }
    }
    fn atom(&mut self, depth: u8) -> Option<V> {
        self.ws();
        if self.b.get(self.i) == Some(&b'(') {
            self.i += 1;
            let v = self.sum(depth + 1)?;
            return self.end(v);
        }
        if let Some((n, _)) = number(&self.s[self.i..]) {
            let n_len = number(&self.s[self.i..])?.1.len();
            self.i = self.s.len() - n_len;
            let st = self.i;
            while self.b.get(self.i).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'%') {
                self.i += 1;
            }
            let unit = &self.s[st..self.i];
            let v = |px, pct, plain| Some(V { px, pct, plain, pick: 0 });
            if unit.is_empty() {
                return v(n, 0.0, true);
            }
            if let Some(k) = view_unit(unit) {
                let b = [self.u.vw, self.u.vh, self.u.vw.min(self.u.vh), self.u.vw.max(self.u.vh)][k as usize];
                return v(n * b / 100.0, 0.0, false);
            }
            let one = format!("{n}{unit}");
            return match len(&one)?.get(self.u) {
                Len::Px(p) => v(p, 0.0, false),
                Len::Pct(p) => v(0.0, p, false),
                _ => None,
            };
        }
        let st = self.i;
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'-') {
            self.i += 1;
        }
        let name = &self.s[st..self.i];
        if self.b.get(self.i) != Some(&b'(') {
            return None;
        }
        self.i += 1;
        let mut args = Vec::new();
        loop {
            args.push(self.sum(depth + 1)?);
            self.ws();
            if self.b.get(self.i) == Some(&b',') {
                self.i += 1;
            } else {
                break;
            }
        }
        let first = *args.first()?;
        let v = match name {
            "calc" | "-webkit-calc" => first,
            "min" => args[1..].iter().fold(first, |a, b| pick(a, *b, true)),
            "max" => args[1..].iter().fold(first, |a, b| pick(a, *b, false)),
            "clamp" if args.len() == 3 => pick(args[0], pick(args[1], args[2], true), false),
            _ => return None,
        };
        self.end(v)
    }
    fn end(&mut self, v: V) -> Option<V> {
        self.ws();
        // A missing last bracket is allowed at the end.
        if self.i < self.b.len() {
            if self.b[self.i] != b')' {
                return None;
            }
            self.i += 1;
        }
        Some(v)
    }
}

fn pick(a: V, b: V, min: bool) -> V {
    if a.pick == 0 && b.pick == 0 && a.pct == 0.0 && b.pct == 0.0 {
        return if (a.px < b.px) == min { a } else { b };
    }
    if a.pick == 0 && b.pick == 0 && a.px == 0.0 && b.px == 0.0 {
        return if (a.pct < b.pct) == min { a } else { b };
    }
    let one = |v: V| v.pick == 0 && (v.px == 0.0) != (v.pct == 0.0);
    if one(a) && one(b) {
        return V { px: a.px + b.px, pct: a.pct + b.pct, plain: false, pick: if min { 1 } else { 2 } };
    }
    // Too mixed to keep: the side with a fixed size is the likelier limit.
    if a.pct == 0.0 && a.pick == 0 { a } else { b }
}

const NAMED: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000 blanchedalmond ffebcd \
blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc \
crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b \
darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f \
darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 \
floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f \
grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 \
lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 \
lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 \
lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db \
mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa \
mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 \
palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd \
powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 \
seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f \
steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 \
yellowgreen 9acd32 canvas ffffff canvastext 000000 linktext 0000ee buttonface f0f0f0 buttontext 000000 graytext 6d6d6d field ffffff fieldtext 000000 highlight 0078d7";

pub fn color(s: &str) -> Option<Color> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        return hex(h).map(Color::Is);
    }
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(Color::Current);
    }
    if s == "transparent" {
        return Some(Color::Is(0));
    }
    if !s.ends_with(')') {
        if !s.bytes().all(|c| c.is_ascii_alphabetic()) || s.len() < 3 {
            return None;
        }
        let low = s.to_ascii_lowercase();
        let mut it = NAMED.split(' ');
        while let (Some(n), Some(h)) = (it.next(), it.next()) {
            if n == low {
                return hex(h).map(Color::Is);
            }
        }
        return None;
    }
    let (f, rest) = s.split_once('(')?;
    let body = &rest[..rest.len() - 1];
    if f == "color-mix" {
        let mut p = commas(body);
        p.next()?;
        let part = |p: &str| -> Option<(Rgba, Option<f32>)> {
            let mut c = None;
            let mut w = None;
            for x in words(p) {
                match x.strip_suffix('%') {
                    Some(n) => w = n.parse::<f32>().ok(),
                    None => c = Some(color(x)?),
                }
            }
            // Mixing with the text colour is not worked out: black stands in.
            Some((if let Color::Is(c) = c? { c } else { 0xFF00_0000 }, w))
        };
        let (a, wa) = part(p.next()?)?;
        let (b, wb) = part(p.next()?)?;
        let wa = wa.unwrap_or(100.0 - wb.unwrap_or(50.0)) / 100.0;
        let ch = |c: Rgba, s: u32| ((c >> s) & 255) as f32;
        let (aa, ab) = (ch(a, 24) * wa, ch(b, 24) * (1.0 - wa));
        let al = aa + ab;
        let mix = |s| if al == 0.0 { 0.0 } else { (ch(a, s) * aa + ch(b, s) * ab) / al };
        return Some(Color::Is(pack(mix(16), mix(8), mix(0), al / 255.0)));
    }
    if f == "light-dark" {
        return color(commas(body).nth(usize::from(DARK.with(|d| d.get())))?);
    }
    if f == "var" || body.starts_with("from ") {
        return None;
    }
    let mut v = [0f32; 4];
    v[3] = 1.0;
    let mut pct = [false; 4];
    let mut n = 0;
    let body = if f == "color" { body.split_once(' ')?.1 } else { body };
    for x in split(body, |c| c == b',' || c == b'/' || c.is_ascii_whitespace()) {
        if n == 4 {
            break;
        }
        if x == "none" {
            v[n] = 0.0;
        } else if let Some((a, unit)) = number(x) {
            pct[n] = unit == "%";
            v[n] = match unit {
                "turn" => a * 360.0,
                "rad" => a.to_degrees(),
                _ => a,
            };
        } else {
            v[n] = eval_num(x)?;
        }
        n += 1;
    }
    if n < 3 {
        return None;
    }
    let al = if pct[3] { v[3] / 100.0 } else { v[3] };
    let frac = |i: usize, full: f32| if pct[i] { v[i] / 100.0 * full } else { v[i] };
    Some(Color::Is(match f {
        "rgb" | "rgba" => pack(frac(0, 255.0), frac(1, 255.0), frac(2, 255.0), al),
        "hsl" | "hsla" => {
            let (h, s, l) = (v[0].rem_euclid(360.0) / 30.0, v[1] / 100.0, v[2] / 100.0);
            let k = |n: f32| {
                let k = (n + h) % 12.0;
                (l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0
            };
            pack(k(0.0), k(8.0), k(4.0), al)
        }
        "oklch" | "oklab" => {
            let l = frac(0, 1.0);
            let (a, b) = if f == "oklch" {
                let c = frac(1, 0.4);
                (c * v[2].to_radians().cos(), c * v[2].to_radians().sin())
            } else {
                (frac(1, 0.4), frac(2, 0.4))
            };
            let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
            let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
            let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
            let g = |x: f32| 255.0 * if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
            pack(
                g(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
                g(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_),
                g(-0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
                al,
            )
        }
        "color" => pack(frac(0, 1.0) * 255.0, frac(1, 1.0) * 255.0, frac(2, 1.0) * 255.0, al),
        _ => return None,
    }))
}

thread_local! {
    /// `light-dark()` is the one value that needs the theme while it is read.
    pub static DARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn pack(r: f32, g: f32, b: f32, a: f32) -> Rgba {
    let c = |x: f32| x.round().clamp(0.0, 255.0) as u32;
    c(a * 255.0) << 24 | c(r) << 16 | c(g) << 8 | c(b)
}

pub fn hex(h: &str) -> Option<Rgba> {
    if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    let d = |n: u32| (v >> (n * 4) & 15) * 17;
    Some(match h.len() {
        3 => 0xFF00_0000 | d(2) << 16 | d(1) << 8 | d(0),
        4 => d(0) << 24 | d(3) << 16 | d(2) << 8 | d(1),
        6 => 0xFF00_0000 | v,
        8 => v << 24 | v >> 8,
        _ => return None,
    })
}

/// A length that cannot be less than nothing. CSS leaves out a declaration that has such a one.
fn size(s: &str) -> Option<Lx<'_>> {
    let n = s.trim_start().strip_prefix('-').map_or("", |r| &r[..r.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(r.len())]);
    if n.bytes().any(|b| matches!(b, b'1'..=b'9')) { None } else { len(s) }
}

fn border_width(s: &str) -> Option<Lx<'_>> {
    match s {
        "thin" => Some(Lx::Is(Len::Px(1.0))),
        "medium" => Some(Lx::Is(Len::Px(3.0))),
        "thick" => Some(Lx::Is(Len::Px(5.0))),
        "auto" | "none" | "normal" => None,
        _ => size(s),
    }
}

fn border_style(s: &str) -> Option<bool> {
    Some(match s {
        "none" | "hidden" => false,
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => true,
        _ => return None,
    })
}

fn al(s: &str) -> Option<Al> {
    let s = s.trim_start_matches("safe ").trim_start_matches("unsafe ").trim_start_matches("first ");
    Some(match s {
        "flex-start" | "self-start" | "left" => Al::Start,
        "flex-end" | "self-end" | "right" => Al::End,
        _ => return Al::parse(s),
    })
}

/// `url(...)` anywhere in a background value.
pub fn url_in(v: &str) -> Option<&str> {
    let s = v.find("url(")? + 4;
    let rest = v[s..].trim_start();
    let q = rest.as_bytes().first().copied().filter(|c| matches!(c, b'"' | b'\''));
    let r = match q {
        Some(q) => rest[1..].split(q as char).next()?,
        None => rest.split(')').next()?,
    };
    Some(r.trim())
}

/// The first and last colour, and whether it runs down the page.
fn gradient(v: &str) -> Option<(Rgba, Rgba, bool)> {
    let at = v.find("gradient(")?;
    let body = &v[at + 9..v.rfind(')')?];
    let mut down = true;
    let mut found: Vec<Rgba> = Vec::new();
    for (i, p) in commas(body).enumerate() {
        if i == 0 {
            if p.starts_with("to ") {
                down = !(p.ends_with("left") || p.ends_with("right"));
            } else if let Some((n, "deg")) = number(p) {
                down = !(45.0..135.0).contains(&(n.rem_euclid(180.0)));
            }
        }
        if let Some(Color::Is(c)) = words(p).next().and_then(color) {
            found.push(c);
        }
    }
    let (mut a, mut b) = (*found.first()?, *found.last()?);
    if v[at..].contains("to top") || v[at..].contains("to left") {
        std::mem::swap(&mut a, &mut b);
    }
    Some((a, b, down))
}

fn sides<'a>(v: &'a str, mut f: impl FnMut(u8, &'a str) -> bool) -> bool {
    let w: Vec<&str> = words(v).collect();
    let pick = match w.len() {
        1 => [0, 0, 0, 0],
        2 => [0, 1, 0, 1],
        3 => [0, 1, 2, 1],
        4 => [0, 1, 2, 3],
        _ => return false,
    };
    (0..4).all(|i| f(i as u8, w[pick[i]]))
}

/// Reads one declaration. Unknown properties and bad values add nothing and give `false`.
pub fn declare<'a>(name: &'a str, v: &'a str, out: &mut Vec<Set<'a>>) -> bool {
    if name.starts_with("--") {
        out.push(Set::Custom(name, v));
        return true;
    }
    if v.contains("var(") || v.contains("env(") {
        out.push(Set::Raw(name, v));
        return true;
    }
    let wide = match v {
        "inherit" => Some(Wide::Inherit),
        "initial" => Some(Wide::Initial),
        "unset" | "revert" | "revert-layer" => Some(Wide::Unset),
        _ => None,
    };
    if let Some(w) = wide {
        out.push(Set::Wide(name, w));
        return true;
    }
    let n0 = out.len();
    let ok = declare2(name, v, out);
    if !ok {
        out.truncate(n0);
    }
    ok
}

fn declare2<'a>(name: &'a str, v: &'a str, out: &mut Vec<Set<'a>>) -> bool {
    macro_rules! put {
        ($e:expr) => {
            match $e {
                Some(x) => {
                    out.push(x);
                    true
                }
                None => false,
            }
        };
    }
    let side = |n: &str| ["top", "right", "bottom", "left"].iter().position(|s| *s == n).map(|x| x as u8);
    // Pages here run left to right, top to bottom.
    let logical = |n: &str| -> &'static [u8] {
        match n {
            "inline" => &[1, 3],
            "inline-start" => &[3],
            "inline-end" => &[1],
            "block" => &[0, 2],
            "block-start" => &[0],
            "block-end" => &[2],
            _ => &[],
        }
    };
    let two = |v: &'a str, sides: &[u8], f: &dyn Fn(u8, &'a str) -> Option<Set<'a>>, out: &mut Vec<Set<'a>>| {
        let w: Vec<&'a str> = words(v).collect();
        !w.is_empty() && !sides.is_empty() && sides.iter().enumerate().all(|(i, s)| f(*s, w[if i == 1 { w.len().min(2) - 1 } else { 0 }]).map(|x| out.push(x)).is_some())
    };
    match name {
        "color" => put!(color(v).map(Set::Color)),
        "fill" => put!(color(if v == "none" { "transparent" } else { v }).map(Set::Fill)),
        "font-size" => match v {
            "smaller" => put!(Some(Set::Scale(1.0 / 1.2))),
            "larger" => put!(Some(Set::Scale(1.2))),
            _ => {
                let k = ["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large"].iter().position(|x| *x == v);
                match k {
                    Some(i) => put!(Some(Set::Size(Lx::Is(Len::Px([9.0, 10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0][i]))))),
                    None => put!(len(v).filter(|x| *x != Lx::Is(Len::Auto)).map(Set::Size)),
                }
            }
        },
        "font-family" => put!(Some(Set::Family(v))),
        "font-weight" => put!(match v {
            "normal" => Some(Set::Weight(400)),
            "bold" => Some(Set::Weight(700)),
            "bolder" => Some(Set::Bolder(true)),
            "lighter" => Some(Set::Bolder(false)),
            _ => eval_num(v).map(|n| Set::Weight(n as u16)),
        }),
        "font-style" => put!(Some(Set::Italic(v.starts_with("italic") || v.starts_with("oblique")))),
        "line-height" => {
            if v == "normal" {
                put!(Some(Set::LhNormal))
            } else if let Some(n) = eval_num(v) {
                put!(Some(Set::LhNum(n)))
            } else {
                put!(len(v).map(Set::Lh))
            }
        }
        "font" => {
            let mut rest = v;
            let mut got = false;
            out.extend([Set::Weight(400), Set::Italic(false), Set::LhNormal]);
            while let Some(w) = words(rest).next() {
                let at = w.as_ptr() as usize - v.as_ptr() as usize + w.len();
                rest = &v[at..];
                let (size, lh) = w.split_once('/').map_or((w, None), |(a, b)| (a, Some(b)));
                if matches!(w, "normal" | "small-caps") {
                } else if w == "italic" || w == "oblique" {
                    out.push(Set::Italic(true));
                } else if w == "bold" || w == "bolder" || w.len() == 3 && num(w).is_some() {
                    declare2("font-weight", w, out);
                } else if declare2("font-size", size, out) {
                    got = true;
                    if let Some(l) = lh {
                        declare2("line-height", l, out);
                    }
                    let r = rest.trim_start();
                    let r = match r.strip_prefix('/') {
                        Some(r) => {
                            let r = r.trim_start();
                            let l = words(r).next().unwrap_or("");
                            declare2("line-height", l, out);
                            r[l.len()..].trim()
                        }
                        None => r.trim(),
                    };
                    out.push(Set::Family(r));
                    break;
                } else {
                    return false;
                }
            }
            got
        }
        "letter-spacing" => put!(len(v).map(|l| Set::Ls(if l == Lx::Is(Len::Auto) { Lx::Is(ZERO) } else { l }))),
        "white-space" => {
            let w = v.replace("collapse", "").replace("preserve", "pre");
            put!(White::parse(v).or(if w.contains("pre") { Some(White::PreWrap) } else { White::parse(w.trim()) }).map(Set::White))
        }
        "text-wrap" | "text-wrap-mode" => put!(match v {
            "nowrap" => Some(Set::White(White::Nowrap)),
            "wrap" | "balance" | "pretty" | "stable" => None,
            _ => None,
        }),
        "text-align" => put!(match v {
            "-webkit-center" | "-moz-center" => Some(Set::TextAl(TextAl::Center)),
            _ => TextAl::parse(v).map(Set::TextAl),
        }),
        "text-indent" => put!(words(v).next().and_then(len).map(Set::Indent)),
        "text-transform" => put!(Case::parse(v).map(Set::Case)),
        "list-style-type" => put!(Some(Set::Marker(marker(v)))),
        "list-style-position" => put!(Some(Set::MarkerIn(v == "inside"))),
        "list-style-image" => false,
        "list-style" => {
            // Beside a kind of mark, `none` only means that there is no picture.
            let kind = |w: &str| !matches!(w, "inside" | "outside" | "none") && !w.starts_with("url(");
            let named = words(v).any(kind);
            // What the shorthand leaves out goes back to a dot.
            if !named && !words(v).any(|w| w == "none") {
                out.push(Set::Marker(Marker::Disc));
            }
            for w in words(v).filter(|w| !(named && *w == "none")) {
                if w == "inside" || w == "outside" {
                    out.push(Set::MarkerIn(w == "inside"));
                } else if !w.starts_with("url(") {
                    out.push(Set::Marker(marker(w)));
                }
            }
            true
        }
        "visibility" => put!(Some(Set::Visible(v == "visible"))),
        "content-visibility" => {
            if v == "hidden" {
                out.push(Set::Visible(false));
            }
            true
        }
        "overflow-wrap" | "word-wrap" => put!(Some(Set::Breaks(v != "normal"))),
        "word-break" => put!(Some(Set::Breaks(matches!(v, "break-all" | "break-word")))),
        "border-spacing" => put!(words(v).next().and_then(len).map(Set::Spacing)),
        "border-collapse" => put!(Some(Set::Collapse(v == "collapse"))),
        "text-decoration" | "text-decoration-line" => {
            let mut bits = 0;
            let mut c = None;
            for w in words(v) {
                match w {
                    "underline" => bits |= 1,
                    "line-through" => bits |= 2,
                    "overline" => bits |= 4,
                    _ => c = c.or(color(w)),
                }
            }
            out.push(Set::Deco(bits));
            if let Some(c) = c {
                out.push(Set::DecoColor(c));
            }
            true
        }
        "text-decoration-color" => put!(color(v).map(Set::DecoColor)),
        "opacity" => put!(eval_num(v).map(Set::Opacity).or_else(|| v.strip_suffix('%').and_then(num).map(|n| Set::Opacity(n / 100.0)))),
        "display" => put!(match v {
            "-webkit-box" | "-webkit-flex" | "block flex" => Some(Set::Display(Display::Flex)),
            "-webkit-inline-box" | "-webkit-inline-flex" => Some(Set::Display(Display::InlineFlex)),
            "block flow-root" => Some(Set::Display(Display::FlowRoot)),
            "ruby" | "run-in" => Some(Set::Display(Display::Inline)),
            _ => Display::parse(v).map(Set::Display),
        }),
        "position" => put!(if v == "-webkit-sticky" { Some(Set::Pos(Position::Sticky)) } else { Position::parse(v).map(Set::Pos) }),
        "float" => put!(match v {
            "inline-start" => Some(Set::Float(Float::Left)),
            "inline-end" => Some(Set::Float(Float::Right)),
            _ => Float::parse(v).map(Set::Float),
        }),
        "clear" => put!(match v {
            "inline-start" => Some(Set::Clear(Clear::Left)),
            "inline-end" => Some(Set::Clear(Clear::Right)),
            _ => Clear::parse(v).map(Set::Clear),
        }),
        "box-sizing" | "-webkit-box-sizing" | "-moz-box-sizing" => put!(Some(Set::BorderBox(v == "border-box"))),
        "width" | "inline-size" => put!(size(v).map(Set::W)),
        "height" | "block-size" => put!(size(v).map(Set::H)),
        "min-width" | "min-inline-size" => put!(size(v).map(Set::MinW)),
        "min-height" | "min-block-size" => put!(size(v).map(Set::MinH)),
        "max-width" | "max-inline-size" => put!(size(v).map(Set::MaxW)),
        "max-height" | "max-block-size" => put!(size(v).map(Set::MaxH)),
        "margin" => sides(v, |i, s| put!(len(s).map(|l| Set::M(i, l)))),
        "padding" => sides(v, |i, s| put!(size(s).map(|l| Set::P(i, l)))),
        "inset" => sides(v, |i, s| put!(len(s).map(|l| Set::Inset(i, l)))),
        "top" | "right" | "bottom" | "left" => {
            let i = side(name).unwrap();
            put!(len(v).map(|l| Set::Inset(i, l)))
        }
        "border-width" => sides(v, |i, s| put!(border_width(s).map(|l| Set::Bw(i, l)))),
        "border-color" => sides(v, |i, s| put!(color(s).map(|c| Set::Bc(i, c)))),
        "border-style" => sides(v, |i, s| {
            if i == 0 {
                out.push(Set::Dashed(matches!(s, "dashed" | "dotted")));
            }
            put!(border_style(s).map(|c| Set::Bon(i, c)))
        }),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-inline" | "border-block" | "border-inline-start"
        | "border-inline-end" | "border-block-start" | "border-block-end" => {
            let one;
            let which: &[u8] = match name.strip_prefix("border-") {
                None => &[0, 1, 2, 3],
                Some(n) => match side(n) {
                    Some(i) => {
                        one = [i];
                        &one
                    }
                    None => logical(n),
                },
            };
            let (mut w, mut on, mut c, mut dash) = (Lx::Is(Len::Px(3.0)), false, Color::Current, false);
            for x in words(v) {
                if let Some(s) = border_style(x) {
                    on = s;
                    dash = matches!(x, "dashed" | "dotted");
                } else if let Some(l) = border_width(x) {
                    w = l;
                } else if let Some(k) = color(x) {
                    c = k;
                } else {
                    return false;
                }
            }
            for i in which {
                out.extend([Set::Bw(*i, w), Set::Bon(*i, on), Set::Bc(*i, c), Set::Dashed(dash)]);
            }
            true
        }
        "border-radius" => sides(v.split('/').next().unwrap_or(v), |i, s| put!(len(s).map(|l| Set::Radius(i, l)))),
        "border-top-left-radius" | "border-start-start-radius" => put!(words(v).next().and_then(len).map(|l| Set::Radius(0, l))),
        "border-top-right-radius" | "border-start-end-radius" => put!(words(v).next().and_then(len).map(|l| Set::Radius(1, l))),
        "border-bottom-right-radius" | "border-end-end-radius" => put!(words(v).next().and_then(len).map(|l| Set::Radius(2, l))),
        "border-bottom-left-radius" | "border-end-start-radius" => put!(words(v).next().and_then(len).map(|l| Set::Radius(3, l))),
        "z-index" => put!(Some(Set::Z(eval_num(v).map(|n| n.clamp(-30000.0, 30000.0) as i16)))),
        "background-color" => put!(color(v).map(Set::Bg)),
        "background-image" | "background" => {
            // The last layer is the bottom one and carries the colour; the first image wins.
            let layers: Vec<&str> = commas(v).collect();
            let grad = layers.iter().find(|l| l.contains("gradient(") && !l.contains("url(")).and_then(|l| gradient(l));
            let url = layers.iter().find_map(|l| url_in(l));
            if name == "background" {
                let mut c = Color::Is(0);
                for w in words(layers.last().unwrap_or(&"")) {
                    if let Some(k) = color(w) {
                        c = k;
                    }
                }
                let l = layers.first().unwrap_or(&"");
                out.extend([Set::Bg(c), Set::BgSize(BgSize::Auto), Set::BgRepeat(!l.contains("no-repeat")), Set::BgPos(Lx::Is(ZERO), Lx::Is(ZERO))]);
                let mut pos = Vec::new();
                let (front, size) = slash(l);
                for w in words(front).filter(|w| matches!(*w, "center" | "top" | "bottom" | "left" | "right") || len(w).is_some_and(|x| x != Lx::Is(Len::Auto))) {
                    pos.push(w);
                }
                if let Some(z) = size {
                    let e = words(z).take(2).take_while(|w| len(w).is_some() || matches!(*w, "cover" | "contain")).last().map_or(0, |w| w.as_ptr() as usize + w.len() - z.as_ptr() as usize);
                    declare2("background-size", z[..e].trim(), out);
                }
                if let Some((x, y)) = bg_pos(pos.into_iter()) {
                    out.push(Set::BgPos(x, y));
                }
            }
            out.push(Set::Grad(grad));
            out.push(Set::BgImg(url.unwrap_or("")));
            true
        }
        "background-size" => {
            let v = commas(v).next().unwrap_or(v);
            if let Some(b) = BgSize::parse(v) {
                return put!(Some(Set::BgSize(b)));
            }
            let mut w = words(v);
            let a = w.next().and_then(len);
            let b = w.next().map_or(Some(Lx::Is(Len::Auto)), len);
            put!(a.zip(b).map(|(a, b)| Set::BgDim(a, b)))
        }
        "background-repeat" => put!(Some(Set::BgRepeat(!v.contains("no-repeat")))),
        "background-position" => put!(bg_pos(words(commas(v).next().unwrap_or(v))).map(|(x, y)| Set::BgPos(x, y))),
        "mask-image" | "-webkit-mask-image" | "mask" | "-webkit-mask" => put!(Some(Set::Mask(url_in(v).unwrap_or(if v.contains("gradient(") { "fade" } else { "" })))),
        "overflow" => {
            let mut w = words(v);
            let x = w.next().and_then(Over::parse);
            let y = w.next().map_or(x, Over::parse);
            put!(x.map(|o| Set::Over(0, o))) && put!(y.map(|o| Set::Over(1, o)))
        }
        "overflow-x" => put!(Over::parse(v).map(|o| Set::Over(0, o))),
        "overflow-y" => put!(Over::parse(v).map(|o| Set::Over(1, o))),
        "clip" => put!(Some(Set::HiddenClip(v.starts_with("rect(") && v[5..].split([' ', ',', ')']).filter(|x| !x.is_empty()).all(|x| matches!(x, "0" | "0px" | "1px"))))),
        "clip-path" => put!(Some(Set::HiddenClip(matches!(v, "inset(50%)" | "inset(100%)" | "circle(0)" | "polygon(0 0, 0 0, 0 0)")))),
        "transform" => {
            let mut x = Lx::Is(ZERO);
            let mut y = Lx::Is(ZERO);
            for f in words(v) {
                if let Some(b) = call(f, "translate").or_else(|| call(f, "translate3d")) {
                    let mut c = commas(b);
                    x = c.next().and_then(len).unwrap_or(x);
                    y = c.next().and_then(len).unwrap_or(y);
                } else if let Some(b) = call(f, "translateX") {
                    x = len(b).unwrap_or(x);
                } else if let Some(b) = call(f, "translateY") {
                    y = len(b).unwrap_or(y);
                } else if matches!(f, "scale(0)" | "scaleX(0)" | "scaleY(0)" | "scale(0,0)" | "scale(0, 0)") {
                    out.push(Set::HiddenClip(true));
                }
            }
            put!(Some(Set::Shift(x, y)))
        }
        "vertical-align" => put!(match v {
            "baseline" => Some(Set::VAlign(VAlign::Baseline)),
            "sub" => Some(Set::VAlign(VAlign::Sub)),
            "super" => Some(Set::VAlign(VAlign::Super)),
            "middle" => Some(Set::VAlign(VAlign::Middle)),
            "top" | "text-top" => Some(Set::VAlign(VAlign::Top)),
            "bottom" | "text-bottom" => Some(Set::VAlign(VAlign::Bottom)),
            _ => len(v).map(Set::VAlignLen),
        }),
        "text-overflow" => put!(Some(Set::Ellipsis(v == "ellipsis"))),
        "-webkit-line-clamp" | "line-clamp" => put!(Some(Set::Clamp(num(v).unwrap_or(0.0) as u16))),
        "aspect-ratio" => {
            let v = v.trim_start_matches("auto").trim();
            let mut p = v.split('/').map(|x| eval_num(x.trim()));
            let a = p.next().flatten();
            let b = p.next().flatten().unwrap_or(1.0);
            put!(Some(Set::Ratio(a.map_or(0.0, |a| if b > 0.0 { a / b } else { 0.0 }))))
        }
        "object-fit" => put!(Fitting::parse(v).map(Set::Fit)),
        "flex-direction" => put!(Dir::parse(v).map(Set::Dir)),
        "flex-wrap" => put!(Wrap::parse(v).map(Set::Wrap)),
        "flex-flow" => words(v).all(|w| put!(Dir::parse(w).map(Set::Dir).or_else(|| Wrap::parse(w).map(Set::Wrap)))),
        "flex-grow" => put!(eval_num(v).map(Set::Grow)),
        "flex-shrink" => put!(eval_num(v).map(Set::Shrink)),
        "flex-basis" => put!(if v == "content" { Some(Set::Basis(Lx::Is(Len::MaxC))) } else { len(v).map(Set::Basis) }),
        "flex" => {
            match v {
                "none" => out.extend([Set::Grow(0.0), Set::Shrink(0.0), Set::Basis(Lx::Is(Len::Auto))]),
                "auto" => out.extend([Set::Grow(1.0), Set::Shrink(1.0), Set::Basis(Lx::Is(Len::Auto))]),
                _ => {
                    let mut n = 0;
                    out.extend([Set::Grow(1.0), Set::Shrink(1.0), Set::Basis(Lx::Is(ZERO))]);
                    for w in words(v) {
                        if let Some(k) = eval_num(w).filter(|_| n < 2) {
                            out.push(if n == 0 { Set::Grow(k) } else { Set::Shrink(k) });
                            n += 1;
                        } else if let Some(l) = len(w) {
                            out.push(Set::Basis(l));
                        } else {
                            return false;
                        }
                    }
                }
            }
            true
        }
        "order" => put!(eval_num(v).map(|n| Set::Order(n as i16))),
        "justify-content" => put!(al(v).map(Set::Justify)),
        "align-items" => put!(al(v).map(Set::Align)),
        "align-content" => put!(al(v).map(Set::ContentAl)),
        "align-self" => put!(al(v).map(Set::SelfAl)),
        "justify-items" => put!(al(v).map(Set::JItems)),
        "justify-self" => put!(al(v).map(Set::JSelf)),
        "place-items" | "place-content" | "place-self" => {
            let mut w = words(v);
            let a = w.next().and_then(al);
            let b = w.next().map_or(a, al);
            let Some((a, b)) = a.zip(b) else { return false };
            out.extend(match name {
                "place-items" => [Set::Align(a), Set::JItems(b)],
                "place-content" => [Set::ContentAl(a), Set::Justify(b)],
                _ => [Set::SelfAl(a), Set::JSelf(b)],
            });
            true
        }
        "gap" | "grid-gap" => {
            let mut w = words(v);
            let r = w.next().and_then(len);
            let c = w.next().map_or(r, len);
            put!(r.map(|l| Set::Gap(0, l))) && put!(c.map(|l| Set::Gap(1, l)))
        }
        "row-gap" | "grid-row-gap" => put!(len(v).map(|l| Set::Gap(0, l))),
        "column-gap" | "grid-column-gap" => put!(len(v).map(|l| Set::Gap(1, l))),
        "grid-template-columns" => put!(Some(Set::Cols(v))),
        "grid-template-rows" => put!(Some(Set::Rows(v))),
        "grid-template-areas" => put!(Some(Set::Areas(v))),
        "grid-auto-rows" => put!(Some(Set::AutoRows(v))),
        "grid-auto-columns" => put!(Some(Set::AutoCols(v))),
        "grid-auto-flow" => put!(Some(Set::FlowCol(v.starts_with("column")))),
        "grid-template" | "grid" => {
            if v == "none" {
                out.extend([Set::Cols("none"), Set::Rows("none"), Set::Areas("none")]);
                return true;
            }
            if v.contains("auto-flow") {
                return false;
            }
            let (r, c) = v.rsplit_once('/').map_or((v, ""), |(r, c)| (r.trim(), c.trim()));
            // The strings are the areas; what stands between them are row sizes.
            out.push(Set::Areas(if r.contains(['"', '\'']) { r } else { "none" }));
            out.push(Set::Rows(r));
            out.push(Set::Cols(c));
            true
        }
        "grid-column" | "grid-row" => {
            let k = if name == "grid-column" { 0 } else { 2 };
            let mut p = v.split('/').map(str::trim);
            let a = p.next().unwrap_or("auto");
            let b = p.next();
            out.push(Set::Place(k, Some(a)));
            // A lone name covers the area of that name.
            out.push(Set::Place(k + 1, b.or(if a.as_bytes().first().is_some_and(|c| c.is_ascii_alphabetic()) && !a.starts_with("span") { Some(a) } else { None })));
            true
        }
        "grid-column-start" => put!(Some(Set::Place(0, Some(v)))),
        "grid-column-end" => put!(Some(Set::Place(1, Some(v)))),
        "grid-row-start" => put!(Some(Set::Place(2, Some(v)))),
        "grid-row-end" => put!(Some(Set::Place(3, Some(v)))),
        "grid-area" => {
            let p: Vec<&str> = v.split('/').map(str::trim).collect();
            let get = |i: usize| p.get(i).copied();
            let named = |i: usize| p.get(i).copied().or(Some(p[0]).filter(|a| p.len() == 1 && a.as_bytes().first().is_some_and(|c| c.is_ascii_alphabetic())));
            out.extend([Set::Place(2, get(0)), Set::Place(0, named(1)), Set::Place(3, named(2)), Set::Place(1, named(3))]);
            true
        }
        "table-layout" => put!(Some(Set::FixedTable(v == "fixed"))),
        "column-width" => put!(len(v).map(Set::Columns)),
        "columns" => put!(words(v).find_map(|w| len(w).filter(|l| *l != Lx::Is(Len::Auto))).map(Set::Columns)),
        "content" => put!(Some(Set::Content(v))),
        "color-scheme" => put!(Some(Set::DarkOk(v.contains("dark")))),
        "text-shadow" | "box-shadow" | "cursor" | "transition" | "animation" | "container-type" | "will-change" | "outline" | "user-select"
        | "backdrop-filter" | "filter" => true,
        _ => {
            if let Some(n) = name.strip_prefix("margin-") {
                return match side(n) {
                    Some(i) => put!(len(v).map(|l| Set::M(i, l))),
                    None => two(v, logical(n), &|i, s| len(s).map(|l| Set::M(i, l)), out),
                };
            }
            if let Some(n) = name.strip_prefix("padding-") {
                return match side(n) {
                    Some(i) => put!(size(v).map(|l| Set::P(i, l))),
                    None => two(v, logical(n), &|i, s| size(s).map(|l| Set::P(i, l)), out),
                };
            }
            if let Some(n) = name.strip_prefix("inset-") {
                return two(v, logical(n), &|i, s| len(s).map(|l| Set::Inset(i, l)), out);
            }
            if let Some((s, what)) = name.strip_prefix("border-").and_then(|n| n.rsplit_once('-')) {
                let one = side(s).map(|i| [i]);
                let which = one.as_ref().map_or(logical(s), |o| &o[..]);
                return match what {
                    "width" => two(v, which, &|i, s| border_width(s).map(|l| Set::Bw(i, l)), out),
                    "color" => two(v, which, &|i, s| color(s).map(|l| Set::Bc(i, l)), out),
                    "style" => two(v, which, &|i, s| border_style(s).map(|l| Set::Bon(i, l)), out),
                    _ => false,
                };
            }
            false
        }
    }
}

fn marker(v: &str) -> Marker {
    match v {
        "lower-latin" => Marker::LowerAlpha,
        "upper-latin" => Marker::UpperAlpha,
        _ => Marker::parse(v).unwrap_or(if v.starts_with(['"', '\'']) { Marker::None } else { Marker::Disc }),
    }
}

fn bg_pos<'a>(v: impl Iterator<Item = &'a str>) -> Option<(Lx<'a>, Lx<'a>)> {
    let mut x = None;
    let mut y = None;
    let mut mid = 0;
    for w in v {
        match w {
            "left" => x = Some(Lx::Is(ZERO)),
            "right" => x = Some(Lx::Is(Len::Pct(100.0))),
            "top" => y = Some(Lx::Is(ZERO)),
            "bottom" => y = Some(Lx::Is(Len::Pct(100.0))),
            "center" => mid += 1,
            _ => {
                let l = len(w)?;
                if x.is_none() && mid == 0 { x = Some(l) } else { y = Some(l) }
            }
        }
    }
    if x.is_none() && y.is_none() && mid == 0 {
        return None;
    }
    let c = Lx::Is(Len::Pct(50.0));
    Some((x.unwrap_or(c), y.unwrap_or(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const U: Units = Units { em: 10.0, rem: 16.0, vw: 1000.0, vh: 500.0 };

    #[test]
    fn colours() {
        let c = |s| color(s).map(|c| if let Color::Is(c) = c { c } else { 1 });
        assert_eq!(c("#fff"), Some(0xFFFF_FFFF));
        assert_eq!(c("#12345678"), Some(0x7812_3456));
        assert_eq!(c("rgb(255 0 0 / 50%)"), Some(0x80FF_0000));
        assert_eq!(c("rgba(0,0,255,.5)"), Some(0x8000_00FF));
        assert_eq!(c("hsl(120, 100%, 25%)"), Some(0xFF00_8000));
        assert_eq!(c("RebeccaPurple"), Some(0xFF66_3399));
        assert_eq!(c("color-mix(in srgb, #fff 50%, #000)"), Some(0xFF80_8080));
        assert_eq!(c("oklch(1 0 0)"), Some(0xFFFF_FFFF));
        assert_eq!(c("solid"), None);
        assert_eq!(c("currentColor"), Some(1));
    }

    #[test]
    fn sizes_are_not_negative() {
        assert!(size("-1px").is_none() && size("-.5em").is_none() && border_width("-3px").is_none());
        assert!(size("-0px").is_some() && size("1px").is_some() && len("-1px").is_some() && size("calc(1px - 2px)").is_some());
    }

    #[test]
    fn lengths() {
        let l = |s| len(s).map(|l| l.get(&U));
        assert_eq!(l("1.5em"), Some(Len::Px(15.0)));
        assert_eq!(l("10vw"), Some(Len::Px(100.0)));
        assert_eq!(l("calc(100% - (2 * 1rem))"), Some(Len::Mix(-32.0, 100.0)));
        assert_eq!(l("min(100%, 600px)"), Some(Len::Min(600.0, 100.0)));
        assert_eq!(l("clamp(1rem, 5vw, 30px)"), Some(Len::Px(30.0)));
        assert_eq!(l("5"), None);
        assert_eq!(l("bogus"), None);
        assert_eq!(l("calc(1px + )"), Some(Len::Auto));
    }

    #[test]
    fn shorthands() {
        let mut o = Vec::new();
        assert!(declare("margin", "1px auto", &mut o));
        assert_eq!(o[1], Set::M(1, Lx::Is(Len::Auto)));
        assert_eq!(o[2], Set::M(2, Lx::Is(Len::Px(1.0))));
        o.clear();
        assert!(declare("font", "italic 700 12px/1.5 \"A B\", serif", &mut o));
        assert!(o.contains(&Set::Family("\"A B\", serif")) && o.contains(&Set::LhNum(1.5)) && o.contains(&Set::Weight(700)));
        o.clear();
        assert!(!declare("margin", "1px red", &mut o));
        assert!(o.is_empty());
        assert!(declare("background", "url('a b.png') no-repeat center / 10px 20px, #fff", &mut o));
        assert!(o.contains(&Set::BgImg("a b.png")) && o.contains(&Set::Bg(Color::Is(0xFFFF_FFFF))));
        o.clear();
        assert!(declare("border-bottom", "1px solid rgb(1, 2, 3)", &mut o));
        assert_eq!(o.len(), 4);
    }
}
