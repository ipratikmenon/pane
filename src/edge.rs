//! The engine for most sites: WebView2. Nothing of it loads until the first page needs it.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Interface, Result, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{IStream, STGM_CREATE, STGM_WRITE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};

use crate::engine::{Ask, Event, Extension, ExtensionChange, Page, Popup, Sink, TabId};
use crate::keys::{command, is_search, search, search_name, Cmd};
use crate::scripts;
use crate::shields::{self, Shields};

/// One process per site keeps memory down; the WebRTC setting keeps the local network address
/// private; no pings and no reporting to Google.
const ARGS: &str = "--process-per-site --no-pings --disable-domain-reliability \
--force-webrtc-ip-handling-policy=default_public_interface_only \
--disable-features=SpareRendererForSitePerProcess";

/// Added when saving memory. The page is put together by the processor, so the graphics process
/// holds 33 MB less on a plain page and far less on an animated one. HD video then takes about
/// three times the processor time, which is why it is a choice.
const LIGHT: &str = " --disable-gpu-compositing";

#[derive(Clone)]
pub struct Edge(Rc<Inner>);

struct Inner {
    hwnd: HWND,
    data: PathBuf,
    /// More arguments for the engine. Only a disposable browser has them.
    extra: String,
    disposable: bool,
    saver: bool,
    sink: Sink,
    shields: Rc<Shields>,
    /// The reading engine is on: results of a search go to it first.
    reading: Rc<Cell<bool>>,
    env: RefCell<Env>,
}

enum Env {
    Unused,
    /// Pages waiting for the engine to start.
    Starting(Vec<Start>),
    Ready(ICoreWebView2Environment),
}

struct Start {
    page: Rc<EdgePage>,
    popup: Option<EdgePopup>,
}

const PRIVATE: &str = "webview2-private-";

/// The engine writes a folder even for a private window. Each window has its own, so that it can be
/// erased when the window closes.
fn private_folder(data: &Path) -> PathBuf {
    data.join(format!("{PRIVATE}{}", std::process::id()))
}

/// Erases what this window's engine wrote, and what windows left that were ended by force. The engine
/// takes a moment to stop after its last page is gone.
pub fn erase_private(data: &Path) {
    let mine = private_folder(data);
    for e in std::fs::read_dir(data).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // The first is what Pane used before each window had its own. In use, it cannot be renamed.
        let old = name == "webview2-private" || name.strip_prefix(PRIVATE).and_then(|p| p.parse().ok()).is_some_and(|p: u32| !crate::agent::running(p));
        let gone = data.join(format!("{PRIVATE}gone-{}", std::process::id()));
        if old && e.path() != mine && std::fs::rename(e.path(), &gone).is_ok() {
            let _ = std::fs::remove_dir_all(gone);
        }
    }
    erase(&mine);
}

