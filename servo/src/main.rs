//! Servo as an optional engine for Pane, in a program of its own.
//!
//! Pane starts it when the first site that uses Servo is opened, and closes it with the last one.
//! It draws in a child window of Pane's. Orders come as lines of JSON on standard input, and what
//! happens in the pages goes back the same way on standard output (`src/servo.rs` in Pane).
#![windows_subsystem = "windows"]

#[allow(dead_code)]
#[path = "../../src/keys.rs"]
mod keys;
#[allow(dead_code)]
#[path = "../../src/scripts.rs"]
mod scripts;
#[allow(dead_code)]
#[path = "../../src/shields.rs"]
mod shields;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use raw_window_handle::{DisplayHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use serde_json::{json, Value};
use servo::*;
use shields::Shields;
use url::Url;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_WAKE: u32 = WM_APP + 1;
const WM_ORDER: u32 = WM_APP + 2;
const WM_ASK: u32 = WM_APP + 3;

/// Features Servo has but leaves off. Without them many current sites lose parts.
fn preferences() -> Preferences {
    Preferences {
        dom_adoptedstylesheet_enabled: true,
        dom_async_clipboard_enabled: true,
        dom_entries_api_enabled: true,
        dom_exec_command_enabled: true,
        dom_fontface_enabled: true,
        dom_indexeddb_enabled: true,
        dom_intersection_observer_enabled: true,
        dom_offscreen_canvas_enabled: true,
        dom_permissions_enabled: true,
        dom_sanitizer_enabled: true,
        dom_storage_manager_api_enabled: true,
        dom_visual_viewport_enabled: true,
        dom_webgl2_enabled: true,
        layout_css_aspect_ratio_enabled: true,
        layout_css_backdrop_filter_enabled: true,
        layout_css_columns_enabled: true,
        layout_css_container_queries_enabled: true,
        layout_css_ellipse_corners_enabled: true,
        layout_css_font_variations_enabled: true,
        layout_css_writing_mode_enabled: true,
        ..Default::default()
    }
}

/// How our scripts talk to the browser: Servo has no channel for it, so they use the console.
const BRIDGE: &str = r"{webview:{postMessage:m=>console.debug('\u0001pane'+JSON.stringify(m))}}";
const MARK: &str = "\u{1}pane";

/// What our scripts need and Servo does not have yet.
const MISSING: &str = "Element.prototype.checkVisibility||Object.defineProperty(Element.prototype,'checkVisibility',{configurable:true,writable:true,value(o={}){if(!this.isConnected)return false;const s=getComputedStyle(this);if(!this.getClientRects().length&&s.display!=='contents')return false;return!((o.visibilityProperty||o.checkVisibilityCSS)&&s.visibility!=='visible'||(o.opacityProperty||o.checkOpacity)&&s.opacity==='0')}})";

#[derive(Clone)]
struct Waker(isize);

/// A wake-up is on its way.
static AWAKE: AtomicBool = AtomicBool::new(false);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        // One message at a time is enough: the loop handles all that is waiting.
        if !AWAKE.swap(true, SeqCst) {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.0 as *mut _)), WM_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

struct Tab {
    view: WebView,
    /// The page being shown, for deciding what is third-party.
    at: String,
    /// Servo announces the same icon again and again.
    icon: Vec<u8>,
}

/// Something that waits for the user, shown once Servo is not in the middle of a call.
enum Ask {
    Control(EmbedderControl),
}

struct Browser {
    hwnd: HWND,
    servo: Servo,
    context: Rc<WindowRenderingContext>,
    content: Rc<UserContentManager>,
    shields: Shields,
    data: PathBuf,
    tabs: RefCell<HashMap<u32, Tab>>,
    shown: Cell<Option<u32>>,
    size: Cell<PhysicalSize<u32>>,
    cursor: Cell<PCWSTR>,
    count: Cell<u64>,
    permissions: RefCell<HashMap<u64, PermissionRequest>>,
    popups: RefCell<HashMap<u64, CreateNewWebViewRequest>>,
    asks: RefCell<Vec<Ask>>,
    /// The last click or key, to tell wanted pop-ups from others.
    touched: Cell<Instant>,
    /// The key each virtual key stood for when it went down.
    held: RefCell<HashMap<u16, (Key, Code)>>,
    high: Cell<u16>,
    spinning: Cell<bool>,
}

thread_local! {
    static ME: RefCell<Option<Rc<Browser>>> = const { RefCell::new(None) };
}

fn me() -> Option<Rc<Browser>> {
    ME.with_borrow(Clone::clone)
}

