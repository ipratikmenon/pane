//! The window of the tab menu: search, closed tabs, workspaces. What it shows is made in `tabs`, and what
//! a choice does is done in `app`. This is a window of its own, because pages lie on top of Pane's frame.

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::access;
use crate::app;
use crate::tabs::{Line, Look, Pick};
use crate::ui::Rc;

pub const WIDTH: f32 = 324.0;
const PAD: f32 = 6.0;
/// A key that the search field passes on.
const WM_KEY: u32 = WM_APP + 1;

/// The menu while it is open.
pub struct TabMenu {
    pub hwnd: HWND,
    pub edit: HWND,
    pub look: Look,
    pub scroll: f32,
    /// The line under the mouse, and whether it is over the button at its end.
    pub hover: Option<(usize, bool)>,
    /// The line that the arrow keys stand on.
    pub at: Option<usize>,
}

/// Where the lines are. Those up to the search field stay in place, the others scroll under them.
pub struct Places {
    pub rows: Vec<Rc>,
    /// Bottom of the part that stays.
    pub fixed: f32,
    /// How many lines stay.
    pub stay: usize,
    /// The height that would show everything.
    pub whole: f32,
}

pub fn places(lines: &[Line], scroll: f32) -> Places {
    let stay = lines.iter().position(|l| *l == Line::Search).map_or(0, |i| i + 1);
    let mut y = PAD;
    let mut fixed = 0.0;
    let mut rows = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        let h = l.height();
        rows.push(Rc { x: PAD, y: if i < stay { y } else { y - scroll }, w: WIDTH - 2.0 * PAD, h });
        y += h;
        if i + 1 == stay {
            fixed = y;
        }
    }
    Places { rows, fixed, stay, whole: y + PAD }
}

/// The button at the end of a line.
pub fn end_button(r: &Rc) -> Rc {
    Rc { x: r.x + r.w - 32.0, y: r.y + (r.h - 24.0) / 2.0, w: 24.0, h: 24.0 }
}

pub fn hit(lines: &[Line], p: &Places, x: f32, y: f32) -> Option<(usize, bool)> {
    let i = p.rows.iter().enumerate().position(|(i, r)| r.has(x, y) && (i < p.stay || y >= p.fixed))?;
    lines[i].pick()?;
    let end = matches!(&lines[i], Line::Page { extra: Some(_), .. }) && end_button(&p.rows[i]).has(x, y);
    Some((i, end))
}

/// What a press there does.
pub fn chosen(lines: &[Line], at: (usize, bool)) -> Option<Pick> {
    match lines.get(at.0)? {
        Line::Page { extra: Some(x), .. } if at.1 => Some(*x),
        l => l.pick(),
    }
}

/// Opens the window with its top left corner there, in pixels of the screen. Call it while the browser is not busy.
pub fn open(owner: HWND, x: i32, y: i32, dark: bool, font: HFONT) -> Result<TabMenu> {
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("PaneTabs");
        // Again each time does no harm: the second one is refused.
        RegisterClassW(&WNDCLASSW { style: CS_DROPSHADOW, lpfnWndProc: Some(proc), hInstance: module, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!("Tab menu"), WS_POPUP | WS_CLIPCHILDREN, x, y, 10, 10, Some(owner), None, Some(module), None)?;
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), 4);
        let on = windows::core::BOOL::from(dark);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const on).cast(), 4);
        let edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, Some(hwnd), None, Some(module), None)?;
        let _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
        const EM_SETCUEBANNER: u32 = 0x1501;
        let cue: PCWSTR = w!("Search tabs");
        SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.0 as isize)));
        Ok(TabMenu { hwnd, edit, look: Look::default(), scroll: 0.0, hover: None, at: None })
    }
}