/// Tries for up to ten seconds.
pub fn erase(folder: &Path) {
    for _ in 0..100 {
        if !folder.exists() || std::fs::remove_dir_all(folder).is_ok() {
            return;
        }
        // The engine ends only while this thread still takes its messages.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(100);
        while std::time::Instant::now() < until {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

impl Edge {
    pub fn new(hwnd: HWND, data: &Path, private: bool, extra: String, saver: bool, shields: Rc<Shields>, reading: Rc<Cell<bool>>, sink: Sink) -> Self {
        let data = if private { private_folder(data) } else { data.join("webview2") };
        Self(Rc::new(Inner { hwnd, data, disposable: !extra.is_empty(), extra, saver, sink, shields, reading, env: RefCell::new(Env::Unused) }))
    }

    pub fn open(&self, id: TabId, private: bool) -> Rc<dyn Page> {
        self.start(id, private, None)
    }

    fn start(&self, id: TabId, private: bool, popup: Option<EdgePopup>) -> Rc<dyn Page> {
        let page = Rc::new(EdgePage { id, private, sink: self.0.sink.clone(), view: RefCell::default(), want: RefCell::default() });
        let start = Start { page: page.clone(), popup };
        let env = match &mut *self.0.env.borrow_mut() {
            Env::Ready(e) => Some(e.clone()),
            Env::Starting(v) => {
                v.push(start);
                return page;
            }
            Env::Unused => None,
        };
        match env {
            Some(e) => self.create(&e, start),
            None => {
                *self.0.env.borrow_mut() = Env::Starting(vec![start]);
                self.launch();
            }
        }
        page
    }

    fn launch(&self) {
        let me = self.clone();
        let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |r, env| {
            let waiting = std::mem::replace(&mut *me.0.env.borrow_mut(), Env::Unused);
            let Env::Starting(waiting) = waiting else { return Ok(()) };
            match (r, env) {
                (Ok(()), Some(env)) => {
                    *me.0.env.borrow_mut() = Env::Ready(env.clone());
                    waiting.into_iter().for_each(|s| me.create(&env, s));
                }
                (r, _) => {
                    let why = r.err().map_or_else(String::new, |e| e.message());
                    waiting.iter().for_each(|s| (me.0.sink)(s.page.id, Event::Failed(why.clone())));
                }
            }
            Ok(())
        }));
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(format!("{ARGS}{}{}", if self.0.saver { LIGHT } else { "" }, self.0.extra));
            // Crash reports stay on this PC.
            options.set_is_custom_crash_reporting_enabled(true);
            options.set_are_browser_extensions_enabled(true);
            let options: ICoreWebView2EnvironmentOptions = options.into();
            if let Err(e) = CreateCoreWebView2EnvironmentWithOptions(
                None, &HSTRING::from(self.0.data.as_path()), &options, &done,
            ) {
                if let Env::Starting(v) = std::mem::replace(&mut *self.0.env.borrow_mut(), Env::Unused) {
                    v.iter().for_each(|s| (self.0.sink)(s.page.id, Event::Failed(e.message())));
                }
            }
        }
    }

    fn create(&self, env: &ICoreWebView2Environment, s: Start) {
        let (me, env2, id, private) = (self.clone(), env.clone(), s.page.id, s.page.private);
        let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, c| {
            let made = r.and_then(|()| c.ok_or_else(windows::core::Error::empty)).and_then(|c| me.wire(&env2, c, s));
            if let Err(e) = made {
                (me.0.sink)(id, Event::Failed(e.message()));
            }
            Ok(())
        }));
        let r = (|| unsafe {
            let env: ICoreWebView2Environment10 = env.cast()?;
            let o = env.CreateCoreWebView2ControllerOptions()?;
            o.SetIsInPrivateModeEnabled(private)?;
            env.CreateCoreWebView2ControllerWithOptions(self.0.hwnd, &o, &done)
        })();
        if let Err(e) = r {
            (self.0.sink)(id, Event::Failed(e.message()));
        }
    }

    fn wire(&self, env: &ICoreWebView2Environment, ctl: ICoreWebView2Controller, s: Start) -> Result<()> {
        let Start { page, popup } = s;
        let id = page.id;
        let mut token = 0i64;
        let t: *mut i64 = &mut token;
        // The page being shown, for deciding what is third-party.
        let at = Rc::new(RefCell::new(String::new()));
        // The load in progress. A cancelled one still reports its end, after the next has begun.
        let current = Rc::new(Cell::new(0u64));
        unsafe {
            let core = ctl.CoreWebView2()?;
            let set = core.Settings()?;
            set.cast::<ICoreWebView2Settings4>()?.SetIsPasswordAutosaveEnabled(false)?;
            let profile = core.cast::<ICoreWebView2_13>()?.Profile()?;
            profile.cast::<ICoreWebView2Profile3>()?
                .SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)?;
            core.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(shields::GPC), None)?;
            core.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(scripts::WATCH_LOGINS), None)?;

            let emit = {
                let sink = self.0.sink.clone();
                move |e: Event| sink(id, e)
            };

            let (e, a, cur, reading) = (emit.clone(), at.clone(), current.clone(), self.0.reading.clone());
            // A result that came back here after it was offered to the reading engine.
            let offered = RefCell::new(String::new());
            core.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |core, args| {
                let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
                let url = text(|p| args.Uri(p));
                let mut post = BOOL::default();
                args.RequestHeaders()?.Contains(w!("Content-Type"), &mut post)?;
                if let Some(clean) = (!post.as_bool()).then(|| shields::strip_tracking(&url)).flatten() {
                    args.SetCancel(true)?;
                    core.Navigate(&HSTRING::from(clean))?;
                    return Ok(());
                }
                if reading.get() && !post.as_bool() && leaves_search(&text(|p| core.Source(p)), &url) && offered.replace(url.clone()) != url {
                    args.SetCancel(true)?;
                    e(Event::Link(url));
                    return Ok(());
                }
                // An agent's click was looked at before, but a page may do more than its button says.
                if post.as_bool() && !matches!(crate::agent::acting(id), None | Some(crate::agent::Did::Agreed)) {
                    args.SetCancel(true)?;
                    crate::agent::stopped(id, "CONFIRMATION_REQUIRED: that would have sent something, which the user has not agreed to. Nothing was sent. Press the button that sends it, so that the user is asked.");
                    e(Event::Loading(false));
                    return Ok(());
                }
                let mut n = 0;
                args.NavigationId(&mut n)?;
                cur.set(n);
                *a.borrow_mut() = url;
                e(Event::Loading(true));
                Ok(())
            })), t)?;

            let (sh, a) = (self.0.shields.clone(), at.clone());
            core.add_ContentLoading(&ContentLoadingEventHandler::create(Box::new(move |core, _| {
                let Some(core) = core else { return Ok(()) };
                let url = a.borrow().clone();
                if let Some(js) = sh.page_css(&url) {
                    core.ExecuteScript(&HSTRING::from(js), None)?;
                }
                Ok(())
            })), t)?;

            let (e, sh, a) = (emit.clone(), self.0.shields.clone(), at.clone());
            core.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |core, args| {
                let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
                let mut n = 0;
                args.NavigationId(&mut n)?;
                if n != current.get() {
                    return Ok(());
                }
                let url = text(|p| core.Source(p));
                *a.borrow_mut() = url.clone();
                e(Event::Loading(false));
                if sh.active_for(&url) {
                    let (sh, c) = (sh.clone(), core.clone());
                    core.ExecuteScript(&HSTRING::from(shields::COLLECT), &ExecuteScriptCompletedHandler::create(
                        Box::new(move |_, found| {
                            if let Some(js) = sh.class_css(&url, &found) {
                                c.ExecuteScript(&HSTRING::from(js), None)?;
                            }
                            Ok(())
                        }),
                    ))?;
                }
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args {
                    e(Event::Message { from: text(|p| a.Source(p)), json: text(|p| a.WebMessageAsJson(p)) });
                }
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    e(Event::Url(text(|p| core.Source(p))));
                }
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    e(Event::Title(text(|p| core.DocumentTitle(p))));
                }
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.add_HistoryChanged(&HistoryChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    let (mut b, mut f) = (BOOL::default(), BOOL::default());
                    core.CanGoBack(&mut b)?;
                    core.CanGoForward(&mut f)?;
                    e(Event::History { back: b.as_bool(), forward: f.as_bool() });
                }
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.cast::<ICoreWebView2_15>()?.add_FaviconChanged(&FaviconChangedEventHandler::create(Box::new(move |core, _| {
                let Some(core) = core else { return Ok(()) };
                let e = e.clone();
                core.cast::<ICoreWebView2_15>()?.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                    &GetFaviconCompletedHandler::create(Box::new(move |_, s| {
                        e(Event::Icon(s.map(|s| read_all(&s)).unwrap_or_default()));
                        Ok(())
                    })))
            })), t)?;

            let e = emit.clone();
            core.cast::<ICoreWebView2_8>()?.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |core, _| {
                    if let Some(core) = core {
                        let mut on = BOOL::default();
                        core.cast::<ICoreWebView2_8>()?.IsDocumentPlayingAudio(&mut on)?;
                        e(Event::Audio(on.as_bool()));
                    }
                    Ok(())
                })), t)?;

            let e = emit.clone();
            core.add_ContainsFullScreenElementChanged(&ContainsFullScreenElementChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    let mut on = BOOL::default();
                    core.ContainsFullScreenElement(&mut on)?;
                    if on.as_bool() && crate::agent::acting(id).is_some() {
                        // Only the user may give a page the whole screen.
                        core.ExecuteScript(w!("document.exitFullscreen()"), None)?;
                        return Ok(());
                    }
                    e(Event::Fullscreen(on.as_bool()));
                }
                Ok(())
            })), t)?;

            let (e, me) = (emit.clone(), self.clone());
            core.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |core, args| {
                let Some(args) = args else { return Ok(()) };
                let mut clicked = BOOL::default();
                args.IsUserInitiated(&mut clicked)?;
                args.SetHandled(true)?;
                // The engine takes a click made by a script of ours, as agents use, for one by the user.
                if !clicked.as_bool() || crate::agent::acting(id).is_some() {
                    e(Event::Blocked(text(|p| args.Uri(p))));
                    return Ok(());
                }
                let url = text(|p| args.Uri(p));
                if me.0.reading.get() && core.is_some_and(|c| leaves_search(&text(|p| c.Source(p)), &url)) {
                    e(Event::Open { url, background: down(VK_CONTROL.0) });
                    return Ok(());
                }
                let deferral = args.GetDeferral()?;
                let popup = EdgePopup { edge: me.clone(), args, deferral };
                e(Event::Popup { popup: Box::new(popup), background: down(VK_CONTROL.0) });
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                let what = match kind {
                    COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camera",
                    COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "microphone",
                    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "location",
                    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "notifications",
                    COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "clipboard",
                    // Autoplay and the like keep the engine's own rule.
                    _ => return Ok(()),
                };
                let deferral = args.GetDeferral()?;
                let site = shields::site(&text(|p| args.Uri(p))).to_string();
                // Our own store remembers the answer, so both engines share it.
                if let Ok(a3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    a3.SetSavesInProfile(false)?;
                }
                e(Event::Permission(Ask { site, what, answer: Some(Box::new(move |yes| {
                    let _ = args.SetState(if yes { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY });
                    let _ = deferral.Complete();
                })) }));
                Ok(())
            })), t)?;

            let (e, disposable) = (emit.clone(), self.0.disposable);
            core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args.filter(|_| disposable || crate::agent::acting(id).is_some()) {
                    a.SetCancel(true)?;
                    a.SetHandled(true)?;
                    crate::agent::stopped(id, "Agents cannot download files. Ask the user to do it.");
                    return Ok(());
                }
                e(Event::Download);
                Ok(())
            })), t)?;

            let (e, env9) = (emit.clone(), env.cast::<ICoreWebView2Environment9>()?);
            core.cast::<ICoreWebView2_11>()?.add_ContextMenuRequested(&ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                match args {
                    Some(a) => context_menu(&env9, &a, &e),
                    None => Ok(()),
                }
            })), t)?;

            let e = emit.clone();
            core.add_WindowCloseRequested(&WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                e(Event::Closed);
                Ok(())
            })), t)?;

            let e = emit.clone();
            core.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(a) = args {
                    a.ProcessFailedKind(&mut kind)?;
                }
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                {
                    e(Event::Crashed);
                }
                Ok(())
            })), t)?;

            let e = emit.clone();
            ctl.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let (mut kind, mut vk) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
                args.KeyEventKind(&mut kind)?;
                args.VirtualKey(&mut vk)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                    return Ok(());
                }
                if vk == 0x1b {
                    // The page gets it as well.
                    e(Event::Key(Cmd::Leave));
                }
                // Find, print and zoom keep the engine's own handling.
                match command(vk, down(VK_CONTROL.0), down(VK_SHIFT.0), down(VK_MENU.0)) {
                    None | Some(Cmd::Find | Cmd::Print | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset) => {}
                    Some(c) => {
                        args.SetHandled(true)?;
                        e(Event::Key(c));
                    }
                }
                Ok(())
            })), t)?;

            let (e, sh, env) = (emit, self.0.shields.clone(), env.clone());
            core.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let req = args.Request()?;
                let headers = req.Headers()?;
                let mut kind = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut kind)?;
                let quiet = matches!(kind, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT);
                if crate::agent::holds(id, &text(|p| req.Method(p)), &text(|p| req.Uri(p)), quiet) {
                    return args.SetResponse(&env.CreateWebResourceResponse(None, 403, w!("Held"), w!(""))?);
                }
                let page = at.borrow();
                if !sh.active_for(&page) {
                    return Ok(());
                }
                headers.SetHeader(w!("Sec-GPC"), w!("1"))?;
                let url = text(|p| req.Uri(p));
                let kind = match kind {

                    // The page itself is never blocked; a document inside it can be.
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT if same_page(&url, &page) => return Ok(()),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
                    | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
                    _ => "other",
                };
                if sh.blocks(&url, &page, kind) {
                    args.SetResponse(&env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?)?;
                    e(Event::Blocked(url));
                }
                Ok(())
            })), t)?;
            core.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;

            let want = page.want.take();
            ctl.SetBounds(want.place)?;
            ctl.SetIsVisible(want.visible)?;
            *page.view.borrow_mut() = Some((ctl.clone(), core.clone()));
            if let Some(p) = popup {
                p.args.SetNewWindow(&core)?;
                p.deferral.Complete()?;
            } else if let Some(url) = want.url {
                core.Navigate(&HSTRING::from(url))?;
            }
            if want.focus {
                ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
            }
        }
        Ok(())
    }
}