fn say(v: Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

impl Browser {
    /// Lets Servo work. Never from inside itself: then the loop comes round again.
    fn spin(&self) {
        if self.spinning.replace(true) {
            Waker(self.hwnd.0 as isize).wake();
            return;
        }
        self.servo.spin_event_loop();
        self.spinning.set(false);
    }

    fn tab_of(&self, v: &WebView) -> Option<u32> {
        self.tabs.borrow().iter().find(|(_, t)| t.view.id() == v.id()).map(|(n, _)| *n)
    }

    fn view(&self, tab: u32) -> Option<WebView> {
        self.tabs.borrow().get(&tab).map(|t| t.view.clone())
    }

    fn front(&self) -> Option<WebView> {
        self.view(self.shown.get()?)
    }

    fn number(&self) -> u64 {
        self.count.set(self.count.get() + 1);
        self.count.get()
    }

    fn tell(&self, v: &WebView, event: &str, mut more: Value) {
        if let Some(t) = self.tab_of(v) {
            more["tab"] = t.into();
            more["ev"] = event.into();
            say(more);
        }
    }

    fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) as f32 / 96.0 }
    }

    fn add(self: &Rc<Self>, tab: u32, builder: WebViewBuilder) -> WebView {
        let view = builder.delegate(self.clone()).user_content_manager(self.content.clone())
            .hidpi_scale_factor(euclid::Scale::new(self.scale())).build();
        view.resize(self.size.get());
        // Always light: Servo gives light text even to pages that have no dark design.
        view.notify_theme_change(Theme::Light);
        self.tabs.borrow_mut().insert(tab, Tab { view: view.clone(), at: String::new(), icon: Vec::new() });
        view
    }

    fn order(self: &Rc<Self>, o: Value) {
        let tab = o["tab"].as_u64().unwrap_or(0) as u32;
        let n = o["n"].as_u64().unwrap_or(0);
        match o["op"].as_str().unwrap_or("") {
            "shields" => {
                self.shields.on.set(o["on"] == true);
                *self.shields.allow.borrow_mut() = strings(&o["allow"]).into_iter().collect();
                *self.shields.hidden.borrow_mut() = o["hidden"].as_object()
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), strings(v))).collect()).unwrap_or_default();
                return;
            }
            "filters" => {
                self.shields.load(&self.data.join("filters"));
                return;
            }
            "place" => return self.place(&o),
            "answer" => {
                if let Some(p) = self.permissions.borrow_mut().remove(&n) {
                    if o["yes"] == true { p.allow() } else { p.deny() }
                }
                return;
            }
            "go" if self.view(tab).is_none() => {
                if let Some(url) = clean(&o) {
                    let v = self.add(tab, WebViewBuilder::new(&self.servo, self.context.clone()).url(url));
                    self.show(tab, &v);
                }
                return;
            }
            "adopt" => {
                if let Some(r) = self.popups.borrow_mut().remove(&n) {
                    let v = self.add(tab, r.builder(self.context.clone()));
                    self.show(tab, &v);
                }
                return;
            }
            "drop" => {
                self.popups.borrow_mut().remove(&n);
                return;
            }
            "forget" if o["url"].is_null() => {
                let all: Vec<String> = self.servo.site_data_manager().site_data(StorageType::all()).iter().map(SiteData::name).collect();
                let all: Vec<&str> = all.iter().map(String::as_str).collect();
                self.servo.site_data_manager().clear_site_data(&all, StorageType::all());
                self.servo.site_data_manager().clear_cookies(None);
                return;
            }
            "show" => {
                if o["on"] == true {
                    self.shown.set(Some(tab));
                } else if self.shown.get() == Some(tab) {
                    self.shown.set(None);
                }
                if let Some(v) = self.view(tab) {
                    self.show(tab, &v);
                }
                unsafe {
                    let _ = ShowWindow(self.hwnd, if self.shown.get().is_some() { SW_SHOWNA } else { SW_HIDE });
                }
                return;
            }
            _ => {}
        }
        let Some(v) = self.view(tab) else {
            // Whoever waits for an answer must get one.
            if n > 0 {
                say(json!({ "ev": "result", "tab": tab, "n": n, "value": "null" }));
            }
            return;
        };
        match o["op"].as_str().unwrap_or("") {
            "go" => {
                if let Some(url) = clean(&o) {
                    v.load(url);
                }
            }
            "back" if v.can_go_back() => {
                v.go_back(1);
            }
            "forward" if v.can_go_forward() => {
                v.go_forward(1);
            }
            "reload" => v.reload(),
            "stop" => v.evaluate_javascript("window.stop()", |_| {}),
            "focus" => unsafe {
                if self.shown.get() == Some(tab) {
                    let _ = SetFocus(Some(self.hwnd));
                }
            },
            "zoom" => v.set_page_zoom(o["by"].as_f64().unwrap_or(1.0) as f32),
            "eval" => {
                let js = format!("JSON.stringify((chrome=>({}))({BRIDGE}))", o["js"].as_str().unwrap_or("null"));
                v.evaluate_javascript(js, move |r| {
                    let value = match r {
                        Ok(JSValue::String(s)) => s,
                        _ => "null".into(),
                    };
                    say(json!({ "ev": "result", "tab": tab, "n": n, "value": value }));
                });
            }
            "shot" => {
                let to = PathBuf::from(o["to"].as_str().unwrap_or(""));
                if self.shown.get() == Some(tab) {
                    // Servo's own way waits until nothing on the page moves, which on some never happens.
                    let s = self.size.get();
                    v.paint();
                    let all = DeviceIntRect::new(DeviceIntPoint::new(0, 0), DeviceIntPoint::new(s.width as i32, s.height as i32));
                    let ok = self.context.read_to_image(all).is_some_and(|i| i.save_with_format(&to, image::ImageFormat::Png).is_ok());
                    self.context.present();
                    return say(json!({ "ev": "result", "tab": tab, "n": n, "value": ok.to_string() }));
                }
                v.take_screenshot(None, move |r| {
                    let ok = r.is_ok_and(|i| i.save_with_format(&to, image::ImageFormat::Png).is_ok());
                    say(json!({ "ev": "result", "tab": tab, "n": n, "value": ok.to_string() }));
                });
            }
            "cookies" => {
                if let Ok(url) = Url::parse(o["url"].as_str().unwrap_or("")) {
                    let n = self.servo.site_data_manager().cookies_for_url(url, CookieSource::HTTP).len();
                    say(json!({ "ev": "cookies", "tab": tab, "count": n }));
                }
            }
            "forget" => {
                let host = Url::parse(o["url"].as_str().unwrap_or("")).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
                // Servo names sites by their registrable part ("example.com" for www.example.com).
                let m = self.servo.site_data_manager();
                let names: Vec<String> = m.site_data(StorageType::all()).iter().map(SiteData::name)
                    .filter(|s| host == *s || host.ends_with(&format!(".{s}"))).collect();
                m.clear_site_data(&names.iter().map(String::as_str).collect::<Vec<_>>(), StorageType::all());
            }
            "close" => {
                let gone = self.tabs.borrow_mut().remove(&tab);
                drop(gone);
                if self.shown.get() == Some(tab) {
                    self.shown.set(None);
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                }
            }
            _ => {}
        }
    }

    fn show(&self, tab: u32, v: &WebView) {
        if self.shown.get() == Some(tab) {
            v.show();
            v.resize(self.size.get());
            v.set_focused(true);
            self.redraw();
        } else {
            v.set_focused(false);
            v.hide();
        }
    }

    fn place(&self, o: &Value) {
        let get = |k: &str| o[k].as_i64().unwrap_or(0) as i32;
        let (w, h) = (get("w").max(1), get("h").max(1));
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, get("x"), get("y"), w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let size = PhysicalSize::new(w as u32, h as u32);
        if size != self.size.replace(size) {
            for t in self.tabs.borrow().values() {
                t.view.resize(size);
            }
        }
    }

    fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn ask(&self, a: Ask) {
        self.asks.borrow_mut().push(a);
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_ASK, WPARAM(0), LPARAM(0));
        }
    }

    fn input(&self, e: InputEvent) {
        if let Some(v) = self.front() {
            v.notify_input_event(e);
        }
    }
}

