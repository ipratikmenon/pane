//! Pages in the system's WebKit: one WKWebView for each tab that needs it.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_web_kit::*;

use super::{app, later, rules, App};
use crate::core::{leaves_search, Kind, TabId};
use crate::shields::{self, site};
use crate::store::Choice;

/// What all WebKit pages share. Made with the first one: until then WebKit has not started.
pub struct Engine {
    pub store: Retained<WKWebsiteDataStore>,
    agent: Retained<NSString>,
    pub rules: rules::Rules,
}

impl Engine {
    pub fn new(a: &App) -> Self {
        // SAFETY: called on the main thread.
        let store = unsafe {
            if a.private {
                WKWebsiteDataStore::nonPersistentDataStore(a.mtm)
            } else if a.data == crate::data() {
                WKWebsiteDataStore::defaultDataStore(a.mtm)
            } else {
                // WebKit chooses the folder itself (~/Library/WebKit/io.github.ipratikmenon.pane/WebsiteDataStore/ID).
                WKWebsiteDataStore::dataStoreForIdentifier(&number(id_of(&a.data)), a.mtm)
            }
        };
        // The same words as Safari here: sites look for its version.
        let version = NSBundle::bundleWithPath(&NSString::from_str("/Applications/Safari.app"))
            .and_then(|b| b.objectForInfoDictionaryKey(&NSString::from_str("CFBundleShortVersionString")))
            .and_then(|v| v.downcast::<NSString>().ok()).map_or_else(|| "18.5".into(), |v| v.to_string());
        Self { store, agent: NSString::from_str(&format!("Version/{version} Safari/605.1.15")), rules: rules::Rules::new(a) }
    }
}

/// The same folder always gives the same number (FNV-1a, twice).
fn id_of(p: &Path) -> [u8; 16] {
    let p = p.canonicalize().unwrap_or_else(|_| p.into());
    let hash = |seed: u64| p.as_os_str().as_encoded_bytes().iter().fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    let mut id = [0; 16];
    id[..8].copy_from_slice(&hash(0xcbf2_9ce4_8422_2325).to_be_bytes());
    id[8..].copy_from_slice(&hash(0x9e37_79b9_7f4a_7c15).to_be_bytes());
    // A number of the kind "made from something else".
    id[6] = id[6] & 0x0f | 0x80;
    id[8] = id[8] & 0x3f | 0x80;
    id
}