struct EdgePopup {
    edge: Edge,
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl Popup for EdgePopup {
    fn open(self: Box<Self>, tab: TabId, private: bool) -> Rc<dyn Page> {
        let edge = self.edge.clone();
        edge.start(tab, private, Some(*self))
    }
}

/// What was asked of a page before its engine was ready.
#[derive(Default)]
struct Want {
    url: Option<String>,
    place: RECT,
    visible: bool,
    focus: bool,
}

struct EdgePage {
    sink: Sink,
    id: TabId,
    private: bool,
    view: RefCell<Option<(ICoreWebView2Controller, ICoreWebView2)>>,
    want: RefCell<Want>,
}

impl EdgePage {
    /// Runs `f` on the live view; a page that is still starting ignores it.
    fn with(&self, f: impl FnOnce(&ICoreWebView2Controller, &ICoreWebView2) -> Result<()>) -> bool {
        let v = self.view.borrow().clone();
        v.is_some_and(|(c, w)| f(&c, &w).is_ok())
    }
}

impl Page for EdgePage {
    fn go(&self, url: &str) {
        if self.view.borrow().is_none() {
            self.want.borrow_mut().url = Some(url.into());
        }
        self.with(|_, w| unsafe { w.Navigate(&HSTRING::from(url)) });
    }
    fn back(&self) {
        self.with(|_, w| unsafe { w.GoBack() });
    }
    fn forward(&self) {
        self.with(|_, w| unsafe { w.GoForward() });
    }
    fn reload(&self) {
        self.with(|_, w| unsafe { w.Reload() });
    }
    fn stop(&self) {
        self.with(|_, w| unsafe { w.Stop() });
    }
    fn place(&self, r: RECT) {
        self.want.borrow_mut().place = r;
        self.with(|c, _| unsafe { c.SetBounds(r) });
    }
    fn show(&self, visible: bool) {
        self.want.borrow_mut().visible = visible;
        self.with(|c, w| unsafe {
            // Showing a sleeping page also wakes it.
            c.SetIsVisible(visible)?;
            // Microsoft advises against using this together with sleeping, which lowers it as well. But
            // sleep comes a minute later, and until then it saves a lot: 231 - 257 MB instead of 482 with
            // four tabs, measured 5 s after they were hidden. Nor does it cost anything once they sleep.
            w.cast::<ICoreWebView2_19>()?.SetMemoryUsageTargetLevel(if visible {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            })
        });
    }
    fn focus(&self) {
        self.want.borrow_mut().focus = true;
        self.with(|c, _| unsafe { c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) });
    }
    fn zoom(&self, factor: f64) {
        self.with(|c, _| unsafe { c.SetZoomFactor(factor) });
    }
    fn eval(&self, js: &str, done: Box<dyn FnOnce(String)>) {
        let done = Rc::new(Cell::new(Some(done)));
        let d = done.clone();
        let sent = self.with(|_, w| unsafe {
            w.ExecuteScript(&HSTRING::from(js), &ExecuteScriptCompletedHandler::create(Box::new(move |_, r| {
                if let Some(f) = d.take() {
                    f(r);
                }
                Ok(())
            })))
        });
        if !sent {
            if let Some(f) = done.take() {
                f("null".into());
            }
        }
    }
    fn shot(&self, to: PathBuf, done: Box<dyn FnOnce(bool)>) {
        self.with(|_, w| unsafe {
            let s = SHCreateStreamOnFileEx(&HSTRING::from(to.as_path()), (STGM_CREATE | STGM_WRITE).0, 0x80, true, None)?;
            let keep = s.clone();
            w.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &s, &CapturePreviewCompletedHandler::create(Box::new(move |r| {
                drop(keep);
                done(r.is_ok());
                Ok(())
            })))
        });
    }
    fn sleep(&self) {
        // A page may refuse, one that holds a lock for example. It is asked again later.
        let (sink, id) = (self.sink.clone(), self.id);
        let sent = self.with(|_, w| unsafe {
            w.cast::<ICoreWebView2_3>()?.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(move |r, ok| {
                sink(id, Event::Asleep(r.is_ok() && ok));
                Ok(())
            })))
        });
        if !sent {
            (self.sink)(self.id, Event::Asleep(false));
        }
    }
    fn wake(&self) {
        self.with(|_, w| unsafe { w.cast::<ICoreWebView2_3>()?.Resume() });
    }
    fn mute(&self, on: bool) {
        self.with(|_, w| unsafe { w.cast::<ICoreWebView2_8>()?.SetIsMuted(on) });
    }
    fn find(&self, text: &str) {
        self.with(|_, w| unsafe {
            let env = w.cast::<ICoreWebView2_2>()?.Environment()?;
            let o = env.cast::<ICoreWebView2Environment15>()?.CreateFindOptions()?;
            o.SetFindTerm(&HSTRING::from(text))?;
            w.cast::<ICoreWebView2_28>()?.Find()?.Start(&o, None)
        });
    }
    fn find_next(&self) {
        self.with(|_, w| unsafe { w.cast::<ICoreWebView2_28>()?.Find()?.FindNext() });
    }
    fn find_stop(&self) {
        self.with(|_, w| unsafe { w.cast::<ICoreWebView2_28>()?.Find()?.Stop() });
    }
    fn cookies(&self, url: &str) {
        let (sink, id) = (self.sink.clone(), self.id);
        self.with(|_, w| unsafe {
            w.cast::<ICoreWebView2_2>()?.CookieManager()?.GetCookies(&HSTRING::from(url), &GetCookiesCompletedHandler::create(Box::new(move |_, list| {
                let mut n = 0;
                if let Some(l) = list {
                    l.Count(&mut n)?;
                }
                sink(id, Event::Cookies(n as usize));
                Ok(())
            })))
        });
    }
    fn forget(&self, url: Option<&str>) {
        self.with(|_, w| unsafe {
            let Some(url) = url else {
                return w.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile2>()?
                    .ClearBrowsingDataAll(&ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            };
            let jar = w.cast::<ICoreWebView2_2>()?.CookieManager()?;
            let j = jar.clone();
            jar.GetCookies(&HSTRING::from(url), &GetCookiesCompletedHandler::create(Box::new(move |_, list| {
                let Some(l) = list else { return Ok(()) };
                let mut n = 0;
                l.Count(&mut n)?;
                for i in 0..n {
                    j.DeleteCookie(&l.GetValueAtIndex(i)?)?;
                }
                Ok(())
            })))?;
            let origin = url.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
            let what = serde_json::json!({ "origin": origin, "storageTypes": "all" }).to_string();
            w.CallDevToolsProtocolMethod(w!("Storage.clearDataForOrigin"), &HSTRING::from(what),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))))
        });
    }
    fn extensions(&self, change: ExtensionChange) {
        let (sink, id) = (self.sink.clone(), self.id);
        self.with(|_, w| unsafe {
            let p: ICoreWebView2Profile7 = w.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
            let all = p.clone();
            // Every way ends with the list as it then is, or with what went wrong.
            let end = move |r: Result<()>| match r {
                Err(e) => sink(id, Event::Extensions(Err(e.message()))),
                Ok(()) => {
                    let s = sink.clone();
                    let _ = all.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, l| {
                        s(id, Event::Extensions(Ok(l.map(|l| extension_list(&l)).unwrap_or_default().into_iter().map(|e| e.1).collect())));
                        Ok(())
                    })));
                }
            };
            match change {
                ExtensionChange::None => end(Ok(())),
                ExtensionChange::Add(dir) => p.AddBrowserExtension(&HSTRING::from(dir.as_path()),
                    &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |r, _| {
                        end(r);
                        Ok(())
                    })))?,
                ExtensionChange::Turn(..) | ExtensionChange::Remove(_) => {
                    p.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, l| {
                        let (name, on) = match &change {
                            ExtensionChange::Turn(n, on) => (n, Some(*on)),
                            ExtensionChange::Remove(n) => (n, None),
                            _ => return Ok(()),
                        };
                        let found = l.map(|l| extension_list(&l)).unwrap_or_default().into_iter().find(|e| e.1.id == *name);
                        let Some((x, _)) = found else { return Ok(end(Ok(()))) };
                        match on {
                            Some(on) => x.Enable(on, &BrowserExtensionEnableCompletedHandler::create(Box::new(move |r| Ok(end(r))))),
                            None => x.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |r| Ok(end(r))))),
                        }
                    })))?
                }
            }
            Ok(())
        });
    }
    fn print(&self) {
        self.with(|_, w| unsafe { w.cast::<ICoreWebView2_16>()?.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER) });
    }
    fn devtools(&self) {
        self.with(|_, w| unsafe { w.OpenDevToolsWindow() });
    }
}