/// The address of an order, without what is only there to follow the user.
fn clean(o: &Value) -> Option<Url> {
    let u = o["url"].as_str()?;
    Url::parse(&shields::strip_tracking(u).unwrap_or_else(|| u.into())).ok()
}

fn post_order(to: HWND, line: String) {
    let p = Box::into_raw(Box::new(line));
    unsafe {
        if PostMessageW(Some(to), WM_ORDER, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
}

impl WebViewDelegate for Browser {
    fn notify_new_frame_ready(&self, v: WebView) {
        if self.tab_of(&v) == self.shown.get() {
            self.redraw();
        }
    }

    fn notify_url_changed(&self, v: WebView, url: Url) {
        if let Some(t) = self.tab_of(&v) {
            if let Some(t) = self.tabs.borrow_mut().get_mut(&t) {
                t.at = url.to_string();
            }
        }
        self.tell(&v, "url", json!({ "url": url.as_str() }));
    }

    fn notify_page_title_changed(&self, v: WebView, title: Option<String>) {
        // Every load first clears the title: wait until it is known that the page has none.
        if let Some(t) = title.filter(|t| !t.is_empty()) {
            self.tell(&v, "title", json!({ "title": t }));
        }
    }

    fn notify_load_status_changed(&self, v: WebView, s: LoadStatus) {
        let at = self.tab_of(&v).and_then(|t| self.tabs.borrow().get(&t).map(|t| t.at.clone())).unwrap_or_default();
        match s {
            LoadStatus::Started => self.tell(&v, "loading", json!({ "on": true })),
            LoadStatus::HeadParsed => {
                if let Some(js) = self.shields.page_css(&at) {
                    v.evaluate_javascript(js, |_| {});
                }
            }
            LoadStatus::Complete => {
                if v.page_title().is_none_or(|t| t.is_empty()) {
                    self.tell(&v, "title", json!({ "title": "" }));
                }
                self.tell(&v, "loading", json!({ "on": false }));
                if let Some(tab) = self.tab_of(&v).filter(|_| self.shields.active_for(&at)) {
                    v.evaluate_javascript(format!("JSON.stringify({})", shields::COLLECT), move |r| {
                        let (Ok(JSValue::String(found)), Some(b)) = (r, me()) else { return };
                        if let Some(js) = b.shields.class_css(&at, &found) {
                            // Not from in here: Servo cannot start a script while it hands over an answer.
                            post_order(b.hwnd, json!({ "op": "eval", "tab": tab, "js": js }).to_string());
                        }
                    });
                }
            }
            _ => self.tell(&v, "loading", json!({ "on": false })),
        }
    }

    fn notify_history_changed(&self, v: WebView, entries: Vec<Url>, current: usize) {
        self.tell(&v, "history", json!({ "back": current > 0, "forward": current + 1 < entries.len() }));
    }

    fn notify_favicon_changed(&self, v: WebView) {
        let png = v.favicon().and_then(|i| {
            let p = i.data();
            let mut rgba: Vec<u8> = match i.format {
                PixelFormat::RGBA8 => p.to_vec(),
                PixelFormat::BGRA8 => p.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect(),
                PixelFormat::RGB8 => p.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
                PixelFormat::K8 => p.iter().flat_map(|c| [*c, *c, *c, 255]).collect(),
                PixelFormat::KA8 => p.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
            };
            rgba.truncate((i.width * i.height * 4) as usize);
            let small = image::imageops::thumbnail(&RgbaImage::from_raw(i.width, i.height, rgba)?, 32, 32);
            let mut out = std::io::Cursor::new(Vec::new());
            small.write_to(&mut out, image::ImageFormat::Png).ok()?;
            Some(out.into_inner())
        });
        let png = png.unwrap_or_default();
        let new = self.tab_of(&v).is_some_and(|t| self.tabs.borrow_mut().get_mut(&t).is_some_and(|t| std::mem::replace(&mut t.icon, png.clone()) != png));
        if new {
            self.tell(&v, "icon", json!({ "png": png }));
        }
    }

    fn notify_cursor_changed(&self, _: WebView, c: Cursor) {
        self.cursor.set(match c {
            Cursor::None => PCWSTR::null(),
            Cursor::Pointer => IDC_HAND,
            Cursor::Text | Cursor::VerticalText => IDC_IBEAM,
            Cursor::Wait => IDC_WAIT,
            Cursor::Progress => IDC_APPSTARTING,
            Cursor::Help => IDC_HELP,
            Cursor::Crosshair | Cursor::Cell => IDC_CROSS,
            Cursor::NotAllowed | Cursor::NoDrop => IDC_NO,
            Cursor::Move | Cursor::Grab | Cursor::Grabbing | Cursor::AllScroll => IDC_SIZEALL,
            Cursor::EResize | Cursor::WResize | Cursor::EwResize | Cursor::ColResize => IDC_SIZEWE,
            Cursor::NResize | Cursor::SResize | Cursor::NsResize | Cursor::RowResize => IDC_SIZENS,
            Cursor::NeResize | Cursor::SwResize | Cursor::NeswResize => IDC_SIZENESW,
            Cursor::NwResize | Cursor::SeResize | Cursor::NwseResize => IDC_SIZENWSE,
            _ => IDC_ARROW,
        });
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_SETCURSOR, WPARAM(self.hwnd.0 as usize), LPARAM(HTCLIENT as isize));
        }
    }

    fn notify_crashed(&self, v: WebView, _: String, _: Option<String>) {
        self.tell(&v, "crashed", json!({}));
    }

    fn notify_closed(&self, v: WebView) {
        self.tell(&v, "closed", json!({}));
    }

    fn notify_fullscreen_state_changed(&self, v: WebView, on: bool) {
        self.tell(&v, "fullscreen", json!({ "on": on }));
    }

    fn request_navigation(&self, v: WebView, r: NavigationRequest) {
        match shields::strip_tracking(r.url.as_str()).and_then(|u| Url::parse(&u).ok()) {
            Some(clean) => {
                r.deny();
                v.load(clean);
            }
            None => r.allow(),
        }
    }

    fn request_create_new(&self, v: WebView, r: CreateNewWebViewRequest) {
        // Only what the user has just clicked may open a tab.
        if self.touched.get().elapsed() > Duration::from_secs(2) {
            return self.tell(&v, "blocked", json!({ "url": "about:blank" }));
        }
        let n = self.number();
        self.popups.borrow_mut().insert(n, r);
        self.tell(&v, "popup", json!({ "n": n, "background": down(VK_CONTROL) }));
    }

    fn request_permission(&self, v: WebView, r: PermissionRequest) {
        let what = match r.feature() {
            PermissionFeature::Geolocation => "location",
            PermissionFeature::Notifications => "notifications",
            PermissionFeature::Camera => "camera",
            PermissionFeature::Microphone => "microphone",
            _ => return r.deny(),
        };
        let n = self.number();
        self.permissions.borrow_mut().insert(n, r);
        self.tell(&v, "permission", json!({ "n": n, "what": what }));
    }

    fn load_web_resource(&self, v: WebView, l: WebResourceLoad) {
        let r = l.request();
        let Some(t) = self.tab_of(&v) else { return };
        let url = r.url.as_str().to_string();
        if r.is_for_main_frame {
            // Set here already: the first requests come before the address is announced.
            if let Some(t) = self.tabs.borrow_mut().get_mut(&t) {
                t.at = url;
            }
            return;
        }
        let at = self.tabs.borrow().get(&t).map(|t| t.at.clone()).unwrap_or_default();
        if !self.shields.active_for(&at) {
            return;
        }
        let kind = match format!("{:?}", r.destination).as_str() {
            "IFrame" | "Frame" | "Document" => "subdocument",
            "Style" => "stylesheet",
            "Image" => "image",
            "Audio" | "Video" | "Track" => "media",
            "Font" => "font",
            "Script" | "Worker" | "SharedWorker" | "ServiceWorker" => "script",
            "None" => "xmlhttprequest",
            _ => "other",
        };
        if self.shields.blocks(&url, &at, kind) {
            let answer = WebResourceResponse::new(r.url.clone().into_url());
            l.intercept(answer).cancel();
            self.tell(&v, "blocked", json!({ "url": url }));
        }
    }

    fn show_console_message(&self, v: WebView, _: ConsoleLogLevel, text: String) {
        if let Some(json) = text.strip_prefix(MARK) {
            self.tell(&v, "message", json!({ "json": json }));
        }
    }

    fn show_embedder_control(&self, _: WebView, c: EmbedderControl) {
        if !matches!(c, EmbedderControl::InputMethod(_)) {
            self.ask(Ask::Control(c));
        }
    }
}

