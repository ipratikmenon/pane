//! Flex, grid and tables: items are laid out where the tape stands and then moved into place.

use super::*;

/// An item of a flex or grid box.
struct It {
    kid: Kid,
    st: &'static Style,
    /// Margins; `None` is `auto`.
    m: [Option<f32>; 4],
    min: f32,
    max: f32,
    /// Main size without margins.
    size: f32,
    h: f32,
    base: f32,
    deco: usize,
    at: (Mark, Mark),
    frozen: bool,
}

impl It {
    fn mx(&self) -> f32 {
        self.m[1].unwrap_or(0.0) + self.m[3].unwrap_or(0.0)
    }
    fn my(&self) -> f32 {
        self.m[0].unwrap_or(0.0) + self.m[2].unwrap_or(0.0)
    }
}

/// Space before the first item and between items.
fn spread(al: Al, free: f32, n: usize) -> (f32, f32) {
    let n = n as f32;
    match al {
        Al::End => (free, 0.0),
        Al::Center => (free / 2.0, 0.0),
        _ if free <= 0.0 => (0.0, 0.0),
        Al::Between if n > 1.0 => (0.0, free / (n - 1.0)),
        Al::Around => (free / n / 2.0, free / n),
        Al::Evenly => (free / (n + 1.0), free / (n + 1.0)),
        _ => (0.0, 0.0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tr {
    Fix(f32),
    Auto,
    Min,
    Max,
    Fr(f32),
    /// A fixed least size, and `fr` above it.
    From(f32, f32),
}

#[derive(Clone)]
struct Cell {
    node: u32,
    r: usize,
    c: usize,
    rs: usize,
    cs: usize,
}

struct Grid {
    cols: usize,
    /// Row element, or `NIL` for rows only made by spans.
    rows: Vec<u32>,
    cells: Vec<Cell>,
    captions: Vec<u32>,
}

impl<'a> Lay<'a> {
    fn items(&mut self, n: u32, w: f32, x: f32, y: f32) -> Vec<It> {
        let me = self.st.of[n as usize];
        // Text of its own takes a plain style; it lives as long as the styles do.
        let mut v = Vec::new();
        for kid in self.kids(n, true) {
            let st: &Style = match &kid {
                Kid::Box(k) => {
                    if self.is_out(*k) {
                        self.abs.push(Pend { node: *k, x, y, link: self.link });
                        continue;
                    }
                    self.style(*k)
                }
                Kid::Run(_) => plain(),
            };
            let _ = me;
            // SAFETY: styles belong to `Styled`, borrowed for `'a`; items never leave this call.
            let st: &'static Style = unsafe { std::mem::transmute::<&Style, &'static Style>(st) };
            let m = st.m.map(|m| m.of(Some(w)));
            let mk = self.mark();
            v.push(It { kid, st, m, min: 0.0, max: f32::MAX, size: 0.0, h: 0.0, base: 0.0, deco: 0, at: (mk, mk), frozen: false });
        }
        v.sort_by_key(|i| i.st.order);
        v
    }

    fn make(&mut self, it: &mut It, me: u32, w: f32, want: Option<f32>, cbh: Option<f32>) {
        let s = self.mark();
        match &it.kid {
            Kid::Box(n) => {
                let o = self.boxed(*n, 0.0, 0.0, w, want, cbh, &mut Flow::default());
                it.h = o.h;
                it.base = o.base.unwrap_or(o.h);
                it.deco = o.deco;
            }
            Kid::Run(r) => {
                let (h, b, _) = self.lines(r, me, 0.0, 0.0, w, &mut Flow::default(), false);
                it.h = h;
                it.base = b.unwrap_or(h);
                it.deco = 0;
            }
        }
        it.at = (s, self.mark());
    }

    /// Whether giving it more height changes more than its background.
    fn minds_height(&mut self, it: &It) -> bool {
        let Kid::Box(n) = it.kid else { return false };
        let s = it.st;
        let pct = |l: Len| matches!(l, Len::Pct(_));
        let col = matches!(s.dir, Dir::Column | Dir::ColumnReverse);
        match s.display {
            Display::Flex | Display::InlineFlex => {
                if col && !matches!(s.justify, Al::Normal | Al::Start) || !col && !matches!(s.align, Al::Start | Al::Baseline) {
                    return true;
                }
            }
            Display::Grid | Display::InlineGrid => return true,
            _ => {}
        }
        self.doc.kids(n).any(|k| {
            self.doc.n(k).tag != a::TEXT && {
                let k = self.style(k);
                pct(k.h) || pct(k.minh) || (col && (k.grow > 0.0 || k.m[0].is_auto() || k.m[2].is_auto()))
            }
        })
    }

    fn taller(&mut self, it: &mut It, me: u32, w: f32, h: f32) {
        if h <= it.h + 0.5 {
            return;
        }
        // Each redo may cause more inside it: a page full of nested ones gets the cheap way.
        if self.redo < 3000 && self.minds_height(it) {
            self.redo += 1;
            let (s, e) = it.at;
            self.void(s, e);
            self.make(it, me, w, Some(h), Some(h));
        } else {
            self.stretch(it.at.0, it.deco, h);
            it.h = h;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn flex(&mut self, n: u32, s: &Style, x: f32, y: f32, w: f32, ch: Option<f32>, least: Option<f32>) -> (f32, Option<f32>) {
        let me = self.st.of[n as usize];
        let mut its = self.items(n, w, x, y);
        if its.is_empty() {
            return (0.0, None);
        }
        let row = matches!(s.dir, Dir::Row | Dir::RowReverse);
        let gap = s.gap[usize::from(row)].px(w);
        if !row {
            return self.flex_col(s, me, x, y, w, ch, least, its, gap);
        }
        for it in &mut its {
            let (lo, hi) = self.kid_mm(&it.kid, me);
            let mpx = if matches!(it.kid, Kid::Box(_)) { it.st.m[1].px(0.0) + it.st.m[3].px(0.0) } else { 0.0 };
            let (lo, hi) = ((lo - mpx).max(0.0), (hi - mpx).max(0.0));
            let st = it.st;
            let e = self.edges(st, w);
            let add = if st.border_box { 0.0 } else { e };
            it.size = match st.basis {
                Len::Auto => match (&it.kid, st.w) {
                    (_, Len::Auto) => hi,
                    (Kid::Box(k), _) => self.width_in(*k, w, w, false),
                    _ => hi,
                },
                Len::MaxC | Len::Fit => hi,
                Len::MinC => lo,
                b => (b.px(w) + add).max(e),
            };
            it.max = st.maxw.of(Some(w)).map_or(f32::MAX, |m| (m + add).max(e));
            it.min = match st.minw {
                Len::Auto => {
                    if st.over[0] != Over::Visible {
                        0.0
                    } else {
                        // Its content must fit, but a size it asked for is enough.
                        st.w.of(Some(w)).map_or(lo, |v| lo.min((v + add).max(e))).min(it.max)
                    }
                }
                Len::MinC => lo,
                Len::MaxC => hi,
                m => (m.px(w) + add).max(0.0),
            };
        }
        // Into lines.
        let mut lines: Vec<Vec<It>> = vec![Vec::new()];
        let mut used = 0.0;
        for it in its {
            let need = it.size.clamp(it.min, it.max.max(it.min)) + it.mx();
            let cur = lines.last_mut().unwrap();
            if s.wrap != Wrap::No && !cur.is_empty() && used + gap + need > w + 0.1 {
                lines.push(vec![it]);
                used = need;
            } else {
                used += need + if cur.is_empty() { 0.0 } else { gap };
                cur.push(it);
            }
        }
        if s.wrap == Wrap::Reverse {
            lines.reverse();
        }
        let single = lines.len() == 1;
        let rgap = s.gap[0].px(w);
        let mut at = y;
        let mut first = None;
        let count = lines.len();
        for (li, line) in lines.iter_mut().enumerate() {
            let gaps = gap * (line.len() - 1) as f32;
            let outer: f32 = line.iter().map(|i| i.mx()).sum::<f32>() + gaps;
            let hyp: f32 = line.iter().map(|i| i.size.clamp(i.min, i.max.max(i.min))).sum();
            let grow = hyp + outer < w;
            // Share what is left, again and again while some reach a limit.
            for _ in 0..line.len() + 1 {
                let taken: f32 = line.iter().map(|i| if i.frozen { i.h } else { i.size }).sum();
                let free = w - outer - taken;
                let sum: f32 = line.iter().filter(|i| !i.frozen).map(|i| if grow { i.st.grow } else { i.st.shrink * i.size }).sum();
                let free = if grow && sum < 1.0 { free * sum } else { free };
                let mut hit = false;
                let mut over = 0.0;
                for i in line.iter_mut().filter(|i| !i.frozen) {
                    let k = if grow { i.st.grow } else { i.st.shrink * i.size };
                    let t = i.size + if sum > 0.0 && (free > 0.0) == grow { free * k / sum } else { 0.0 };
                    i.h = t.clamp(i.min, i.max.max(i.min));
                    over += i.h - t;
                    hit |= i.h != t;
                }
                if !hit {
                    break;
                }
                // Those at the limit that caused the largest error keep their size.
                for i in line.iter_mut().filter(|i| !i.frozen) {
                    let at_min = i.h <= i.min;
                    let at_max = i.h >= i.max;
                    if over == 0.0 || (over > 0.0 && at_min) || (over < 0.0 && at_max) {
                        i.frozen = true;
                    }
                }
            }
            let mut cross = 0f32;
            let mut asc = 0f32;
            let mut desc = 0f32;
            let def = ch.filter(|_| single);
            for i in line.iter_mut() {
                i.size = i.h;
                let al = if i.st.self_al == Al::Auto { s.align } else { i.st.self_al };
                let fill = matches!(al, Al::Stretch | Al::Normal) && i.st.h.is_auto() && i.m[0].is_some() && i.m[2].is_some() && !self.is_pic(i);
                let want = def.filter(|_| fill).map(|h| (h - i.my()).max(0.0));
                self.make(i, me, i.size, want, ch);
                cross = cross.max(i.h + i.my());
                if al == Al::Baseline {
                    asc = asc.max(i.base + i.m[0].unwrap_or(0.0));
                    desc = desc.max(i.h - i.base + i.m[2].unwrap_or(0.0));
                }
            }
            cross = cross.max(asc + desc);
            if let Some(h) = def {
                cross = h;
            } else if single {
                cross = cross.max(least.unwrap_or(0.0));
            }
            let used: f32 = line.iter().map(|i| i.size).sum::<f32>() + outer;
            let free = w - used;
            let autos = line.iter().map(|i| usize::from(i.m[1].is_none()) + usize::from(i.m[3].is_none())).sum::<usize>();
            let (mut px, between) = if autos > 0 && free > 0.0 { (0.0, 0.0) } else { spread(s.justify, free, line.len()) };
            let each = if autos > 0 { free.max(0.0) / autos as f32 } else { 0.0 };
            if s.dir == Dir::RowReverse {
                line.reverse();
                if autos == 0 && matches!(s.justify, Al::Normal | Al::Start) {
                    px = free;
                } else if s.justify == Al::End {
                    px = 0.0;
                }
            }
            for i in line.iter_mut() {
                px += i.m[3].unwrap_or(each);
                let al = if i.st.self_al == Al::Auto { s.align } else { i.st.self_al };
                let room = cross - i.my();
                let dy = match al {
                    _ if i.m[0].is_none() && i.m[2].is_none() => (room - i.h) / 2.0,
                    _ if i.m[0].is_none() => room - i.h,
                    Al::Center => (room - i.h) / 2.0,
                    Al::End => room - i.h,
                    Al::Baseline => asc - i.base - i.m[0].unwrap_or(0.0),
                    Al::Stretch | Al::Normal if i.st.h.is_auto() && !self.is_pic(i) => {
                        let sz = i.size;
                        self.taller(i, me, sz, room);
                        0.0
                    }
                    _ => 0.0,
                };
                let top = at + i.m[0].unwrap_or(0.0) + dy;
                self.shift_part(i.at.0, i.at.1, x + px, top);
                first = first.or(Some(top + i.base - y));
                px += i.size + i.m[1].unwrap_or(each) + gap + between;
            }
            at += cross + if li + 1 < count { rgap } else { 0.0 };
        }
        (at - y, first)
    }

    fn is_pic(&self, i: &It) -> bool {
        matches!(i.kid, Kid::Box(n) if self.is_replaced(n))
    }

    #[allow(clippy::too_many_arguments)]
    fn flex_col(&mut self, s: &Style, me: u32, x: f32, y: f32, w: f32, ch: Option<f32>, least: Option<f32>, mut its: Vec<It>, gap: f32) -> (f32, Option<f32>) {
        let mut sum = gap * (its.len() - 1) as f32;
        for i in &mut its {
            let al = if i.st.self_al == Al::Auto { s.align } else { i.st.self_al };
            let room = w - i.mx();
            let fill = matches!(al, Al::Stretch | Al::Normal) && i.m[1].is_some() && i.m[3].is_some();
            i.size = match i.kid {
                Kid::Box(k) => self.width_in(k, w, room, fill && !self.is_replaced(k)),
                Kid::Run(ref r) => {
                    let (a, b) = self.run_mm(r, me);
                    if fill { room } else { b.min(room).max(a) }
                }
            };
            let e = i.st.p[0].px(w) + i.st.p[2].px(w) + i.st.border(0) + i.st.border(2);
            let want = i.st.basis.of(ch).filter(|b| *b > 0.0).map(|b| b + if i.st.border_box { 0.0 } else { e });
            let sz = i.size;
            self.make(i, me, sz, want, ch);
            sum += i.h + i.my();
        }
        let goal = ch.or(least.filter(|l| *l > sum));
        let free = goal.map_or(0.0, |g| g - sum);
        let grow: f32 = its.iter().map(|i| i.st.grow).sum();
        let mut left = free;
        if free > 0.5 && grow > 0.0 {
            for i in &mut its {
                if i.st.grow > 0.0 {
                    let h = i.h + free * i.st.grow / grow.max(1.0);
                    let h = i.st.maxh.of(ch).map_or(h, |m| h.min(m));
                    let sz = i.size;
                    left -= h - i.h;
                    self.taller(i, me, sz, h);
                }
            }
        }
        let autos = its.iter().map(|i| usize::from(i.m[0].is_none()) + usize::from(i.m[2].is_none())).sum::<usize>();
        let (mut at, between) = if autos > 0 && left > 0.0 { (0.0, 0.0) } else { spread(s.justify, left.max(0.0), its.len()) };
        let each = if autos > 0 { left.max(0.0) / autos as f32 } else { 0.0 };
        if s.dir == Dir::ColumnReverse {
            its.reverse();
        }
        let mut first = None;
        let mut end = 0.0;
        for i in &its {
            at += i.m[0].unwrap_or(each);
            let al = if i.st.self_al == Al::Auto { s.align } else { i.st.self_al };
            let room = w - i.mx();
            let dx = match al {
                _ if i.m[1].is_none() && i.m[3].is_none() => ((room - i.size) / 2.0).max(0.0),
                _ if i.m[3].is_none() => room - i.size,
                Al::Center => (room - i.size) / 2.0,
                Al::End => room - i.size,
                _ => 0.0,
            };
            self.shift_part(i.at.0, i.at.1, x + dx + i.m[3].unwrap_or(0.0), y + at);
            first = first.or(Some(at + i.base));
            at += i.h + i.m[2].unwrap_or(each);
            end = at;
            at += gap + between;
        }
        (goal.unwrap_or(end).max(end), first)
    }

    // ---- grid ----

    /// Reads a track list. Names of lines go to `names`.
    fn tracks(&self, src: u32, s: &Style, room: Option<f32>, gap: f32, names: &mut Vec<(String, usize)>) -> Vec<Tr> {
        let u = Units { em: s.size, rem: self.st.list[self.st.of[0] as usize].size, vw: self.env.w, vh: self.env.h };
        let one = |t: &str| -> Option<Tr> {
            Some(match t {
                "auto" => Tr::Auto,
                "min-content" => Tr::Min,
                "max-content" => Tr::Max,
                _ if t.ends_with("fr") && t[..t.len() - 2].parse::<f32>().is_ok() => Tr::Fr(t[..t.len() - 2].parse().unwrap()),
                _ => {
                    if let Some(b) = call(t, "minmax") {
                        let mut p = commas(b);
                        let (lo, hi) = (p.next()?, p.next()?);
                        let lo = len(lo).and_then(|l| l.get(&u).of(room));
                        if let Some(f) = hi.strip_suffix("fr").and_then(|f| f.parse::<f32>().ok()) {
                            return Some(match lo {
                                Some(l) => Tr::From(l, f),
                                None => Tr::Fr(f),
                            });
                        }
                        let hi = len(hi).and_then(|l| l.get(&u).of(room));
                        return Some(match (lo, hi) {
                            // Between two fixed sizes the larger one is taken when there is room.
                            (Some(l), Some(h)) => Tr::Fix(h.min(room.unwrap_or(h)).max(l)),
                            (Some(l), None) => Tr::From(l, 0.0),
                            _ => Tr::Auto,
                        });
                    }
                    if call(t, "fit-content").is_some() {
                        return Some(Tr::Auto);
                    }
                    match len(t)?.get(&u) {
                        l @ (Len::Px(_) | Len::Pct(_) | Len::Mix(..) | Len::Min(..) | Len::Max(..)) => l.of(room).map_or(Tr::Auto, Tr::Fix),
                        _ => Tr::Auto,
                    }
                }
            })
        };
        let mut out = Vec::new();
        // Strings may stand right against what follows them.
        let text = self.st.strs.get(src);
        let mut apart = String::new();
        let mut open = false;
        for c in text.chars().filter(|_| text.contains(['"', '\''])) {
            let q = matches!(c, '"' | '\'');
            if q && !open {
                apart.push(' ');
            }
            apart.push(c);
            if q && open {
                apart.push(' ');
            }
            open ^= q;
        }
        for t in words(if apart.is_empty() { text } else { &apart }) {
            if t.starts_with('[') {
                for n in t.trim_matches(['[', ']']).split_whitespace() {
                    names.push((n.into(), out.len()));
                }
            } else if t.starts_with(['"', '\'']) {
                // Rows of a `grid-template`: each string is a row, sized by what follows it.
                out.push(Tr::Auto);
            } else if let Some(b) = call(t, "repeat") {
                let (n, list) = b.split_once(',').unwrap_or(("1", b));
                let mut part = Vec::new();
                let mut inner = Vec::new();
                for t in words(list) {
                    if t.starts_with('[') {
                        inner.extend(t.trim_matches(['[', ']']).split_whitespace().map(|n| (n.to_string(), part.len())));
                    } else {
                        part.extend(one(t));
                    }
                }
                let n = match n.trim() {
                    "auto-fill" | "auto-fit" => {
                        let w: f32 = part.iter().map(|t| if let Tr::Fix(l) | Tr::From(l, _) = t { l.max(1.0) } else { 100.0 }).sum::<f32>() + gap * part.len() as f32;
                        ((room.unwrap_or(w) + gap) / w.max(1.0)).floor().max(1.0) as usize
                    }
                    n => n.parse().unwrap_or(1),
                };
                for _ in 0..n.min(200) {
                    names.extend(inner.iter().map(|(s, i)| (s.clone(), i + out.len())));
                    out.extend(&part);
                }
            } else if let Some(t) = one(t) {
                let after_string = matches!(out.last(), Some(Tr::Auto)) && self.st.strs.get(src).contains(['"', '\'']);
                if after_string {
                    *out.last_mut().unwrap() = t;
                } else {
                    out.push(t);
                }
            }
        }
        out.truncate(500);
        out
    }

    pub(super) fn grid_mm(&mut self, n: u32, s: &Style) -> (f32, f32) {
        let me = self.st.of[n as usize];
        let t = self.tracks(s.cols, s, None, 0.0, &mut Vec::new());
        let (mut lo, mut hi, mut all) = (0f32, 0f32, 0f32);
        for k in self.kids(n, true) {
            if matches!(k, Kid::Box(b) if self.is_out(b)) {
                continue;
            }
            let (a, b) = self.kid_mm(&k, me);
            lo = lo.max(a);
            hi = hi.max(b);
            all += b;
        }
        let gaps = s.gap[1].px(0.0) * t.len().saturating_sub(1) as f32;
        let fixed: f32 = t.iter().map(|t| if let Tr::Fix(p) | Tr::From(p, _) = t { *p } else { 0.0 }).sum();
        let free = t.iter().filter(|t| !matches!(t, Tr::Fix(_))).count() as f32;
        if t.is_empty() {
            return if s.flow_col { (lo, all) } else { (lo, hi) };
        }
        (fixed.max(if free > 0.0 { lo } else { 0.0 }) + gaps, fixed + free * hi + gaps)
    }

    pub(super) fn grid(&mut self, n: u32, s: &Style, x: f32, y: f32, w: f32, ch: Option<f32>) -> (f32, Option<f32>) {
        let me = self.st.of[n as usize];
        let mut its = self.items(n, w, x, y);
        if its.is_empty() {
            return (0.0, None);
        }
        let (rg, cg) = (s.gap[0].px(w), s.gap[1].px(w));
        let (mut cn, mut rn) = (Vec::new(), Vec::new());
        let mut cols = self.tracks(s.cols, s, Some(w), cg, &mut cn);
        let mut rows = self.tracks(s.rows, s, ch, rg, &mut rn);
        // Named areas also name the lines around them.
        let src = self.st.strs.get(s.areas).to_string();
        let map: Vec<Vec<&str>> = src.split(['"', '\'']).skip(1).step_by(2).map(area_names).collect();
        for (r, line) in map.iter().enumerate() {
            for (c, name) in line.iter().enumerate() {
                if name.starts_with('.') {
                    continue;
                }
                let first = r == 0 || map[r - 1].get(c) != Some(name);
                let left = c == 0 || line[c - 1] != *name;
                if first && left {
                    let (mut c1, mut r1) = (c, r);
                    while line.get(c1) == Some(name) {
                        c1 += 1;
                    }
                    while map.get(r1).and_then(|l| l.get(c)) == Some(name) {
                        r1 += 1;
                    }
                    cn.extend([(format!("{name}-start"), c), (format!("{name}-end"), c1)]);
                    rn.extend([(format!("{name}-start"), r), (format!("{name}-end"), r1)]);
                }
            }
            while cols.len() < line.len() {
                cols.push(Tr::Auto);
            }
        }
        let explicit = (cols.len(), rows.len().max(map.len()));
        // Where each item goes: start (if fixed) and span.
        let strs = &self.st.strs;
        let find = |l: Line, end: bool, names: &[(String, usize)], n: usize| -> Option<usize> {
            match l {
                Line::At(k) if k > 0 => Some(k as usize - 1),
                Line::At(k) if k < 0 => Some((n as i32 + 1 + k as i32).max(0) as usize),
                Line::Name(s) => {
                    let s = strs.get(s);
                    let full = format!("{s}-{}", if end { "end" } else { "start" });
                    names.iter().find(|x| x.0 == full).or_else(|| names.iter().find(|x| x.0 == s)).map(|x| x.1)
                }
                _ => None,
            }
        };
        let place = |st: &Style, k: usize, names: &[(String, usize)], n: usize| -> (Option<usize>, usize) {
            let (a, b) = (st.place[k], st.place[k + 1]);
            let (s, e) = (find(a, false, names, n), find(b, true, names, n));
            let span = |l| if let Line::Span(n) = l { Some(n as usize) } else { None };
            match (s, e) {
                (Some(s), Some(e)) if e > s => (Some(s), e - s),
                (Some(s), Some(e)) if e < s => (Some(e), s - e),
                (Some(s), _) => (Some(s), span(b).unwrap_or(1)),
                (None, Some(e)) => {
                    let n = span(a).unwrap_or(1);
                    (Some(e.saturating_sub(n)), n.min(e.max(1)))
                }
                _ => (None, span(a).or(span(b)).unwrap_or(1)),
            }
        };
        let mut used: Vec<Vec<bool>> = Vec::new();
        let mut spots: Vec<[usize; 4]> = vec![[0; 4]; its.len()];
        let wants: Vec<_> = its.iter().map(|i| (place(i.st, 0, &cn, explicit.0), place(i.st, 2, &rn, explicit.1))).collect();
        let mut nc = explicit.0.max(1);
        for (c, _) in &wants {
            nc = nc.max(c.0.unwrap_or(0) + c.1.min(300)).min(500);
        }
        if s.flow_col && explicit.0 == 0 {
            // Everything beside each other.
            nc = nc.max(its.len().div_ceil(explicit.1.max(1)));
        }
        let free = |used: &Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize| (r..r + rs).all(|r| used.get(r).is_none_or(|l| l[c..c + cs].iter().all(|u| !u)));
        let take = |used: &mut Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize| {
            while used.len() < r + rs {
                used.push(vec![false; nc]);
            }
            used[r..r + rs].iter_mut().for_each(|l| l[c..c + cs].fill(true));
        };
        let mut order: Vec<usize> = (0..its.len()).collect();
        // Fixed ones first, then those with a row, then the rest.
        order.sort_by_key(|i| match (wants[*i].0 .0, wants[*i].1 .0) {
            (Some(_), Some(_)) => 0,
            (None, Some(_)) => 1,
            _ => 2,
        });
        let (mut cr, mut cc) = (0, 0);
        for i in order {
            let ((c, cs), (r, rs)) = wants[i];
            let (cs, rs) = (cs.clamp(1, nc), rs.clamp(1, 300));
            let c = c.map(|c| c.min(nc - cs));
            let r = r.map(|r| r.min(2000));
            let spot = match (r, c) {
                (Some(r), Some(c)) => (r, c),
                (Some(r), None) => (r, (0..=nc - cs).find(|c| free(&used, r, *c, rs, cs)).unwrap_or(0)),
                (None, Some(c)) => {
                    if c < cc {
                        cr += 1;
                    }
                    while !free(&used, cr, c, rs, cs) {
                        cr += 1;
                    }
                    cc = c + cs;
                    (cr, c)
                }
                (None, None) if s.flow_col && explicit.1 > 0 => {
                    let nr = explicit.1;
                    let mut at = (0, 0);
                    'o: for c in 0..=nc - cs {
                        for r in 0..nr.saturating_sub(rs) + 1 {
                            if free(&used, r, c, rs, cs) {
                                at = (r, c);
                                break 'o;
                            }
                        }
                    }
                    at
                }
                (None, None) => loop {
                    if cc + cs > nc {
                        cc = 0;
                        cr += 1;
                    }
                    if free(&used, cr, cc, rs, cs) {
                        cc += cs;
                        break (cr, cc - cs);
                    }
                    cc += 1;
                },
            };
            take(&mut used, spot.0, spot.1, rs, cs);
            spots[i] = [spot.0, spot.1, rs, cs];
        }
        let nr = used.len().max(rows.len());
        let ac = self.tracks(s.auto_cols, s, Some(w), cg, &mut Vec::new());
        let ar = self.tracks(s.auto_rows, s, ch, rg, &mut Vec::new());
        while cols.len() < nc {
            cols.push(ac.first().copied().unwrap_or(Tr::Auto));
        }
        while rows.len() < nr {
            rows.push(ar.first().copied().unwrap_or(Tr::Auto));
        }

        // Column widths.
        let mms: Vec<(f32, f32)> = its.iter().map(|i| self.kid_mm(&i.kid, me)).collect();
        let mut lo: Vec<f32> = cols.iter().map(|t| if let Tr::Fix(p) | Tr::From(p, _) = t { *p } else { 0.0 }).collect();
        let mut hi = lo.clone();
        for (i, sp) in spots.iter().enumerate() {
            // Items that hide or scroll their overflow do not force a column wider.
            let least = if its[i].st.over[0] != Over::Visible || its[i].st.minw == ZERO { 0.0 } else { mms[i].0 };
            if sp[3] == 1 {
                let c = sp[1];
                if matches!(cols[c], Tr::Auto | Tr::Min | Tr::Max | Tr::Fr(_)) {
                    lo[c] = lo[c].max(if cols[c] == Tr::Max { mms[i].1 } else { least });
                    hi[c] = hi[c].max(if cols[c] == Tr::Min { mms[i].0 } else { mms[i].1 });
                } else if let Tr::From(_, 0.0) = cols[c] {
                    hi[c] = hi[c].max(mms[i].1);
                }
            }
        }
        for (i, sp) in spots.iter().enumerate() {
            let range = sp[1]..sp[1] + sp[3];
            if sp[3] == 1 || cols[range.clone()].iter().any(|t| matches!(t, Tr::Fr(_) | Tr::From(..))) {
                continue;
            }
            let auto: Vec<usize> = range.clone().filter(|c| matches!(cols[*c], Tr::Auto | Tr::Min | Tr::Max)).collect();
            if auto.is_empty() {
                continue;
            }
            let g = cg * (sp[3] - 1) as f32;
            for (v, need) in [(&mut lo, mms[i].0), (&mut hi, mms[i].1)] {
                let have: f32 = v[range.clone()].iter().sum::<f32>() + g;
                auto.iter().for_each(|c| v[*c] += (need - have).max(0.0) / auto.len() as f32);
            }
        }
        let gaps = cg * (nc - 1) as f32;
        let mut wd = lo.clone();
        let frs = |t: &Tr| match t {
            Tr::Fr(f) => *f,
            Tr::From(_, f) => *f,
            _ => 0.0,
        };
        let grow: f32 = (0..nc).filter(|c| frs(&cols[*c]) == 0.0).map(|c| (hi[c] - lo[c]).max(0.0)).sum();
        let mut left = w - gaps - lo.iter().sum::<f32>();
        if grow > 0.0 && left > 0.0 {
            let k = (left / grow).min(1.0);
            for c in 0..nc {
                if frs(&cols[c]) == 0.0 {
                    wd[c] += (hi[c] - lo[c]).max(0.0) * k;
                }
            }
        }
        if cols.iter().any(|t| frs(t) > 0.0) {
            share(&mut wd, &cols.iter().map(frs).collect::<Vec<_>>(), &lo, w - gaps);
        } else {
            left = w - gaps - wd.iter().sum::<f32>();
            let autos = cols.iter().filter(|t| **t == Tr::Auto).count();
            if left > 0.0 && autos > 0 && matches!(s.justify, Al::Normal | Al::Stretch) {
                for c in 0..nc {
                    if cols[c] == Tr::Auto {
                        wd[c] += left / autos as f32;
                    }
                }
            }
        }
        let total = wd.iter().sum::<f32>() + gaps;
        let (off, between) = spread(s.justify, w - total, nc);
        let mut cx = vec![0.0; nc + 1];
        cx[0] = x + off;
        for c in 0..nc {
            cx[c + 1] = cx[c] + wd[c] + cg + between;
        }

        // Row heights from the items themselves.
        let mut ht: Vec<f32> = rows.iter().map(|t| if let Tr::Fix(p) | Tr::From(p, _) = t { *p } else { 0.0 }).collect();
        for (i, it) in its.iter_mut().enumerate() {
            let sp = spots[i];
            let aw = cx[sp[1] + sp[3]] - cx[sp[1]] - cg - between;
            let room = aw - it.mx();
            let al = if it.st.jself == Al::Auto { s.jitems } else { it.st.jself };
            let fill = matches!(al, Al::Normal | Al::Stretch) && it.m[1].is_some() && it.m[3].is_some();
            it.size = match it.kid {
                Kid::Box(k) => {
                    let f = fill && !self.is_replaced(k);
                    self.width_in(k, aw, room, f)
                }
                Kid::Run(_) => room,
            };
            let want = if let ([Tr::Fix(h)], true) = (&rows[sp[0]..sp[0] + sp[2]], it.st.h.is_auto() && matches!(s.align, Al::Normal | Al::Stretch) && matches!(it.st.self_al, Al::Auto | Al::Stretch)) {
                Some((h - it.my()).max(0.0)).filter(|_| !matches!(it.kid, Kid::Box(k) if self.is_replaced(k)))
            } else {
                None
            };
            // In a single row that fills a known height, a share of the height is a share of that.
            let whole = ch.filter(|_| nr == 1 && matches!(rows[0], Tr::Auto | Tr::Fr(_) | Tr::From(..)));
            if let (Kid::Box(k), Some(h), Len::Pct(p)) = (&it.kid, whole, it.st.h) {
                let k = *k;
                if self.is_replaced(k) && it.st.w.is_auto() {
                    let nat = self.natural(k);
                    if nat.1 > 0.0 {
                        it.size = nat.0 / nat.1 * h * p / 100.0;
                    }
                }
            }
            let sz = it.size;
            self.make(it, me, sz, want, want.or(whole));
            if sp[2] == 1 && !matches!(rows[sp[0]], Tr::Fix(_)) {
                ht[sp[0]] = ht[sp[0]].max(it.h + it.my());
            }
        }
        let mut spans: Vec<usize> = (0..its.len()).filter(|i| spots[*i][2] > 1).collect();
        spans.sort_by_key(|i| spots[*i][2]);
        for i in spans {
            let sp = spots[i];
            let range = sp[0]..sp[0] + sp[2];
            let have = ht[range.clone()].iter().sum::<f32>() + rg * (sp[2] - 1) as f32;
            let need = its[i].h + its[i].my() - have;
            if need > 0.0 {
                // The flexible row takes it, or else the last one that is not fixed.
                let r = range.clone().find(|r| frs(&rows[*r]) > 0.0).or(range.rev().find(|r| !matches!(rows[*r], Tr::Fix(_) | Tr::Min)));
                ht[r.unwrap_or(sp[0] + sp[2] - 1)] += need;
            }
        }
        let rgaps = rg * (nr - 1) as f32;
        if let Some(h) = ch {
            let f: Vec<f32> = rows.iter().map(frs).collect();
            if f.iter().any(|f| *f > 0.0) {
                let least = ht.clone();
                share(&mut ht, &f, &least, h - rgaps);
            } else if nr == 1 && ht[0] < h && matches!(rows[0], Tr::Auto) {
                ht[0] = h;
            }
        } else if rows.iter().filter(|t| frs(t) > 0.0).count() > 1 {
            // Equal shares without a height: as tall as the tallest needs.
            let unit = (0..nr).filter(|r| frs(&rows[*r]) > 0.0).map(|r| ht[r] / frs(&rows[r])).fold(0.0, f32::max);
            (0..nr).filter(|r| frs(&rows[*r]) > 0.0).for_each(|r| ht[r] = unit * frs(&rows[r]));
        }
        let mut ry = vec![0.0; nr + 1];
        ry[0] = y;
        for r in 0..nr {
            ry[r + 1] = ry[r] + ht[r] + rg;
        }
        let mut first = None;
        for (i, it) in its.iter_mut().enumerate() {
            let sp = spots[i];
            let ah = ry[sp[0] + sp[2]] - ry[sp[0]] - rg - it.my();
            let aw = cx[sp[1] + sp[3]] - cx[sp[1]] - cg - between - it.mx();
            let al = if it.st.self_al == Al::Auto { s.align } else { it.st.self_al };
            let ja = if it.st.jself == Al::Auto { s.jitems } else { it.st.jself };
            let dy = match al {
                _ if it.m[0].is_none() && it.m[2].is_none() => (ah - it.h) / 2.0,
                _ if it.m[0].is_none() => ah - it.h,
                Al::Center => (ah - it.h) / 2.0,
                Al::End => ah - it.h,
                Al::Normal | Al::Stretch if it.st.h.is_auto() && !self.is_pic(it) => {
                    let sz = it.size;
                    self.taller(it, me, sz, ah);
                    0.0
                }
                _ => 0.0,
            };
            let dx = match ja {
                _ if it.m[1].is_none() && it.m[3].is_none() => (aw - it.size) / 2.0,
                _ if it.m[3].is_none() => aw - it.size,
                Al::Center => (aw - it.size) / 2.0,
                Al::End => aw - it.size,
                _ => 0.0,
            };
            let top = ry[sp[0]] + it.m[0].unwrap_or(0.0) + dy;
            self.shift_part(it.at.0, it.at.1, cx[sp[1]] + it.m[3].unwrap_or(0.0) + dx.max(0.0), top);
            if sp[0] == 0 {
                first = first.or(Some(top + it.base - y));
            }
        }
        (ry[nr] - rg - y, first)
    }

    // ---- tables ----

    fn table_grid(&mut self, n: u32) -> Grid {
        let mut g = Grid { cols: 0, rows: Vec::new(), cells: Vec::new(), captions: Vec::new() };
        let (mut head, mut body, mut foot) = (Vec::new(), Vec::new(), Vec::new());
        let d = self.doc;
        let mut stack: Vec<(u32, u8)> = d.kids(n).map(|k| (k, 1)).collect();
        stack.reverse();
        while let Some((k, part)) = stack.pop() {
            if d.n(k).tag == a::TEXT {
                continue;
            }
            match self.style(k).display {
                Display::Caption => g.captions.push(k),
                p @ (Display::HeadGroup | Display::RowGroup | Display::FootGroup | Display::Contents) => {
                    let part = match p {
                        Display::HeadGroup => 0,
                        Display::FootGroup => 2,
                        _ => part,
                    };
                    let mut v: Vec<_> = d.kids(k).map(|k| (k, part)).collect();
                    v.reverse();
                    stack.extend(v);
                }
                Display::Row => [&mut head, &mut body, &mut foot][part as usize].push(k),
                Display::None | Display::Column | Display::ColGroup => {}
                // Anything else stands in a row of its own.
                _ => body.push(k),
            }
        }
        // Cells still reaching down from above, by column.
        let mut busy: Vec<usize> = Vec::new();
        let rows: Vec<u32> = head.into_iter().chain(body).chain(foot).collect();
        let total = rows.len();
        for (r, row) in rows.iter().enumerate() {
            let is_row = self.style(*row).display == Display::Row;
            let cells: Vec<u32> = if is_row {
                d.kids(*row).filter(|c| d.n(*c).tag != a::TEXT && self.style(*c).display != Display::None && !self.is_out(*c)).collect()
            } else {
                vec![*row]
            };
            let mut c = 0;
            for cell in cells {
                while busy.get(c).is_some_and(|b| *b > r) {
                    c += 1;
                }
                let num = |k| d.attr(cell, k).and_then(|v| v.trim().parse::<usize>().ok());
                let cs = num(a::COLSPAN).unwrap_or(1).clamp(1, 1000);
                let rs = match num(a::ROWSPAN) {
                    Some(0) => total - r,
                    v => v.unwrap_or(1).min(total - r),
                };
                if c + cs > 2000 {
                    break;
                }
                if busy.len() < c + cs {
                    busy.resize(c + cs, 0);
                }
                busy[c..c + cs].iter_mut().for_each(|b| *b = (*b).max(r + rs));
                g.cells.push(Cell { node: cell, r, c, rs, cs });
                c += cs;
                g.cols = g.cols.max(c);
            }
            g.rows.push(if is_row { *row } else { NIL });
        }
        // A last column only named by a wide cell takes no room of its own.
        g
    }

    /// Least and most width of each column, and the share it asks for in percent.
    fn table_cols(&mut self, g: &Grid, sp: f32) -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<bool>) {
        let n = g.cols;
        let (mut lo, mut hi, mut pc, mut fix) = (vec![0f32; n], vec![0f32; n], vec![0f32; n], vec![false; n]);
        let mut wide: Vec<&Cell> = Vec::new();
        for c in &g.cells {
            let s = self.style(c.node);
            if c.cs > 1 {
                wide.push(c);
                continue;
            }
            let (mut a, mut b) = self.min_max(c.node);
            if let Len::Px(_) = s.w {
                // A cell never gets narrower than what is in it.
                let e = self.edges(s, 0.0);
                let m = self.content_mm(c.node, s).0 + e;
                a = m;
                b = b.max(m);
                fix[c.c] = true;
            }
            if let Len::Pct(p) = s.w {
                pc[c.c] = pc[c.c].max(p);
            }
            lo[c.c] = lo[c.c].max(a);
            hi[c.c] = hi[c.c].max(b);
        }
        wide.sort_by_key(|c| c.cs);
        for c in wide {
            let (a, b) = self.min_max(c.node);
            let r = c.c..c.c + c.cs;
            let g = sp * (c.cs - 1) as f32;
            if let Len::Pct(p) = self.style(c.node).w {
                let have: f32 = pc[r.clone()].iter().sum();
                let none = r.clone().filter(|i| pc[*i] == 0.0).count();
                if none > 0 && p > have {
                    r.clone().filter(|i| pc[*i] == 0.0).collect::<Vec<_>>().into_iter().for_each(|i| pc[i] = (p - have) / none as f32);
                }
            }
            for (v, need) in [(&mut lo, a), (&mut hi, b)] {
                let have = v[r.clone()].iter().sum::<f32>() + g;
                if need > have {
                    let sum: f32 = v[r.clone()].iter().sum();
                    for i in r.clone() {
                        v[i] += (need - have) * if sum > 0.0 { v[i] / sum } else { 1.0 / c.cs as f32 };
                    }
                }
            }
        }
        for i in 0..n {
            hi[i] = hi[i].max(lo[i]);
        }
        (lo, hi, pc, fix)
    }

    pub(super) fn table_mm(&mut self, n: u32, s: &Style) -> (f32, f32) {
        let g = self.table_grid(n);
        let sp = if s.collapse { 0.0 } else { s.spacing };
        let (lo, hi, pc, _) = self.table_cols(&g, sp);
        let e = sp * (g.cols + 1) as f32;
        let mut max: f32 = hi.iter().sum();
        // A column that wants a share makes the table wide enough for its share to hold it.
        for i in 0..g.cols {
            if pc[i] > 0.0 && pc[i] <= 100.0 {
                max = max.max(hi[i] * 100.0 / pc[i]);
            }
        }
        let cap = g.captions.iter().map(|c| self.min_max(*c).0).fold(0.0, f32::max);
        ((lo.iter().sum::<f32>() + e).max(cap), (max + e).max(cap))
    }

    pub(super) fn table(&mut self, n: u32, s: &Style, x: f32, y: f32, w: f32) -> (f32, Option<f32>) {
        let g = self.table_grid(n);
        let sp = if s.collapse { 0.0 } else { s.spacing };
        let mut at = y;
        for c in &g.captions {
            let o = self.boxed(*c, x, at, w, None, None, &mut Flow::default());
            at += o.h + o.mb.sum();
        }
        if g.cols == 0 {
            return (at - y, None);
        }
        let (lo, hi, pc, fix) = self.table_cols(&g, sp);
        let room = (w - sp * (g.cols + 1) as f32).max(0.0);
        let wd = if s.fixed_table && !s.w.is_auto() { self.fixed_cols(&g, room) } else { cols_in(&lo, &hi, &pc, &fix, room) };
        let mut cx = vec![x + sp; g.cols + 1];
        for c in 0..g.cols {
            cx[c + 1] = cx[c] + wd[c] + sp;
        }
        // Backgrounds of rows lie under their cells, and are made before their size is known.
        let mut bgs = Vec::new();
        for r in &g.rows {
            let k = self.tape.ops.len();
            if *r != NIL {
                let st = self.st.of[*r as usize];
                let rs = self.sty(st);
                if rs.bg >> 24 == 0 {
                    // The group's colour shows through its rows.
                    let p = self.doc.n(*r).parent;
                    let pst = self.st.of[p as usize];
                    if p != n && self.sty(pst).bg >> 24 != 0 && self.sty(pst).bon == [false; 4] {
                        self.deco(pst, x + sp, 0.0, w - 2.0 * sp, 0.0);
                    }
                }
                self.shared_edges = if s.collapse { 0 } else { 15 };
                self.deco(st, x + sp, 0.0, w - 2.0 * sp, 0.0);
                if self.doc.n(*r).id != 0 {
                    self.marks.push((*r, 0.0));
                }
            }
            bgs.push((k, self.tape.ops.len()));
        }
        let mut hs = vec![0f32; g.rows.len()];
        let mut made: Vec<(Mark, Mark, usize, f32, f32)> = Vec::new();
        // Which cell edges already have a line, for tables whose borders are shared.
        let mut edge: Map<(usize, usize, bool), bool> = Map::default();
        for c in &g.cells {
            let cs = self.style(c.node);
            if s.collapse {
                let mut skip = 0;
                if c.c > 0 && edge.contains_key(&(c.r, c.c, true)) {
                    skip |= 8;
                }
                if c.r > 0 && edge.contains_key(&(c.r, c.c, false)) {
                    skip |= 1;
                }
                self.shared_edges = skip;
                if cs.border(1) > 0.0 {
                    (c.r..c.r + c.rs).for_each(|r| {
                        edge.insert((r, c.c + c.cs, true), true);
                    });
                }
                if cs.border(2) > 0.0 {
                    (c.c..c.c + c.cs).for_each(|k| {
                        edge.insert((c.r + c.rs, k, false), true);
                    });
                }
            }
            let cw = cx[c.c + c.cs] - cx[c.c] - sp;
            let m = self.mark();
            let o = self.boxed(c.node, cx[c.c], 0.0, cw, None, None, &mut Flow::default());
            self.shared_edges = 0;
            let base = if cs.valign == VAlign::Baseline { o.base.unwrap_or(o.h) } else { -1.0 };
            made.push((m, self.mark(), o.deco, o.h, base));
            if c.rs == 1 {
                hs[c.r] = hs[c.r].max(o.h);
            }
        }
        for (r, row) in g.rows.iter().enumerate() {
            if *row != NIL {
                let rs = self.style(*row);
                hs[r] = hs[r].max(rs.h.of(None).unwrap_or(0.0));
            }
        }
        // Cells on a common baseline may need more than the tallest of them.
        let mut bases = vec![0f32; g.rows.len()];
        for (c, m) in g.cells.iter().zip(&made) {
            if m.4 >= 0.0 {
                bases[c.r] = bases[c.r].max(m.4);
            }
        }
        for (c, m) in g.cells.iter().zip(&made) {
            if m.4 >= 0.0 && c.rs == 1 {
                hs[c.r] = hs[c.r].max(bases[c.r] - m.4 + m.3);
            }
        }
        for (c, m) in g.cells.iter().zip(&made) {
            if c.rs > 1 {
                let have: f32 = hs[c.r..c.r + c.rs].iter().sum::<f32>() + sp * (c.rs - 1) as f32;
                if m.3 > have {
                    hs[c.r + c.rs - 1] += m.3 - have;
                }
            }
        }
        let mut ry = vec![at + sp; hs.len() + 1];
        for r in 0..hs.len() {
            ry[r + 1] = ry[r] + hs[r] + if hs[r] > 0.0 || !s.collapse { sp } else { 0.0 };
        }
        for (r, (a, b)) in bgs.iter().enumerate() {
            for o in &mut self.tape.ops[*a..*b] {
                o.y = ry[r];
                o.h = hs[r];
            }
        }
        let mut first = None;
        for (c, (m, e, deco, h, base)) in g.cells.iter().zip(made) {
            let ah = ry[c.r + c.rs] - ry[c.r] - sp;
            let dy = match self.style(c.node).valign {
                VAlign::Top => 0.0,
                VAlign::Bottom => ah - h,
                VAlign::Baseline => bases[c.r] - base,
                _ => (ah - h) / 2.0,
            };
            self.shift_part(m, e, 0.0, ry[c.r]);
            self.stretch(m, deco, ah);
            let inner = Mark { ops: m.ops + deco, ..m };
            self.shift_part(inner, e, 0.0, dy.max(0.0));
            if c.r == 0 {
                first = first.or(Some(ry[0] - y + if base >= 0.0 { bases[0] } else { h * 0.75 }));
            }
        }
        (ry[hs.len()] - y, first)
    }

    fn fixed_cols(&mut self, g: &Grid, room: f32) -> Vec<f32> {
        let mut v = vec![-1f32; g.cols];
        for c in g.cells.iter().filter(|c| c.r == 0) {
            if let Some(w) = self.style(c.node).w.of(Some(room)) {
                v[c.c..c.c + c.cs].fill(w / c.cs as f32);
            }
        }
        let set: f32 = v.iter().filter(|x| **x >= 0.0).sum();
        let open = v.iter().filter(|x| **x < 0.0).count();
        if open > 0 {
            let each = (room - set).max(0.0) / open as f32;
            v.iter_mut().filter(|x| **x < 0.0).for_each(|x| *x = each);
        } else if set > 0.0 {
            v.iter_mut().for_each(|x| *x *= room / set);
        }
        v
    }
}

/// Widths of table columns that fill `room`.
fn cols_in(lo: &[f32], hi: &[f32], pc: &[f32], fix: &[bool], room: f32) -> Vec<f32> {
    let n = lo.len();
    let mut w: Vec<f32> = (0..n).map(|i| if pc[i] > 0.0 { (pc[i] / 100.0 * room).max(lo[i]) } else { hi[i] }).collect();
    let sum: f32 = w.iter().sum();
    if sum > room {
        // Everything gives way in step with how much it can.
        let can: f32 = (0..n).map(|i| w[i] - lo[i]).sum();
        if can > 0.0 {
            let k = ((sum - room) / can).min(1.0);
            (0..n).for_each(|i| w[i] -= (w[i] - lo[i]) * k);
        }
    } else if sum < room {
        let extra = room - sum;
        let mut who: Vec<usize> = (0..n).filter(|i| pc[*i] == 0.0 && !fix[*i] && hi[*i] > 0.0).collect();
        if who.is_empty() {
            who = (0..n).filter(|i| pc[*i] == 0.0 && hi[*i] > 0.0).collect();
        }
        if who.is_empty() {
            who = (0..n).collect();
        }
        let base: f32 = who.iter().map(|i| w[*i]).sum();
        for i in &who {
            w[*i] += extra * if base > 0.0 { w[*i] / base } else { 1.0 / who.len() as f32 };
        }
    }
    w
}

/// Gives flexible tracks their share of `room`; a track whose content needs more keeps that.
fn share(size: &mut [f32], fr: &[f32], lo: &[f32], room: f32) {
    let mut done = vec![false; size.len()];
    for _ in 0..size.len() + 1 {
        let taken: f32 = (0..size.len()).filter(|i| fr[*i] == 0.0 || done[*i]).map(|i| size[i]).sum();
        let sum: f32 = (0..size.len()).filter(|i| !done[*i]).map(|i| fr[i]).sum();
        if sum <= 0.0 {
            return;
        }
        let unit = (room - taken).max(0.0) / sum.max(1.0);
        let mut hit = false;
        for i in 0..size.len() {
            if fr[i] > 0.0 && !done[i] {
                size[i] = unit * fr[i];
                if size[i] < lo[i] {
                    size[i] = lo[i];
                    done[i] = true;
                    hit = true;
                }
            }
        }
        if !hit {
            return;
        }
    }
}

fn plain() -> &'static Style {
    static P: std::sync::OnceLock<Style> = std::sync::OnceLock::new();
    P.get_or_init(|| Style::root(0xFF00_0000))
}

/// The names in a row of areas. Dots are empty places, and need no spaces around them.
fn area_names(r: &str) -> Vec<&str> {
    let mut v = Vec::new();
    for w in r.split_whitespace() {
        let mut rest = w;
        while !rest.is_empty() {
            let dots = rest.starts_with('.');
            let e = rest.find(|c| (c == '.') != dots).unwrap_or(rest.len());
            v.push(&rest[..e]);
            rest = &rest[e..];
        }
    }
    v
}