/// Adds our commands to the engine's right-click menu, which already suits what was clicked
/// (link, picture, text field), and takes out the ones that lead to Microsoft services.
unsafe fn context_menu(env: &ICoreWebView2Environment9, args: &ICoreWebView2ContextMenuRequestedEventArgs, emit: &(impl Fn(Event) + Clone + 'static)) -> Result<()> {
    let items = args.MenuItems()?;
    let at = args.ContextMenuTarget()?;
    let is = |f: &dyn Fn(*mut BOOL) -> Result<()>| {
        let mut b = BOOL::default();
        f(&mut b).is_ok() && b.as_bool()
    };
    let selected = is(&|b| at.HasSelection(b));
    let special = is(&|b| at.HasLinkUri(b)) || is(&|b| at.HasSourceUri(b)) || is(&|b| at.IsEditable(b));
    let names = || -> Result<Vec<String>> {
        let mut n = 0;
        items.Count(&mut n)?;
        (0..n).map(|i| Ok(text(|p| items.GetValueAtIndex(i)?.Name(p)))).collect()
    };
    if cfg!(debug_assertions) && std::env::var_os("PANE_MENU").is_some() {
        eprintln!("menu {:?}", names()?);
    }
    const DROP: [&str; 9] = ["share", "webCapture", "webSelect", "createQrCode", "shareLink", "searchTheWeb", "moreTools", "openLinkInNewWindow", "copyLinkToHighlight"];
    for (i, n) in names()?.iter().enumerate().rev() {
        if DROP.contains(&n.as_str()) {
            items.RemoveValueAtIndex(i as u32)?;
        }
    }
    let line = || env.CreateContextMenuItem(w!(""), None::<&IStream>, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR);
    let add = |i: &mut u32, label: &str, make: Box<dyn Fn() -> Event>| -> Result<()> {
        // A label's "&" would underline the next letter.
        let m = env.CreateContextMenuItem(&HSTRING::from(label.replace('&', "&&")), None::<&IStream>, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND)?;
        let e = emit.clone();
        let mut token = 0;
        m.add_CustomItemSelected(&CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
            e(make());
            Ok(())
        })), &mut token)?;
        items.InsertValueAtIndex(*i, &m)?;
        *i += 1;
        Ok(())
    };
    if is(&|b| at.HasLinkUri(b)) {
        let url = text(|p| at.LinkUri(p));
        if url.starts_with("http") {
            add(&mut 0, "Open link in new tab", Box::new(move || Event::Open { url: url.clone(), background: true }))?;
        }
    }
    if selected {
        let s = text(|p| at.SelectionText(p)).split_whitespace().collect::<Vec<_>>().join(" ");
        let short: String = s.chars().take(30).collect();
        let mut i = names()?.iter().position(|n| n == "copy").map_or(0, |p| p as u32 + 1);
        let url = search(&s.chars().take(500).collect::<String>());
        add(&mut i, &format!("Search {} for \u{201c}{short}{}\u{201d}", search_name(), if short.len() < s.len() { "\u{2026}" } else { "" }), Box::new(move || Event::Open { url: url.clone(), background: false }))?;
    }
    if !special && !selected {
        let all = names()?;
        let mut i = all.iter().position(|n| n == "inspectElement").unwrap_or(all.len()) as u32;
        for (label, c) in [("Reader view", Cmd::Reader), ("Hide part of the page", Cmd::Pick)] {
            add(&mut i, label, Box::new(move || Event::Key(c)))?;
        }
        items.InsertValueAtIndex(i, &line()?)?;
        i += 1;
        for (label, c) in [("Create QR code for this page", Cmd::Qr), ("Translate to English (Google)", Cmd::Translate)] {
            add(&mut i, label, Box::new(move || Event::Key(c)))?;
        }
        items.InsertValueAtIndex(i, &line()?)?;
        i += 1;
        add(&mut i, "View page source", Box::new(|| Event::Key(Cmd::Source)))?;
    }
    // No line may lead, end or double up.
    let mut i = 0;
    let mut open = false;
    loop {
        let mut n = 0;
        items.Count(&mut n)?;
        if i >= n {
            break;
        }
        let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND::default();
        items.GetValueAtIndex(i)?.Kind(&mut kind)?;
        let sep = kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR;
        if sep && (!open || i + 1 == n) {
            items.RemoveValueAtIndex(i)?;
            continue;
        }
        open = !sep;
        i += 1;
    }
    Ok(())
}