// ---- What a page asks of the user ----

fn control(b: &Rc<Browser>, c: EmbedderControl) {
    match c {
        EmbedderControl::SimpleDialog(d) => {
            let kind = match &d {
                SimpleDialog::Alert(_) => MB_OK,
                SimpleDialog::Confirm(_) => MB_OKCANCEL,
                // There is no text box to answer with.
                SimpleDialog::Prompt(_) => return d.dismiss(),
            };
            let site = b.front().and_then(|v| v.url()).map_or(String::new(), |u| shields::site(u.as_str()).to_string());
            let text = HSTRING::from(d.message());
            if unsafe { MessageBoxW(Some(b.hwnd), &text, &HSTRING::from(site), kind) } == IDOK { d.confirm() } else { d.dismiss() }
        }
        EmbedderControl::SelectElement(mut s) => {
            let mut rows = Vec::new();
            let on = s.selected_options();
            for o in s.options() {
                match o {
                    SelectElementOptionOrOptgroup::Option(o) => rows.push((Some(o.id), o.label.clone(), !o.is_disabled)),
                    SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                        rows.push((None, label.clone(), false));
                        rows.extend(options.iter().map(|o| (Some(o.id), o.label.clone(), !o.is_disabled)));
                    }
                }
            }
            let at = s.position();
            let list: Vec<_> = rows.iter().map(|(id, t, ok)| (t.as_str(), *ok, id.is_some_and(|i| on.contains(&i)))).collect();
            if let Some(id) = menu(b.hwnd, &list, Some((at.min.x, at.max.y))).and_then(|n| rows[n].0) {
                let mut now = on;
                if s.allow_select_multiple() {
                    match now.iter().position(|x| *x == id) {
                        Some(p) => {
                            now.remove(p);
                        }
                        None => now.push(id),
                    }
                } else {
                    now = vec![id];
                }
                s.select(now);
            }
            s.submit();
        }
        EmbedderControl::ContextMenu(m) => {
            let mut rows: Vec<(String, bool)> = Vec::new();
            let mut acts: Vec<Result<ContextMenuAction, &str>> = Vec::new();
            for i in m.items() {
                match i {
                    ContextMenuItem::Item { label, action, enabled } => {
                        let text = match action {
                            ContextMenuAction::OpenLinkInNewWebView => "Open link in new tab",
                            ContextMenuAction::CopyLink => "Copy link address",
                            ContextMenuAction::OpenImageInNewView => "Open image in new tab",
                            ContextMenuAction::CopyImageLink => "Copy image address",
                            ContextMenuAction::SelectAll => "Select all",
                            _ => label,
                        };
                        rows.push((text.into(), *enabled));
                        acts.push(Ok(*action));
                    }
                    ContextMenuItem::Separator => {
                        rows.push((String::new(), false));
                        acts.push(Err(""));
                    }
                }
            }
            if m.element_info().flags.is_empty() {
                for (t, c) in [("", ""), ("Reader view", "reader"), ("", ""), ("Create QR code for this page", "qr"),
                    ("Translate to English (Google)", "translate"), ("", ""), ("Open this site with WebView2", "engine")]
                {
                    rows.push((t.into(), true));
                    acts.push(Err(c));
                }
            }
            let list: Vec<_> = rows.iter().map(|(t, on)| (t.as_str(), *on, false)).collect();
            match menu(b.hwnd, &list, None).map(|n| acts[n]) {
                Some(Ok(a)) => {
                    b.touched.set(Instant::now());
                    m.select(a);
                }
                Some(Err(c)) => {
                    m.dismiss();
                    if let Some(tab) = b.shown.get() {
                        say(json!({ "ev": "command", "tab": tab, "name": c }));
                    }
                }
                None => m.dismiss(),
            }
        }
        EmbedderControl::FilePicker(mut f) => match pick(b.hwnd, f.allow_select_multiple(), f.select_directory()) {
            Some(files) => {
                f.select(&files);
                f.submit();
            }
            None => f.dismiss(),
        },
        // Left alone, these keep their value.
        _ => {}
    }
}