/// Foundation takes the bytes in a way that `objc2` does not let through, so it gets the number as text.
fn number(id: [u8; 16]) -> Retained<NSUUID> {
    let h: Vec<String> = id.chunks(2).map(|c| format!("{:02X}{:02X}", c[0], c[1])).collect();
    let s = format!("{}{}-{}-{}-{}-{}{}{}", h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
    NSUUID::initWithUUIDString(NSUUID::alloc(), &NSString::from_str(&s)).expect("a number of the right form")
}

define_class!(
    /// WebKit's view, with a menu that has only what works here.
    // SAFETY: only the menu is changed.
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneWebView"]
    pub struct View;

    // SAFETY: the signature is that of NSView.
    impl View {
        #[unsafe(method(willOpenMenu:withEvent:))]
        fn will_open(&self, menu: &NSMenu, _: &NSEvent) {
            for i in &menu.itemArray() {
                let Some(id) = i.identifier() else { continue };
                match id.to_string().trim_start_matches("WKMenuItemIdentifier") {
                    "DownloadLinkedFile" | "DownloadImage" | "DownloadMedia" => menu.removeItem(&i),
                    "OpenLinkInNewWindow" => i.setTitle(&NSString::from_str("Open Link in New Tab")),
                    "OpenImageInNewWindow" => i.setTitle(&NSString::from_str("Open Image in New Tab")),
                    "OpenMediaInNewWindow" => i.setTitle(&NSString::from_str("Open Video in New Tab")),
                    "OpenFrameInNewWindow" => i.setTitle(&NSString::from_str("Open Frame in New Tab")),
                    _ => {}
                }
            }
        }
    }
);

pub struct Vars {
    pub id: TabId,
    view: OnceCell<Retained<View>>,
    /// The page on its way was asked for by Pane, so where it goes has been decided.
    own: Cell<bool>,
    /// The page did not open. What the view says about its address is about the page before it.
    failed: Cell<bool>,
    shielded: Cell<bool>,
    /// Its icon and ad slots have been looked for.
    seen: RefCell<String>,
    pub downloads: Cell<u32>,
    files: RefCell<Vec<(Retained<WKDownload>, PathBuf)>>,
}

const WATCHED: [&str; 5] = ["title", "URL", "loading", "canGoBack", "canGoForward"];

define_class!(
    /// A tab's page, and what WebKit tells about it.
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PaneWebPage"]
    #[ivars = Vars]
    pub struct WebPage;

    // SAFETY: nothing to keep.
    unsafe impl NSObjectProtocol for WebPage {}

    // SAFETY: the signatures are those of the system.
    impl WebPage {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(&self, key: Option<&NSString>, _: Option<&AnyObject>, _: Option<&AnyObject>, _: *mut std::ffi::c_void) {
            let key = key.map(|k| k.to_string()).unwrap_or_default();
            // The view may tell this in the middle of a call made by Pane.
            let id = self.ivars().id;
            later(move |a| {
                if let Some(w) = a.web(id) {
                    w.news(a, &key);
                }
            });
        }
    }

    // SAFETY: the signatures are those of the protocol.
    unsafe impl WKNavigationDelegate for WebPage {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, _: &WKWebView, act: &WKNavigationAction, answer: &DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let Some(a) = app() else { return answer.call((WKNavigationActionPolicy::Cancel,)) };
            answer.call((self.goes(&a, act),));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(&self, _: &WKWebView, r: &WKNavigationResponse, answer: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>) {
            // SAFETY: a plain question.
            let (shows, http) = unsafe { (r.canShowMIMEType(), r.response().downcast::<NSHTTPURLResponse>()) };
            let file = http.ok().and_then(|h| h.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition"))).is_some_and(|v| v.to_string().trim_start().to_ascii_lowercase().starts_with("attachment"));
            answer.call((if shows && !file { WKNavigationResponsePolicy::Allow } else { WKNavigationResponsePolicy::Download },));
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn committed(&self, _: &WKWebView, _: Option<&WKNavigation>) {
            self.ivars().own.set(false);
            self.ivars().seen.borrow_mut().clear();
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, v: &WKWebView, _: Option<&WKNavigation>) {
            self.look(false);
            let id = self.ivars().id;
            // A page without a title is known by its address.
            // SAFETY: plain questions.
            let (title, url) = unsafe { (v.title(), v.URL()) };
            if let (true, Some(_)) = (title.is_none_or(|t| t.is_empty()), url) {
                later(move |a| {
                    let v = a.core.borrow_mut().on_title(id, "");
                    a.act(v);
                });
            }
            // Many advertisements come a little later than the page.
            super::after(2.0, move |a| if let Some(w) = a.web(id) { w.look(true) });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_early(&self, _: &WKWebView, _: Option<&WKNavigation>, e: &NSError) {
            self.failed(e);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed_late(&self, _: &WKWebView, _: Option<&WKNavigation>, _: &NSError) {
            // Part of the page is there; it stays.
            self.ivars().own.set(false);
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn challenge(&self, _: &WKWebView, c: &NSURLAuthenticationChallenge, answer: &DynBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>) {
            let space = c.protectionSpace();
            let kind = space.authenticationMethod().to_string();
            let asks = ["NSURLAuthenticationMethodDefault", "NSURLAuthenticationMethodHTTPBasic", "NSURLAuthenticationMethodHTTPDigest"].contains(&kind.as_str());
            let Some(a) = app().filter(|_| asks && c.previousFailureCount() < 3) else {
                // Certificates above all: the system decides, and a bad one ends the load.
                let how = if asks { NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge } else { NSURLSessionAuthChallengeDisposition::PerformDefaultHandling };
                return answer.call((how, std::ptr::null_mut()));
            };
            let answer = answer.copy();
            let safe = if space.receivesCredentialSecurely() { "" } else { " Others on the network could read them." };
            a.ask_login(&format!("{} asks for a name and a password", space.host()), &format!("They are sent to this site only and are not kept.{safe}"), move |x| match x {
                Some((name, word)) => {
                    let c = NSURLCredential::initWithUser_password_persistence(NSURLCredential::alloc(), &NSString::from_str(&name), &NSString::from_str(&word), NSURLCredentialPersistence::ForSession);
                    answer.call((NSURLSessionAuthChallengeDisposition::UseCredential, Retained::as_ptr(&c).cast_mut()));
                }
                None => answer.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut())),
            });
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn crashed(&self, _: &WKWebView) {
            let id = self.ivars().id;
            later(move |a| a.note(id, "This page crashed. Press Reload to open it again.", Some("Crashed: press Reload")));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_download(&self, _: &WKWebView, _: &WKNavigationAction, d: &WKDownload) {
            self.download(d);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_download(&self, _: &WKWebView, _: &WKNavigationResponse, d: &WKDownload) {
            self.download(d);
        }
    }

    // SAFETY: the signatures are those of the protocol.
    unsafe impl WKUIDelegate for WebPage {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create(&self, from: &WKWebView, conf: &WKWebViewConfiguration, act: &WKNavigationAction, _: &WKWindowFeatures) -> Option<Retained<WKWebView>> {
            (|| {
                let a = app()?;
                // SAFETY: plain questions.
                let (to, here) = unsafe { (address(act.request().URL()), address(from.URL())) };
                if leaves_search(&here, &to) && a.core.borrow().choose(&to) == Kind::Press {
                    later(move |a| {
                        let v = a.core.borrow_mut().open(&to);
                        a.act(v);
                    });
                    return None;
                }
                let new = a.adopt(self.ivars().id)?;
                let page = WebPage::make(&a, new, Some(conf));
                let view = page.view().clone();
                a.webs.borrow_mut().insert(new, page);
                later(move |a| {
                    let v = a.core.borrow_mut().select_id(new);
                    a.act(v);
                });
                Some(Retained::into_super(view))
            })()
        }

        #[unsafe(method(webViewDidClose:))]
        fn closed(&self, _: &WKWebView) {
            let id = self.ivars().id;
            later(move |a| {
                let v = a.core.borrow_mut().close(id);
                a.act(v);
            });
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(&self, _: &WKWebView, m: &NSString, f: &WKFrameInfo, answer: &DynBlock<dyn Fn()>) {
            let answer = answer.copy();
            let Some(a) = app() else { return answer.call(()) };
            a.ask(&says(f), &cut(m), &["OK"], move |_| answer.call(()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(&self, _: &WKWebView, m: &NSString, f: &WKFrameInfo, answer: &DynBlock<dyn Fn(Bool)>) {
            let answer = answer.copy();
            let Some(a) = app() else { return answer.call((Bool::NO,)) };
            a.ask(&says(f), &cut(m), &["OK", "Cancel"], move |n| answer.call((Bool::new(n == 0),)));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(&self, _: &WKWebView, m: &NSString, text: Option<&NSString>, f: &WKFrameInfo, answer: &DynBlock<dyn Fn(*mut NSString)>) {
            let answer = answer.copy();
            let Some(a) = app() else { return answer.call((std::ptr::null_mut(),)) };
            a.ask_text(&says(f), &cut(m), &text.map(|t| t.to_string()).unwrap_or_default(), move |s| match s {
                Some(s) => {
                    let s = NSString::from_str(&s);
                    answer.call((Retained::as_ptr(&s).cast_mut(),));
                }
                None => answer.call((std::ptr::null_mut(),)),
            });
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn capture(&self, _: &WKWebView, o: &WKSecurityOrigin, _: &WKFrameInfo, kind: WKMediaCaptureType, answer: &DynBlock<dyn Fn(WKPermissionDecision)>) {
            let answer = answer.copy();
            let give = |ok: bool| if ok { WKPermissionDecision::Grant } else { WKPermissionDecision::Deny };
            let Some(a) = app() else { return answer.call((give(false),)) };
            let (names, words): (&'static [&'static str], &str) = match kind {
                WKMediaCaptureType::Camera => (&["camera"], "your camera"),
                WKMediaCaptureType::Microphone => (&["microphone"], "your microphone"),
                _ => (&["camera", "microphone"], "your camera and microphone"),
            };
            // SAFETY: a plain question.
            let host = unsafe { o.host() }.to_string();
            a.permission(&host, names, words, move |ok| answer.call((give(ok),)));
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn choose_file(&self, _: &WKWebView, p: &WKOpenPanelParameters, _: &WKFrameInfo, answer: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>) {
            let answer = answer.copy();
            let Some(a) = app() else { return answer.call((std::ptr::null_mut(),)) };
            let panel = NSOpenPanel::openPanel(a.mtm);
            // SAFETY: plain questions.
            let (many, folders) = unsafe { (p.allowsMultipleSelection(), p.allowsDirectories()) };
            panel.setAllowsMultipleSelection(many);
            panel.setCanChooseDirectories(folders);
            panel.setCanChooseFiles(true);
            let of = panel.clone();
            panel.beginSheetModalForWindow_completionHandler(&a.window, &RcBlock::new(move |r: NSModalResponse| {
                let urls = of.URLs();
                answer.call((if r == NSModalResponseOK { Retained::as_ptr(&urls).cast_mut() } else { std::ptr::null_mut() },));
            }));
        }
    }

    // SAFETY: the signatures are those of the protocol.
    unsafe impl WKDownloadDelegate for WebPage {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn where_to(&self, d: &WKDownload, _: &NSURLResponse, name: &NSString, answer: &DynBlock<dyn Fn(*mut NSURL)>) {
            let dir = super::home().join("Downloads");
            let _ = std::fs::create_dir_all(&dir);
            let to = free_name(&dir, &name.to_string());
            if let Some(a) = app() {
                a.notice(&format!("Downloading {}", to.file_name().unwrap_or_default().to_string_lossy()));
            }
            let url = NSURL::fileURLWithPath(&NSString::from_str(&to.to_string_lossy()));
            self.ivars().files.borrow_mut().push((d.retain(), to));
            answer.call((Retained::as_ptr(&url).cast_mut(),));
        }

        #[unsafe(method(downloadDidFinish:))]
        fn done(&self, d: &WKDownload) {
            if let (Some(p), Some(a)) = (self.over(d), app()) {
                mark(&p);
                a.notice(&format!("Saved {} in Downloads", p.file_name().unwrap_or_default().to_string_lossy()));
            }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn not_done(&self, d: &WKDownload, e: &NSError, _: Option<&NSData>) {
            let p = self.over(d);
            if let Some(a) = app() {
                let name = p.as_ref().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned();
                a.notice(&format!("{name} was not saved: {}", e.localizedDescription()));
            }
        }
    }
);

fn address(u: Option<Retained<NSURL>>) -> String {
    u.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default()
}

fn says(f: &WKFrameInfo) -> String {
    // SAFETY: plain questions.
    let host = unsafe { f.securityOrigin().host() }.to_string();
    if host.is_empty() { "This page says".into() } else { format!("{host} says") }
}

/// A page may say a lot; a window must not grow out of the screen.
fn cut(s: &NSString) -> String {
    s.to_string().chars().take(1500).collect()
}

/// A name in the folder that no file has yet. The site chose `name`, so nothing in it is trusted.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let last = name.rsplit(['/', '\\', ':']).next().unwrap_or("");
    let mut s: String = last.chars().filter(|c| !c.is_control() && !('\u{202a}'..='\u{202e}').contains(c) && !('\u{2066}'..='\u{2069}').contains(c)).collect();
    s = s.trim().trim_start_matches('.').trim().into();
    if s.is_empty() {
        s = "download".into();
    }
    let (stem, end) = match s.rfind('.').filter(|i| *i > 0 && s.len() - i <= 12) {
        Some(i) => (&s[..i], &s[i..]),
        None => (s.as_str(), ""),
    };
    let mut stem = stem.to_string();
    while stem.len() > 180 {
        stem.pop();
    }
    (1..).map(|n| dir.join(if n == 1 { format!("{stem}{end}") } else { format!("{stem} ({n}){end}") })).find(|p| p.symlink_metadata().is_err()).unwrap_or_default()
}

/// Marks a file as one from the web, so that the system checks a program before it starts. Without the address: a
/// private window must not leave it behind.
fn mark(p: &Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    let name = |s: &str| NSString::from_str(s);
    let v = NSDictionary::<NSString, NSString>::from_retained_objects(&[&*name("LSQuarantineType"), &*name("LSQuarantineAgentName")], &[name("LSQuarantineTypeWebDownload"), name("Pane")]);
    // SAFETY: the value is of the kind that this key asks for.
    let _ = unsafe { url.setResourceValue_forKey_error(Some(&v), NSURLQuarantinePropertiesKey) };
}

impl WebPage {
    pub fn view(&self) -> &Retained<View> {
        self.ivars().view.get().expect("made in `make`")
    }

    /// `conf`: the one WebKit gives for a window that a page opens. It ties the new page to the one that opened it.
    pub fn make(a: &App, id: TabId, conf: Option<&WKWebViewConfiguration>) -> Retained<Self> {
        let mtm = a.mtm;
        let e = a.engine();
        let this = Self::alloc(mtm).set_ivars(Vars {
            id, view: OnceCell::new(), own: Cell::new(false), failed: Cell::new(false), shielded: Cell::new(false), seen: RefCell::default(), downloads: Cell::new(0), files: RefCell::default(),
        });
        // SAFETY: the plain initialiser of NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: all of it on the main thread, with objects of the right kinds.
        let view: Retained<View> = unsafe {
            let c = conf.map_or_else(|| WKWebViewConfiguration::new(mtm), Message::retain);
            if conf.is_none() {
                c.setWebsiteDataStore(&e.store);
                c.setApplicationNameForUserAgent(Some(&e.agent));
                let p = c.preferences();
                p.setJavaScriptCanOpenWindowsAutomatically(false);
                p.setElementFullscreenEnabled(true);
                // The entry "Inspect Element" in the page's own menu.
                let _: () = msg_send![&p, setValue: &*NSNumber::new_bool(true), forKey: &*NSString::from_str("developerExtrasEnabled")];
            }
            // Never shared: what is blocked is set for each page.
            c.setUserContentController(&WKUserContentController::new(mtm));
            msg_send![View::alloc(mtm), initWithFrame: a.stage.bounds(), configuration: &*c]
        };
        // SAFETY: the delegate is kept with the view, and both end in `drop_view`.
        unsafe {
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*this)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*this)));
            view.setAllowsBackForwardNavigationGestures(true);
            view.setAllowsMagnification(true);
            view.setInspectable(true);
            for k in WATCHED {
                view.addObserver_forKeyPath_options_context(&this, &NSString::from_str(k), NSKeyValueObservingOptions::New, std::ptr::null_mut());
            }
        }
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        view.setHidden(true);
        a.stage.addSubview(&view);
        let _ = this.ivars().view.set(view);
        this
    }

    /// Ends the view. The page's program ends with it.
    pub fn drop_view(&self) {
        let v = self.view();
        // SAFETY: each was added once, in `make`.
        unsafe {
            for k in WATCHED {
                v.removeObserver_forKeyPath(self, &NSString::from_str(k));
            }
            v.setNavigationDelegate(None);
            v.setUIDelegate(None);
            v.stopLoading();
        }
        v.removeFromSuperview();
    }

    pub fn go(&self, a: &App, url: &str) {
        let v = self.ivars();
        v.own.set(true);
        v.failed.set(false);
        let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) else {
            return a.note(v.id, "This is not an address that Pane can open.", None);
        };
        self.prepare(a, url);
        let r = NSURLRequest::requestWithURL(&u);
        // SAFETY: a request of our own.
        unsafe {
            if url.starts_with("file:") {
                self.view().loadFileURL_allowingReadAccessToURL(&u, &u);
            } else {
                self.view().loadRequest(&r);
            }
        }
    }

    pub fn reload(&self, a: &App, url: &str) {
        if self.ivars().failed.get() || unsafe { self.view().URL() }.is_none() {
            return self.go(a, url);
        }
        // SAFETY: a plain order.
        unsafe { self.view().reload() };
    }

    /// Sets what is blocked and hidden, before a page starts.
    pub fn prepare(&self, a: &App, url: &str) {
        let core = a.core.borrow();
        let on = core.shields.active_for(url);
        self.ivars().shielded.set(on);
        // SAFETY: all of it on the main thread.
        unsafe {
            let c = self.view().configuration().userContentController();
            c.removeAllUserScripts();
            c.addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(a.mtm), &NSString::from_str(shields::GPC), WKUserScriptInjectionTime::AtDocumentStart, false));
            if let Some(css) = core.shields.page_css(url) {
                c.addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(a.mtm), &NSString::from_str(&css), WKUserScriptInjectionTime::AtDocumentStart, true));
            }
            c.removeAllContentRuleLists();
            if let Some(l) = a.engine().rules.list().filter(|_| on) {
                c.addContentRuleList(&l);
            }
        }
    }

    /// The filters changed.
    pub fn refilter(&self, a: &App) {
        let url = address(unsafe { self.view().URL() });
        self.prepare(a, &url);
    }

    /// Where a page wants to go.
    fn goes(&self, a: &std::rc::Rc<App>, act: &WKNavigationAction) -> WKNavigationActionPolicy {
        use WKNavigationActionPolicy as P;
        let id = self.ivars().id;
        // SAFETY: plain questions.
        let (r, frame, kind, download, keys, button, here) = unsafe { (act.request(), act.targetFrame(), act.navigationType(), act.shouldPerformDownload(), act.modifierFlags(), act.buttonNumber(), address(self.view().URL())) };
        let to = address(r.URL());
        let scheme = to.split(':').next().unwrap_or("").to_ascii_lowercase();
        // SAFETY: a plain question.
        let main = frame.as_ref().is_some_and(|f| unsafe { f.isMainFrame() });
        if !["http", "https", "about", "blob", "data", "file"].contains(&scheme.as_str()) {
            if main || frame.is_none() || kind == WKNavigationType::LinkActivated {
                a.outside(&here, &to);
            }
            return P::Cancel;
        }
        if download {
            return P::Download;
        }
        // The middle button is number 4 here.
        if kind == WKNavigationType::LinkActivated && (keys.contains(NSEventModifierFlags::Command) || button == 4) && scheme.starts_with("http") {
            let front = keys.contains(NSEventModifierFlags::Shift);
            later(move |a| a.open_beside(id, &to, front));
            return P::Cancel;
        }
        if !main {
            return P::Allow;
        }
        let plain = !matches!(kind, WKNavigationType::BackForward | WKNavigationType::Reload | WKNavigationType::FormResubmitted) && r.HTTPMethod().is_none_or(|m| m.to_string() == "GET");
        if plain && scheme.starts_with("http") {
            if let Some(clean) = shields::strip_tracking(&to) {
                later(move |a| {
                    if let Some(w) = a.web(id) {
                        w.go(a, &clean);
                    }
                });
                return P::Cancel;
            }
            if !self.ivars().own.get() && leaves_search(&here, &to) && a.core.borrow().choose(&to) == Kind::Press {
                later(move |a| {
                    let v = a.core.borrow_mut().on_link(id, &to);
                    a.act(v);
                });
                return P::Cancel;
            }
        }
        self.ivars().failed.set(false);
        later(move |a| a.unnote(id));
        self.prepare(a, &to);
        P::Allow
    }

    fn news(&self, a: &App, key: &str) {
        let (v, id) = (self.view(), self.ivars().id);
        if self.ivars().failed.get() && key != "loading" {
            return;
        }
        // SAFETY: plain questions.
        let d = unsafe {
            match key {
                "title" => {
                    let t = v.title().map(|t| t.to_string()).filter(|t| !t.is_empty());
                    t.map(|t| a.core.borrow_mut().on_title(id, &t)).unwrap_or_default()
                }
                "URL" => match address(v.URL()) {
                    u if u.is_empty() => Vec::new(),
                    u => a.core.borrow_mut().on_url(id, &u),
                },
                "loading" => a.core.borrow_mut().on_loading(id, v.isLoading()),
                _ => a.core.borrow_mut().on_history(id, v.canGoBack(), v.canGoForward(), Vec::new()),
            }
        };
        a.act(d);
    }

    fn failed(&self, e: &NSError) {
        self.ivars().own.set(false);
        let (domain, code) = (e.domain().to_string(), e.code());
        // Given up for another page, turned into a download, or stopped by the user.
        if code == NSURLErrorCancelled || domain == "WebKitErrorDomain" && (code == 102 || code == 204) {
            return;
        }
        self.ivars().failed.set(true);
        let id = self.ivars().id;
        let info = e.userInfo();
        let url = info.objectForKey(&*NSString::from_str("NSErrorFailingURLStringKey")).and_then(|u| u.downcast::<NSString>().ok()).map(|u| u.to_string());
        let what = e.localizedDescription().to_string();
        // -1206 to -1200: certificates and secure connections.
        let say = if (-1206..=-1200).contains(&code) {
            let host = url.as_deref().map_or("this site", site).to_string();
            format!("The connection to {host} is not safe, so Pane did not open the page.\n\n{what}")
        } else {
            what
        };
        later(move |a| {
            if let Some(u) = url {
                let v = a.core.borrow_mut().on_url(id, &u);
                a.act(v);
            }
            a.note(id, &say, Some("Page not opened"));
        });
    }

    /// Looks for the page's icon, and hides the ad slots that its class names give away.
    fn look(&self, again: bool) {
        let url = address(unsafe { self.view().URL() });
        if !url.starts_with("http") {
            return;
        }
        if self.ivars().shielded.get() {
            let page = url.clone();
            self.ask(shields::COLLECT, move |a, w, v| {
                // A list of two lists; back to text, which is what the filter reads.
                // SAFETY: what a script gives back can be written as JSON.
                let Some(d) = v.filter(|v| unsafe { NSJSONSerialization::isValidJSONObject(v) }).and_then(|v| unsafe { NSJSONSerialization::dataWithJSONObject_options_error(&v, NSJSONWritingOptions(0)) }.ok()) else { return };
                let css = a.core.borrow().shields.class_css(&page, &String::from_utf8_lossy(&d.to_vec()));
                if let Some(css) = css {
                    // SAFETY: a script of our own.
                    unsafe { w.view().evaluateJavaScript_completionHandler(&NSString::from_str(&css), None) };
                }
            });
        }
        if !again && *self.ivars().seen.borrow() != url {
            self.ivars().seen.borrow_mut().clone_from(&url);
            const ICON: &str = "(()=>{const l=[...document.querySelectorAll('link[rel~=\"icon\"]')].filter(x=>x.href&&!/svg/.test(x.type+x.href));\
const s=x=>Math.abs((parseInt((x.sizes&&x.sizes[0])||'16')||16)-32);l.sort((a,b)=>s(a)-s(b));return l.length?l[0].href:location.origin+'/favicon.ico'})()";
            self.ask(ICON, move |a, _, v| {
                if let Some(u) = v.and_then(|v| v.downcast::<NSString>().ok()) {
                    a.fetch_icon(&url, &u.to_string());
                }
            });
        }
    }

    /// Runs a script of our own and hands its answer over.
    pub fn ask(&self, script: &str, then: impl Fn(&std::rc::Rc<App>, &WebPage, Option<Retained<AnyObject>>) + 'static) {
        let id = self.ivars().id;
        let b = RcBlock::new(move |v: *mut AnyObject, _: *mut NSError| {
            // SAFETY: WebKit gives an object or null.
            let v = unsafe { Retained::retain(v) };
            if let Some((a, w)) = app().and_then(|a| Some((a.clone(), a.web(id)?))) {
                then(&a, &w, v);
            }
        });
        // SAFETY: the block takes what WebKit gives.
        unsafe { self.view().evaluateJavaScript_completionHandler(&NSString::from_str(script), Some(&b)) };
    }

    fn download(&self, d: &WKDownload) {
        let v = self.ivars();
        v.own.set(false);
        v.downloads.set(v.downloads.get() + 1);
        // SAFETY: this object is kept until its downloads are over: see `App::end`.
        unsafe { d.setDelegate(Some(ProtocolObject::from_ref(self))) };
        // A tab that was opened only for the file has nothing to show.
        let id = v.id;
        if unsafe { self.view().URL() }.is_none_or(|u| address(Some(u)) == "about:blank") && unsafe { self.view().backForwardList().currentItem() }.is_none() {
            later(move |a| {
                if a.core.borrow().tabs.len() > 1 {
                    let v = a.core.borrow_mut().close(id);
                    a.act(v);
                }
            });
        }
    }

    /// A download has ended, well or not. Gives its file.
    fn over(&self, d: &WKDownload) -> Option<PathBuf> {
        let v = self.ivars();
        v.downloads.set(v.downloads.get().saturating_sub(1));
        let mut files = v.files.borrow_mut();
        let i = files.iter().position(|f| std::ptr::eq(&*f.0, d))?;
        let p = files.swap_remove(i).1;
        drop(files);
        later(|a| a.leaving.borrow_mut().retain(|w| w.ivars().downloads.get() > 0));
        Some(p)
    }

    pub fn find(&self, what: &str, back: bool) {
        // SAFETY: all of it on the main thread.
        unsafe {
            let c = WKFindConfiguration::new(objc2::MainThreadMarker::from(self));
            c.setBackwards(back);
            c.setWraps(true);
            self.view().findString_withConfiguration_completionHandler(&NSString::from_str(what), Some(&c), &RcBlock::new(|r: std::ptr::NonNull<WKFindResult>| {
                let found = r.as_ref().matchFound();
                later(move |a| a.found(found));
            }));
        }
    }

    pub fn print(&self, a: &App) {
        // SAFETY: all of it on the main thread, with a window that stays.
        unsafe {
            let op = self.view().printOperationWithPrintInfo(&NSPrintInfo::sharedPrintInfo());
            if let Some(v) = op.view() {
                // Without a size WebKit prints nothing.
                v.setFrame(self.view().bounds());
            }
            op.runOperationModalForWindow_delegate_didRunSelector_contextInfo(&a.window, None, None, std::ptr::null_mut());
        }
    }

    /// WebKit has no public way to open its inspector but the page's menu, so this looks before it asks.
    pub fn inspect(&self) -> bool {
        // SAFETY: both methods are checked for first. They take nothing.
        unsafe {
            let v = self.view();
            if !v.respondsToSelector(sel!(_inspector)) {
                return false;
            }
            let i: Option<Retained<AnyObject>> = msg_send![&**v, _inspector];
            let Some(i) = i else { return false };
            let can: bool = msg_send![&i, respondsToSelector: sel!(show)];
            if can {
                let _: () = msg_send![&i, show];
            }
            can
        }
    }
}

impl App {
    pub fn engine(&self) -> &Engine {
        self.engine.get_or_init(|| Engine::new(self))
    }

    pub fn web(&self, id: TabId) -> Option<Retained<WebPage>> {
        self.webs.borrow().get(&id).cloned()
    }

    pub fn load_web(&self, id: TabId, url: &str) {
        let first = self.web(id).is_none();
        if first {
            let w = WebPage::make(self, id, None);
            self.webs.borrow_mut().insert(id, w);
        }
        let Some(w) = self.web(id) else { return };
        let state = self.states.borrow_mut().remove(&id).filter(|s| first && s.0 == url);
        let url = url.to_string();
        // The first page of all waits until the filters are there.
        self.engine().rules.ready(move || {
            let Some(a) = app() else { return };
            // The tab may have been closed since.
            if !a.web(id).is_some_and(|x| std::ptr::eq(&*x, &*w)) {
                return;
            }
            match &state {
                Some(s) => {
                    w.ivars().own.set(true);
                    w.prepare(&a, &url);
                    // SAFETY: it came from a view of this engine.
                    unsafe { w.view().setInteractionState(Some(&s.1)) };
                }
                None => w.go(&a, &url),
            }
        });
    }

    /// Takes away the views of tabs that nobody has looked at for long. They come back when they are opened.
    pub fn unload(&self, after: std::time::Duration) {
        let old: Vec<TabId> = self.hidden.borrow().iter().filter(|h| h.1.elapsed() > after).map(|h| *h.0).collect();
        for w in old.iter().filter_map(|id| self.web(*id)).filter(|w| w.ivars().downloads.get() == 0) {
            // SAFETY: plain questions.
            if unsafe { w.view().cameraCaptureState() != WKMediaCaptureState::None || w.view().microphoneCaptureState() != WKMediaCaptureState::None } {
                continue;
            }
            const TYPED: &str = "(()=>{for(const e of document.querySelectorAll('input,textarea')){if(e.type==='hidden')continue;if(e.type==='checkbox'||e.type==='radio'){if(e.checked!==e.defaultChecked)return true}\
else if(e.value!==e.defaultValue)return true}return [...document.querySelectorAll('[contenteditable=\"\"],[contenteditable=\"true\"]')].some(e=>e.innerText.trim())})()";
            w.ask(TYPED, |_, w, v| {
                // No answer means that the page is busy or gone wrong: leave it.
                let Some(v) = v.and_then(|v| v.downcast::<NSNumber>().ok()) else { return };
                let id = w.ivars().id;
                if v.boolValue() {
                    return;
                }
                // SAFETY: the block takes what WebKit gives.
                unsafe {
                    w.view().requestMediaPlaybackStateWithCompletionHandler(&RcBlock::new(move |s: WKMediaPlaybackState| {
                        let Some(a) = app().filter(|a| s != WKMediaPlaybackState::Playing && a.hidden.borrow().contains_key(&id)) else { return };
                        let Some(w) = a.webs.borrow_mut().remove(&id) else { return };
                        if let (Some(s), Some(t)) = (w.view().interactionState(), a.core.borrow().tabs.iter().find(|t| t.id == id)) {
                            a.states.borrow_mut().insert(id, (t.url.clone(), s));
                        }
                        w.drop_view();
                        a.hidden.borrow_mut().remove(&id);
                        a.asleep(id);
                    }));
                }
            });
        }
    }

    /// A site wants the camera or the like. The answer is kept for the site.
    fn permission(&self, host: &str, names: &'static [&'static str], words: &str, then: impl Fn(bool) + 'static) {
        let key = site(&format!("https://{host}")).to_string();
        let known: Vec<Option<Choice>> = names.iter().map(|n| self.core.borrow().store.sites.get(&key).and_then(|s| s.permissions.get(*n).copied())).collect();
        if known.contains(&Some(Choice::Block)) || known.iter().all(|k| *k == Some(Choice::Allow)) {
            return then(!known.contains(&Some(Choice::Block)));
        }
        self.ask(&format!("Let {host} use {words}?"), "Pane remembers your answer for this site. You can change it in the menu, under Permissions.", &["Don\u{2019}t Allow", "Allow"], move |n| {
            if let Some(a) = app() {
                let mut core = a.core.borrow_mut();
                let s = core.store.sites.entry(key.clone()).or_default();
                for n2 in names {
                    s.permissions.insert((*n2).into(), if n == 1 { Choice::Allow } else { Choice::Block });
                }
                core.save();
            }
            then(n == 1);
        });
    }

    pub fn clear_web_data(&self) {
        // SAFETY: all of it on the main thread.
        unsafe {
            self.engine().store.removeDataOfTypes_modifiedSince_completionHandler(&WKWebsiteDataStore::allWebsiteDataTypes(self.mtm), &NSDate::distantPast(), &RcBlock::new(|| {
                later(|a| a.notice("Cookies and data of all sites are gone"));
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_from_the_web_get_safe_names() {
        let d = std::env::temp_dir().join(format!("pane-names-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let name = |s: &str| free_name(&d, s).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name("../../a b.txt"), "a b.txt");
        assert_eq!(name(".bashrc"), "bashrc");
        assert_eq!(name("..\\x:y"), "y");
        assert_eq!(name(""), "download");
        assert_eq!(name("a\u{202e}txt.exe"), "atxt.exe");
        assert!(name(&"x".repeat(900)).len() <= 180);
        std::fs::write(d.join("a.tar"), "").unwrap();
        std::fs::write(d.join("a (2).tar"), "").unwrap();
        assert_eq!(name("a.tar"), "a (3).tar");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_has_its_own_number() {
        let (a, b) = (id_of(Path::new("/tmp/a")), id_of(Path::new("/tmp/b")));
        assert!(a != b && a == id_of(Path::new("/tmp/a")) && a[6] >> 4 == 8);
        assert_eq!(number(*b"0123456789abcdef").UUIDString().to_string(), "30313233-3435-3637-3839-616263646566");
    }
}