/// Fits the window to what it shows, at most `most` high, all in units of 1/96 inch.
pub fn fit(m: &mut TabMenu, lines: &[Line], most: f32) {
    unsafe {
        let k = GetDpiForWindow(m.hwnd) as f32 / 96.0;
        let px = |v: f32| (v * k).round() as i32;
        let whole = places(lines, 0.0).whole;
        let h = whole.min(most);
        m.scroll = m.scroll.clamp(0.0, whole - h);
        let _ = SetWindowPos(m.hwnd, None, 0, 0, px(WIDTH), px(h), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let p = places(lines, m.scroll);
        match lines.iter().position(|l| *l == Line::Search) {
            Some(i) => {
                let r = p.rows[i];
                let _ = SetWindowPos(m.edit, None, px(r.x + 34.0), px(r.y + 10.0), px(r.w - 126.0), px(19.0), SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            None => {
                let _ = ShowWindow(m.edit, SW_HIDE);
            }
        }
        let _ = InvalidateRect(Some(m.hwnd), None, false);
    }
}

pub fn typed(m: &TabMenu) -> String {
    let mut buf = [0u16; 300];
    let n = unsafe { GetWindowTextW(m.edit, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The next line to stand on with the arrow keys.
pub fn step(lines: &[Line], at: Option<usize>, down: bool) -> Option<usize> {
    let can: Vec<usize> = (0..lines.len()).filter(|i| lines[*i].pick().is_some()).collect();
    let i = at.and_then(|a| can.iter().position(|c| *c == a));
    let n = can.len();
    if n == 0 {
        return None;
    }
    // From the search field down is to what was found, up is to the end.
    Some(can[match (i, down) {
        (None, true) => lines.iter().position(|l| *l == Line::Search).and_then(|s| can.iter().position(|c| *c > s)).unwrap_or(0),
        (None, false) => n - 1,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    }])
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let at = || {
        let k = 96.0 / GetDpiForWindow(hwnd) as f32;
        ((lp.0 & 0xffff) as i16 as f32 * k, (lp.0 >> 16 & 0xffff) as i16 as f32 * k)
    };
    match msg {
        WM_GETOBJECT => {
            if let Some(r) = access::answer(hwnd, wp, lp) {
                return r;
            }
        }
        // Whatever else the user turns to closes it. Posted: this may come in the middle of something.
        WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        WM_DESTROY => app::tab_menu_gone(hwnd),
        WM_COMMAND if (wp.0 >> 16) as u32 == EN_CHANGE => {
            app::tab_menu_typed();
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_KEY => {
            app::tab_menu_key(hwnd, wp.0 as u16);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = at();
            app::tab_menu_mouse(Some((x, y)));
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            return LRESULT(0);
        }
        WM_MOUSELEAVE => app::tab_menu_mouse(None),
        WM_MOUSEWHEEL => {
            app::tab_menu_wheel((wp.0 >> 16) as i16 as f32 / 120.0);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = at();
            app::tab_menu_click(hwnd, x, y);
            return LRESULT(0);
        }
        WM_CTLCOLOREDIT => {
            if let Some(b) = app::edit_colours(HDC(wp.0 as *mut _)) {
                return b;
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            let done = app::tab_menu_paint(dc, (r.right, r.bottom));
            let _ = EndPaint(hwnd, &ps);
            if !done {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let key = VIRTUAL_KEY(wp.0 as u16);
    match msg {
        WM_KEYDOWN if matches!(key, VK_RETURN | VK_ESCAPE | VK_UP | VK_DOWN) => {
            let _ = PostMessageW(GetParent(h).ok(), WM_KEY, wp, LPARAM(0));
            LRESULT(0)
        }
        // Without this the control beeps.
        WM_CHAR if matches!(wp.0, 13 | 27) => LRESULT(0),
        _ => DefSubclassProc(h, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::{lines, Closed, Facts, Open};

    #[test]
    fn lines_scroll_under_the_search_field() {
        let closed: Vec<Closed> = (0..40).map(|i| Closed { url: format!("https://a.com/{i}"), title: String::new(), at: 0 }).collect();
        let tabs = [Open { id: 3, title: "A", url: "https://a.com/" }];
        let f = Facts { tabs: &tabs, active: 3, closed: &closed, vertical: false, space: "Main", spaces: &[], now: 0, private: false };
        let v = lines(&Look { query: "a".into(), ..Look::default() }, &f);
        let p = places(&v, 0.0);
        let tab = v.iter().position(|l| l.pick() == Some(Pick::Tab(3))).unwrap();
        let r = p.rows[tab];
        assert_eq!(hit(&v, &p, r.x + 20.0, r.y + 5.0), Some((tab, false)));
        let (x, y) = (r.x + r.w - 20.0, r.y + r.h / 2.0);
        assert_eq!(chosen(&v, hit(&v, &p, x, y).unwrap()), Some(Pick::CloseTab(3)));
        // Scrolled away: what is seen there is the search field.
        let q = places(&v, r.y - p.fixed + 30.0);
        assert_eq!(hit(&v, &q, r.x + 20.0, q.rows[tab].y + 5.0), None);
        assert_eq!(q.rows[0], p.rows[0]);
        assert_eq!(step(&v, None, true), v.iter().position(|l| l.pick() == Some(Pick::FoldOpen)));
        assert_eq!(step(&v, Some(0), false), Some(v.len() - 1));
    }
}