/// Shows a menu of (text, enabled, ticked) rows; an empty text is a line. Answers the row chosen.
fn menu(hwnd: HWND, rows: &[(&str, bool, bool)], at: Option<(i32, i32)>) -> Option<usize> {
    unsafe {
        let m = CreatePopupMenu().ok()?;
        for (i, (t, on, tick)) in rows.iter().enumerate() {
            let flags = if t.is_empty() { MF_SEPARATOR } else { MF_STRING }
                | if *on { MF_ENABLED } else { MF_GRAYED } | if *tick { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(m, flags, i + 1, &HSTRING::from(t.replace('&', "&&")));
        }
        let mut p = POINT::default();
        match at {
            Some((x, y)) => {
                p = POINT { x, y };
                let _ = ClientToScreen(hwnd, &mut p);
            }
            None => {
                let _ = GetCursorPos(&mut p);
            }
        }
        let n = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_LEFTALIGN).0, p.x, p.y, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        n.checked_sub(1)
    }
}

fn pick(hwnd: HWND, many: bool, folder: bool) -> Option<Vec<PathBuf>> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut o = FOS_FORCEFILESYSTEM;
        if many {
            o |= FOS_ALLOWMULTISELECT;
        }
        if folder {
            o |= FOS_PICKFOLDERS;
        }
        d.SetOptions(o).ok()?;
        d.Show(Some(hwnd)).ok()?;
        let r = d.GetResults().ok()?;
        (0..r.GetCount().ok()?).map(|i| {
            let p = r.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast()));
            s.map(PathBuf::from)
        }).collect()
    }
}