unsafe fn extension_list(l: &ICoreWebView2BrowserExtensionList) -> Vec<(ICoreWebView2BrowserExtension, Extension)> {
    let mut n = 0;
    let _ = l.Count(&mut n);
    (0..n).filter_map(|i| {
        let x = l.GetValueAtIndex(i).ok()?;
        let mut on = BOOL::default();
        x.IsEnabled(&mut on).ok()?;
        let e = Extension { id: text(|p| x.Id(p)), name: text(|p| x.Name(p)), on: on.as_bool() };
        Some((x, e))
    })
    // Parts of the engine itself, which it lists as well.
    .filter(|(_, e)| !matches!(e.name.as_str(), "Microsoft Clipboard Extension" | "Microsoft Edge PDF Viewer"))
    .collect()
}

impl Drop for EdgePage {
    fn drop(&mut self) {
        if let Some((c, _)) = self.view.take() {
            unsafe {
                let _ = c.Close();
            }
        }
    }
}

/// Whether a link leads from a search engine to a site of someone else that is safe to ask for twice.
fn leaves_search(from: &str, to: &str) -> bool {
    to.starts_with("http") && is_search(from) && shields::family(shields::site(from)) != shields::family(shields::site(to)) && !shields::delicate(to)
}

fn down(vk: u16) -> bool {
    unsafe { GetKeyState(vk.into()) < 0 }
}

fn same_page(a: &str, b: &str) -> bool {
    let cut = |s: &str| s.split('#').next().unwrap_or("").to_string();
    cut(a) == cut(b)
}

fn text(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    if f(&mut p).is_err() {
        return String::new();
    }
    take_pwstr(p)
}

fn read_all(s: &IStream) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    // An icon larger than a megabyte is not an icon.
    while out.len() < 1 << 20 {
        let mut n = 0;
        let r = unsafe { s.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n)) };
        if r.is_err() || n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    out
}
