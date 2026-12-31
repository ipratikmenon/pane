//! The window for trying the engine out on Windows.

use std::sync::Arc;
use std::time::{Duration, Instant};

use press::mem;
use press::tape::Link;
use press::view::{Event, Options, View};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Controls::SetScrollInfo;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{report, Args};

/// Milliseconds since Windows started this process.
pub fn since_start() -> f32 {
    let mut t = [FILETIME::default(); 4];
    unsafe {
        let [a, b, c, d] = &mut t;
        let _ = GetProcessTimes(GetCurrentProcess(), a, b, c, d);
        let now = windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime();
        let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        (n(&now) - n(&t[0])) as f32 / 10_000.0
    }
}

pub fn lcd() -> bool {
    let mut kind = 0u32;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, Some((&mut kind as *mut u32).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    kind == 2
}

struct Win {
    v: View,
    a: Args,
    went: f32,
    goal: f32,
    pos: f32,
    moving: bool,
    down: Option<(i32, i32)>,
    dragged: bool,
    tour: Option<Tour>,
}

struct Tour {
    ready: Option<Instant>,
    before: (usize, usize, usize),
    frames: Vec<f32>,
    ended: Option<Instant>,
}

pub fn window(a: Args) {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            lpszClassName: w!("PanePress"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);
        let mut r = RECT { left: 0, top: 0, right: a.size.0 as i32, bottom: a.size.1 as i32 };
        let style = WS_OVERLAPPEDWINDOW | WS_VSCROLL;
        let _ = AdjustWindowRectEx(&mut r, style, false, WINDOW_EX_STYLE(0));
        let ex = if a.tour { WS_EX_NOACTIVATE } else { WINDOW_EX_STYLE(0) };
        let Ok(hwnd) = CreateWindowExW(ex, w!("PanePress"), w!("Press"), style, CW_USEDEFAULT, CW_USEDEFAULT, r.right - r.left, r.bottom - r.top, None, None, Some(class.hInstance), None) else { return };
        let h = hwnd.0 as isize;
        let wake = Arc::new(move || {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_APP, WPARAM(0), LPARAM(0));
        });
        let mut v = View::new(Options { wake, block: None, hide: None, force: a.force, lcd: lcd(), dark: a.dark });
        let mut c = RECT::default();
        let _ = GetClientRect(hwnd, &mut c);
        v.resize(c.right as usize, c.bottom as usize, GetDpiForWindow(hwnd) as f32 / 96.0);
        let url = a.url.clone();
        let tour = a.tour.then(|| Tour { ready: None, before: (0, 0, 0), frames: Vec::new(), ended: None });
        let went = since_start();
        v.go(&url);
        let win = Box::new(Win { v, a, went, goal: 0.0, pos: 0.0, moving: false, down: None, dragged: false, tour });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(win) as isize);
        let _ = ShowWindow(hwnd, if (*win_of(hwnd)).a.tour { SW_SHOWNOACTIVATE } else { SW_SHOW });
        let mut m = MSG::default();
        loop {
            if win_of(hwnd).is_null() {
                return;
            }
            let w = &mut *win_of(hwnd);
            let busy = w.moving || w.tour.as_ref().is_some_and(|t| t.ready.is_some());
            if busy {
                // Moving: one step for each picture the screen shows.
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        return;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                if win_of(hwnd).is_null() {
                    return;
                }
                (*win_of(hwnd)).step(hwnd);
                let _ = DwmFlush();
            } else {
                if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                    return;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

fn win_of(h: HWND) -> *mut Win {
    unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Win }
}

impl Win {
    fn draw(&mut self, dc: HDC) {
        let s = self.v.print();
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: s.w as i32,
                biHeight: -(s.h as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetDIBitsToDevice(dc, 0, 0, s.w as u32, s.h as u32, 0, 0, 0, s.h as u32, s.px.as_ptr().cast(), &bi, DIB_RGB_COLORS);
        }
    }

    fn now(&mut self, h: HWND) {
        unsafe {
            let dc = GetDC(Some(h));
            self.draw(dc);
            ReleaseDC(Some(h), dc);
        }
        self.bar(h);
    }

    fn bar(&mut self, h: HWND) {
        let page = self.v.max_top() + self.a.size.1 as i32;
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: page,
            nPage: self.a.size.1 as u32,
            nPos: self.v.top(),
            nTrackPos: 0,
        };
        unsafe {
            SetScrollInfo(h, SB_VERT, &si, true);
        }
    }

    fn to(&mut self, y: f32) {
        self.goal = y.clamp(0.0, self.v.max_top() as f32);
        if !self.moving {
            self.pos = self.v.top() as f32;
        }
        self.moving = true;
    }

    fn step(&mut self, h: HWND) {
        if let Some(t) = &mut self.tour {
            let Some(ready) = t.ready else { return };
            if let Some(e) = t.ended {
                if e.elapsed() > Duration::from_millis(1500) && !self.v.busy() {
                    mem::tidy();
                    self.tour_end();
                    unsafe {
                        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                return;
            }
            if ready.elapsed() < Duration::from_millis(1500) {
                return;
            }
            if t.before.0 == 0 {
                mem::tidy();
                t.before = mem::now();
            }
            let y = self.v.top() + 97;
            let last = self.v.top() >= self.v.max_top();
            self.v.scroll_to(y);
            let began = Instant::now();
            self.now(h);
            let t = self.tour.as_mut().unwrap();
            t.frames.push(began.elapsed().as_secs_f32() * 1000.0);
            if last {
                t.ended = Some(Instant::now());
            }
            return;
        }
        let d = self.goal - self.pos;
        self.pos += d * 0.28;
        if d.abs() < 1.0 {
            self.pos = self.goal;
            self.moving = false;
        }
        self.v.scroll_to(self.pos.round() as i32);
        self.now(h);
    }

    fn tour_end(&mut self) {
        report(&self.v, self.went);
        let t = self.tour.as_mut().unwrap();
        t.frames.sort_by(f32::total_cmp);
        let q = |p: f32| t.frames.get(((t.frames.len() as f32 - 1.0) * p) as usize).copied().unwrap_or(0.0);
        println!("TOUR private MB before {:.1} after {:.1}; {} frames, ms median {:.2} p95 {:.2} worst {:.2}",
            t.before.0 as f32 / 1048576.0, mem::now().0 as f32 / 1048576.0, t.frames.len(), q(0.5), q(0.95), q(1.0));
    }

    fn event(&mut self, h: HWND, e: Event) {
        unsafe {
            match e {
                Event::Title(t) => {
                    let _ = SetWindowTextW(h, &HSTRING::from(t));
                }
                Event::Redraw => {
                    let _ = InvalidateRect(Some(h), None, false);
                }
                Event::HandOver { url, why } => {
                    println!("HAND OVER {url}: {why}");
                    let _ = SetWindowTextW(h, &HSTRING::from(format!("For the full engine: {why}")));
                    if self.tour.is_some() {
                        report(&self.v, self.went);
                        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                Event::Failed(why) => {
                    println!("FAILED: {why}");
                    let _ = SetWindowTextW(h, &HSTRING::from(why));
                    if self.tour.is_some() {
                        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                Event::Outside(u) => println!("OUTSIDE {u}"),
                Event::Loading(false) if self.a.stats && self.tour.is_none() => report(&self.v, self.went),
                _ => {}
            }
        }
    }
}

fn copy(h: HWND, t: &str) {
    let mut v: Vec<u16> = t.encode_utf16().collect();
    v.push(0);
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2) {
            let p = GlobalLock(g).cast::<u16>();
            if !p.is_null() {
                p.copy_from_nonoverlapping(v.as_ptr(), v.len());
                let _ = GlobalUnlock(g);
                // 13 = CF_UNICODETEXT
                let _ = SetClipboardData(13, Some(HANDLE(g.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let p = win_of(h);
        if p.is_null() {
            return DefWindowProcW(h, m, wp, lp);
        }
        let w = &mut *p;
        let xy = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        match m {
            WM_APP => {
                let ev = w.v.pump();
                for e in ev {
                    w.event(h, e);
                    if win_of(h).is_null() {
                        return LRESULT(0);
                    }
                }
                if !w.v.busy() {
                    mem::tidy();
                    if let Some(t) = w.tour.as_mut().filter(|t| t.ready.is_none()) {
                        t.ready = Some(Instant::now());
                    }
                }
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                w.draw(dc);
                let _ = EndPaint(h, &ps);
                w.bar(h);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                let (cw, ch) = ((lp.0 & 0xFFFF) as usize, (lp.0 >> 16 & 0xFFFF) as usize);
                if cw > 0 && ch > 0 {
                    w.a.size = (cw, ch);
                    w.v.resize(cw, ch, GetDpiForWindow(h) as f32 / 96.0);
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_MOUSEWHEEL => {
                let d = (wp.0 >> 16) as i16 as f32 / 120.0;
                if GetKeyState(VK_CONTROL.0 as i32) < 0 {
                    w.a.scale *= if d > 0.0 { 1.1 } else { 1.0 / 1.1 };
                    w.v.zoom(w.a.scale);
                } else {
                    let from = if w.moving { w.goal } else { w.v.top() as f32 };
                    w.to(from - d * 110.0 * GetDpiForWindow(h) as f32 / 96.0);
                }
            }
            WM_VSCROLL => {
                let page = w.a.size.1 as f32 * 0.9;
                let at = w.v.top() as f32;
                match SCROLLBAR_COMMAND((wp.0 & 0xFFFF) as i32) {
                    SB_THUMBTRACK => {
                        let mut si = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_TRACKPOS, ..Default::default() };
                        let _ = GetScrollInfo(h, SB_VERT, &mut si);
                        w.v.scroll_to(si.nTrackPos);
                        w.now(h);
                    }
                    SB_LINEUP => w.to(at - 60.0),
                    SB_LINEDOWN => w.to(at + 60.0),
                    SB_PAGEUP => w.to(at - page),
                    SB_PAGEDOWN => w.to(at + page),
                    _ => {}
                }
            }
            WM_KEYDOWN => {
                let page = w.a.size.1 as f32 * 0.9;
                let at = if w.moving { w.goal } else { w.v.top() as f32 };
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_DOWN => w.to(at + 60.0),
                    VK_UP => w.to(at - 60.0),
                    VK_NEXT | VK_SPACE => w.to(at + page),
                    VK_PRIOR => w.to(at - page),
                    VK_HOME => w.to(0.0),
                    VK_END => w.to(1e9),
                    VK_BACK => w.v.back(),
                    VK_F5 => w.v.reload(),
                    VK_C if ctrl => {
                        if let Some(t) = w.v.selected() {
                            copy(h, &t);
                        }
                    }
                    VK_0 if ctrl => {
                        w.a.scale = 1.0;
                        w.v.zoom(1.0);
                    }
                    _ => {}
                }
            }
            WM_SYSKEYDOWN if wp.0 == VK_LEFT.0 as usize => w.v.back(),
            WM_SYSKEYDOWN if wp.0 == VK_RIGHT.0 as usize => w.v.forward(),
            WM_LBUTTONDOWN => {
                w.down = Some(xy);
                w.dragged = false;
                SetCapture(h);
            }
            WM_MOUSEMOVE => {
                if let Some(d) = w.down {
                    if w.dragged || (d.0 - xy.0).abs() + (d.1 - xy.1).abs() > 4 {
                        w.dragged = true;
                        w.v.select(d, xy);
                        let _ = InvalidateRect(Some(h), None, false);
                    }
                }
                let c = match w.v.link_at(xy.0, xy.1) {
                    Some(Link::More(_)) | None => IDC_ARROW,
                    Some(_) => IDC_HAND,
                };
                SetCursor(LoadCursorW(None, c).ok());
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                if w.down.take().is_some() && !w.dragged {
                    w.v.select((0, 0), (0, 0));
                    if let Some(e) = w.v.click(xy.0, xy.1) {
                        w.event(h, e);
                    }
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_DESTROY => {
                SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                drop(Box::from_raw(p));
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(h, m, wp, lp),
        }
        LRESULT(0)
    }
}