// ---- The window ----

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0.into()) < 0 }
}

fn modifiers() -> Modifiers {
    let mut m = Modifiers::empty();
    m.set(Modifiers::CONTROL, down(VK_CONTROL));
    m.set(Modifiers::SHIFT, down(VK_SHIFT));
    m.set(Modifiers::ALT, down(VK_MENU));
    m
}

fn named(vk: u16) -> Option<(NamedKey, Code)> {
    Some(match VIRTUAL_KEY(vk) {
        VK_RETURN => (NamedKey::Enter, Code::Enter),
        VK_TAB => (NamedKey::Tab, Code::Tab),
        VK_BACK => (NamedKey::Backspace, Code::Backspace),
        VK_DELETE => (NamedKey::Delete, Code::Delete),
        VK_ESCAPE => (NamedKey::Escape, Code::Escape),
        VK_LEFT => (NamedKey::ArrowLeft, Code::ArrowLeft),
        VK_RIGHT => (NamedKey::ArrowRight, Code::ArrowRight),
        VK_UP => (NamedKey::ArrowUp, Code::ArrowUp),
        VK_DOWN => (NamedKey::ArrowDown, Code::ArrowDown),
        VK_HOME => (NamedKey::Home, Code::Home),
        VK_END => (NamedKey::End, Code::End),
        VK_PRIOR => (NamedKey::PageUp, Code::PageUp),
        VK_NEXT => (NamedKey::PageDown, Code::PageDown),
        VK_INSERT => (NamedKey::Insert, Code::Insert),
        VK_SHIFT => (NamedKey::Shift, Code::ShiftLeft),
        VK_CONTROL => (NamedKey::Control, Code::ControlLeft),
        VK_MENU => (NamedKey::Alt, Code::AltLeft),
        _ => return None,
    })
}

/// The physical key, for pages that read it (games, editors).
fn code(vk: u16) -> Code {
    let s = match vk {
        0x41..=0x5a => format!("Key{}", vk as u8 as char),
        0x30..=0x39 => format!("Digit{}", vk as u8 as char),
        0x60..=0x69 => format!("Numpad{}", vk - 0x60),
        0x20 => "Space".into(),
        0xbc => "Comma".into(),
        0xbe => "Period".into(),
        0xbf => "Slash".into(),
        0xba => "Semicolon".into(),
        0xde => "Quote".into(),
        0xdb => "BracketLeft".into(),
        0xdd => "BracketRight".into(),
        0xdc => "Backslash".into(),
        0xbd => "Minus".into(),
        0xbb => "Equal".into(),
        _ => return Code::Unidentified,
    };
    s.parse().unwrap_or(Code::Unidentified)
}

fn press(b: &Browser, state: KeyState, key: Key, code: Code, repeat: bool) {
    b.input(InputEvent::Keyboard(KeyboardEvent::new_without_event(state, key, code, Location::Standard, modifiers(), repeat, false)));
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(b) = me() else { return DefWindowProcW(hwnd, msg, wp, lp) };
    let point = || {
        let (x, y) = ((lp.0 & 0xffff) as i16 as f32, (lp.0 >> 16 & 0xffff) as i16 as f32);
        WebViewPoint::Device(DevicePoint::new(x, y))
    };
    match msg {
        // Handled here and not in the main loop: a menu or message box runs a loop of its own.
        WM_WAKE => {
            AWAKE.store(false, SeqCst);
            b.spin();
        }
        WM_ORDER => {
            let line = *Box::from_raw(lp.0 as *mut String);
            if let Ok(v) = serde_json::from_str(&line) {
                b.order(v);
            }
            b.spin();
        }
        WM_ASK => {
            let next = b.asks.borrow_mut().pop();
            if let Some(Ask::Control(c)) = next {
                control(&b, c);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            if let Some(v) = b.front() {
                v.paint();
                b.context.present();
            }
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            b.input(InputEvent::MouseMove(MouseMoveEvent::new(point())));
        }
        0x02a3 => b.input(InputEvent::MouseLeftViewport(MouseLeftViewportEvent { focus_moving_to_another_iframe: false })), // WM_MOUSELEAVE
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let press = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
            b.touched.set(Instant::now());
            if press {
                let _ = SetFocus(Some(hwnd));
                SetCapture(hwnd);
            } else {
                let _ = ReleaseCapture();
            }
            let button = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONUP => MouseButton::Primary,
                WM_RBUTTONDOWN | WM_RBUTTONUP => MouseButton::Secondary,
                _ => MouseButton::Auxiliary,
            };
            let action = if press { MouseButtonAction::Down } else { MouseButtonAction::Up };
            b.input(InputEvent::MouseButton(MouseButtonEvent::new(action, button, point())));
        }
        WM_XBUTTONUP => {
            if let Some(tab) = b.shown.get() {
                let vk = if wp.0 >> 16 & 1 != 0 { VK_LEFT } else { VK_RIGHT };
                say(json!({ "ev": "key", "tab": tab, "vk": vk.0, "alt": true }));
            }
            return LRESULT(1);
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let turn = f64::from((wp.0 >> 16 & 0xffff) as i16) / 120.0 * 76.0 * f64::from(b.scale());
            let mut p = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: (lp.0 >> 16 & 0xffff) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut p);
            let side = msg == WM_MOUSEHWHEEL || down(VK_SHIFT);
            let delta = WheelDelta { x: if side { turn } else { 0.0 }, y: if side { 0.0 } else { turn }, z: 0.0, mode: WheelMode::DeltaPixel };
            b.input(InputEvent::Wheel(WheelEvent::new(delta, WebViewPoint::Device(DevicePoint::new(p.x as f32, p.y as f32)), modifiers())));
        }
        WM_SETCURSOR if lp.0 as u32 & 0xffff == HTCLIENT => {
            let c = b.cursor.get();
            SetCursor(if c.is_null() { None } else { LoadCursorW(None, c).ok() });
            return LRESULT(1);
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if let Some(v) = b.front() {
                v.set_focused(msg == WM_SETFOCUS);
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp.0 as u16;
            let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
            b.touched.set(Instant::now());
            if keys::command(vk.into(), ctrl, shift, alt).is_some() || vk == VK_ESCAPE.0 {
                if let Some(tab) = b.shown.get() {
                    say(json!({ "ev": "key", "tab": tab, "vk": vk, "ctrl": ctrl, "shift": shift, "alt": alt }));
                }
                if vk != VK_ESCAPE.0 {
                    return LRESULT(0);
                }
            }
            let repeat = lp.0 >> 30 & 1 == 1;
            if let Some((k, c)) = named(vk) {
                b.held.borrow_mut().insert(vk, (Key::Named(k), c));
                press(&b, KeyState::Down, Key::Named(k), c, repeat);
            } else if ctrl && !alt {
                let edit = match vk {
                    0x43 => Some(ClipboardAction::Copy),
                    0x58 => Some(ClipboardAction::Cut),
                    0x56 => Some(ClipboardAction::Paste),
                    _ => None,
                };
                match edit {
                    Some(a) => b.input(InputEvent::EditingAction(a)),
                    None if (0x30..=0x5a).contains(&vk) => {
                        let k = Key::Character((vk as u8 as char).to_lowercase().collect());
                        b.held.borrow_mut().insert(vk, (k.clone(), code(vk)));
                        press(&b, KeyState::Down, k, code(vk), repeat);
                    }
                    None => {}
                }
            }
            if msg == WM_SYSKEYDOWN {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let was = b.held.borrow_mut().remove(&(wp.0 as u16));
            if let Some((k, c)) = was {
                press(&b, KeyState::Up, k, c, false);
            }
        }
        WM_CHAR => {
            let u = wp.0 as u16;
            if (0xd800..0xdc00).contains(&u) {
                b.high.set(u);
                return LRESULT(0);
            }
            let s = if (0xdc00..0xe000).contains(&u) { String::from_utf16_lossy(&[b.high.get(), u]) } else { String::from_utf16_lossy(&[u]) };
            // Control characters are the named keys and shortcuts, already sent.
            if s.chars().all(|c| !c.is_control()) {
                let vk = MapVirtualKeyW((lp.0 >> 16 & 0xff) as u32, MAPVK_VSC_TO_VK) as u16;
                b.held.borrow_mut().insert(vk, (Key::Character(s.clone()), code(vk)));
                press(&b, KeyState::Down, Key::Character(s), code(vk), lp.0 >> 30 & 1 == 1);
            }
        }
        // Pane's window closed and took ours along.
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

fn dark_menus() {
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(f) = GetProcAddress(lib, windows::core::PCSTR(135 as *const u8)) {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(1);
        }
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (mut parent, mut data, mut private) = (0isize, PathBuf::new(), false);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--window") => parent = args.next().and_then(|v| v.to_str()?.parse().ok()).unwrap_or(0),
            Some("--data") => data = args.next().map(PathBuf::from).unwrap_or_default(),
            Some("--private") => private = true,
            _ => {}
        }
    }
    if parent == 0 {
        // Started by hand: this is a part of Pane, not a browser of its own.
        return;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    dark_menus();
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let size = PhysicalSize::new(800, 600);
    let hwnd = unsafe {
        let module: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("PaneServo");
        RegisterClassW(&WNDCLASSW { style: CS_OWNDC, lpfnWndProc: Some(proc), hInstance: module, lpszClassName: class, ..Default::default() });
        match CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WS_CHILD | WS_CLIPSIBLINGS, 0, 0, size.width as i32, size.height as i32,
            Some(HWND(parent as *mut _)), None, Some(module), None)
        {
            Ok(h) => h,
            Err(_) => return,
        }
    };
    let context = {
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(NonZeroIsize::new(hwnd.0 as isize).unwrap()));
        let window = unsafe { WindowHandle::borrow_raw(raw) };
        match WindowRenderingContext::new(DisplayHandle::windows(), window, size) {
            Ok(c) => Rc::new(c),
            Err(e) => return say(json!({ "ev": "failed", "why": format!("Servo could not use the graphics card: {e:?}") })),
        }
    };
    let _ = context.make_current();
    let store = data.join("servo");
    let _ = std::fs::create_dir_all(&store);
    let servo = ServoBuilder::default()
        .opts(Opts { config_dir: (!private).then_some(store), temporary_storage: private, ..Default::default() })
        .preferences(preferences())
        .event_loop_waker(Box::new(Waker(hwnd.0 as isize)))
        .build();
    let content = Rc::new(UserContentManager::new(&servo));
    content.add_script(Rc::new(UserScript::new(shields::GPC.into(), None)));
    content.add_script(Rc::new(UserScript::new(MISSING.into(), None)));
    content.add_script(Rc::new(UserScript::new(format!("(chrome=>{{{}}})({BRIDGE})", scripts::WATCH_LOGINS), None)));
    let shields = Shields::new();
    shields.load(&data.join("filters"));
    let b = Rc::new(Browser {
        hwnd, servo, context, content, shields, data, tabs: RefCell::default(), shown: Cell::new(None), size: Cell::new(size),
        cursor: Cell::new(IDC_ARROW), count: Cell::new(0), permissions: RefCell::default(), popups: RefCell::default(), asks: RefCell::default(),
        touched: Cell::new(Instant::now() - Duration::from_secs(60)), held: RefCell::default(), high: Cell::new(0), spinning: Cell::new(false),
    });
    ME.set(Some(b.clone()));
    // One may have come and gone unread while Servo was starting.
    AWAKE.store(false, SeqCst);
    b.servo.spin_event_loop();

    let to = hwnd.0 as isize;
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break };
            post_order(HWND(to as *mut _), l);
        }
        // Pane is gone or has no Servo tabs left. Leave properly, but leave.
        unsafe {
            let _ = PostMessageW(Some(HWND(to as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        std::thread::sleep(Duration::from_secs(4));
        std::process::exit(0);
    });

    let mut m = MSG::default();
    unsafe {
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    // Pages first, then Servo, which writes its cookies as it goes.
    b.permissions.borrow_mut().clear();
    b.popups.borrow_mut().clear();
    b.asks.borrow_mut().clear();
    let tabs = std::mem::take(&mut *b.tabs.borrow_mut());
    drop(tabs);
    ME.set(None);
    drop(b);
    std::process::exit(0);
}
