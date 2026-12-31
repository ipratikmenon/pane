//! Pages in WebKit. Nothing here runs before the first page that needs it.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use webkit6::prelude::*;
use webkit6::*;

use super::{with, App};
use crate::core::{leaves_search, TabId};
use crate::shields::{self, site, strip_tracking};
use crate::store::Choice;

/// Where the browser's own scripts run: the page cannot see or change them.
const OWN: &str = "pane";
/// Whether the user has typed something in the page that is not sent yet.
const TYPED: &str = "[...document.querySelectorAll('input,textarea')].some(e=>!['hidden','submit','button','checkbox','radio'].includes(e.type)&&e.value!==e.defaultValue)||!!document.querySelector('[contenteditable=true],[contenteditable=\"\"]')";

type Waiting = Vec<Box<dyn FnOnce(&App)>>;

/// What all pages share.
pub struct Engine {
    context: WebContext,
    session: NetworkSession,
    settings: Settings,
    filter: RefCell<Option<UserContentFilter>>,
    /// Pages that wait for the filter, until it is there.
    waiting: RefCell<Option<Waiting>>,
}

impl Engine {
    pub fn new(data: &Path, private: bool) -> Rc<Self> {
        let session = if private {
            NetworkSession::new_ephemeral()
        } else {
            let (web, cache) = (data.join("web"), data.join("web-cache"));
            NetworkSession::new(Some(&web.to_string_lossy()), Some(&cache.to_string_lossy()))
        };
        session.set_itp_enabled(true);
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        // Passwords of sites would go to the keyring of the desktop, also from a private window.
        session.set_persistent_credential_storage_enabled(false);
        if let Some(c) = session.cookie_manager() {
            c.set_accept_policy(CookieAcceptPolicy::NoThirdParty);
            if !private {
                c.set_persistent_storage(&data.join("web").join("cookies.sqlite").to_string_lossy(), CookiePersistentStorage::Sqlite);
            }
        }
        if let Some(m) = session.website_data_manager() {
            m.set_favicons_enabled(true);
        }
        session.connect_download_started(|_, d| download(d));
        let settings = Settings::new();
        settings.set_enable_developer_extras(true);
        settings.set_enable_back_forward_navigation_gestures(true);
        settings.set_enable_encrypted_media(true);
        let context = WebContext::new();
        // Pages that were left stay ready only in small numbers.
        context.set_cache_model(CacheModel::DocumentBrowser);
        let e = Rc::new(Engine { context, session, settings, filter: RefCell::new(None), waiting: RefCell::new(Some(Vec::new())) });
        e.load_filter(data, private);
        // A disk that hangs must not keep the pages away.
        glib::timeout_add_local_once(std::time::Duration::from_secs(5), || with(|a| a.engine_ready(None)));
        e
    }

    pub fn load_filter(&self, data: &Path, private: bool) {
        super::rules::load(&data.join("filters"), private, |f| with(|a| a.engine_ready(f)));
    }

    pub fn ready(&self, a: &App, f: Option<UserContentFilter>) {
        if f.is_some() {
            self.filter.replace(f);
        }
        for w in self.waiting.take().unwrap_or_default() {
            w(a);
        }
    }

    /// Runs `f` once ads can be blocked.
    fn when_ready(&self, a: &App, f: impl FnOnce(&App) + 'static) {
        if let Some(w) = self.waiting.borrow_mut().as_mut() {
            w.push(Box::new(f));
            return;
        }
        f(a);
    }

    /// Cookies, storage, caches: all that sites have left.
    pub fn clear(&self, done: impl FnOnce() + Send + 'static) {
        if let Some(m) = self.session.website_data_manager() {
            if let Some(f) = m.favicon_database() {
                f.clear();
            }
            m.clear(WebsiteDataTypes::all(), glib::TimeSpan(0), None::<&gio::Cancellable>, move |_| done());
        }
    }
}

pub struct Web {
    id: TabId,
    pub view: WebView,
    scripts: UserContentManager,
    /// The ad filter is on for the page that is here.
    guarded: Cell<bool>,
    /// The address was asked for a second time, because the first answer said too little.
    again: Cell<bool>,
    /// The rules that hide parts of the page that is here.
    hiding: RefCell<String>,
    /// Its process has died.
    crashed: Cell<bool>,
}

impl Web {
    /// `from` is the page that opens this one with a script, and keeps a hand on it.
    pub fn new(app: &App, e: &Rc<Engine>, id: TabId, from: Option<&WebView>) -> Rc<Self> {
        let scripts = UserContentManager::new();
        let b = WebView::builder().user_content_manager(&scripts).settings(&e.settings).hexpand(true).vexpand(true);
        let view = match from {
            Some(f) => b.related_view(f).build(),
            None => b.web_context(&e.context).network_session(&e.session).build(),
        };
        let w = Rc::new(Web { id, view, scripts, guarded: Cell::new(false), again: Cell::new(false), hiding: RefCell::default(), crashed: Cell::new(false) });
        w.prepare(app, "");
        w.listen();
        w
    }

    pub fn go(&self, a: &App, e: &Engine, url: &str) {
        let url = strip_tracking(url).unwrap_or_else(|| url.into());
        self.again.set(false);
        let view = self.view.clone();
        e.when_ready(a, move |_| view.load_uri(&url));
    }

    /// Puts in place what has to be there before the first line of a page runs.
    pub fn prepare(&self, a: &App, url: &str) {
        let s = a.shields();
        self.scripts.remove_all_scripts();
        self.scripts.add_script(&UserScript::new(shields::GPC, UserContentInjectedFrames::AllFrames, UserScriptInjectionTime::Start, &[], &[]));
        self.hide(s.sheet(url, Vec::new(), Vec::new()));
        let on = s.active_for(url);
        if on != self.guarded.replace(on) || on {
            self.scripts.remove_all_filters();
            if let Some(f) = a.engine().filter.borrow().as_ref().filter(|_| on) {
                self.scripts.add_filter(f);
            }
        }
    }

    /// As a style of the user, which is stronger than all of the page.
    fn hide(&self, css: String) {
        if *self.hiding.borrow() == css {
            return;
        }
        self.scripts.remove_all_style_sheets();
        if !css.is_empty() {
            self.scripts.add_style_sheet(&UserStyleSheet::new(&css, UserContentInjectedFrames::TopFrame, UserStyleLevel::User, &[], &[]));
        }
        self.hiding.replace(css);
    }

    pub fn reload(&self, url: &str) {
        // After a crash the view has forgotten where it was.
        if self.crashed.take() { self.view.load_uri(url) } else { self.view.reload() }
    }

    /// Hides ad slots by the names that are in the page.
    fn hide_ads(&self) {
        let id = self.id;
        let ask = format!("JSON.stringify({})", shields::COLLECT);
        self.view.evaluate_javascript(&ask, Some(OWN), None, None::<&gio::Cancellable>, move |r| {
            let Some((classes, ids)): Option<(Vec<String>, Vec<String>)> = r.ok().and_then(|v| serde_json::from_str(&v.to_str()).ok()) else { return };
            with(|a| {
                let Some(w) = a.web(id) else { return };
                let url = w.view.uri().unwrap_or_default();
                w.hide(a.shields().sheet(&url, classes, ids));
            });
        });
    }

    /// Whether the tab may be let go of: nothing typed, nothing playing. Asks the page, so the answer comes later.
    pub fn idle(&self, then: impl FnOnce(bool) + 'static) {
        if self.view.is_playing_audio() || self.view.is_loading() || self.view.camera_capture_state() != MediaCaptureState::None || self.view.microphone_capture_state() != MediaCaptureState::None {
            return then(false);
        }
        self.view.evaluate_javascript(TYPED, Some(OWN), None, None::<&gio::Cancellable>, move |r| then(r.is_ok_and(|v| !v.to_boolean())));
    }

    pub fn find(&self, what: &str) {
        let Some(f) = self.view.find_controller() else { return };
        if what.is_empty() {
            f.search_finish();
            return;
        }
        let how = (FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND).bits();
        f.count_matches(what, how, 1000);
        f.search(what, how, 1000);
    }

    pub fn find_next(&self, back: bool) {
        if let Some(f) = self.view.find_controller() {
            if back { f.search_previous() } else { f.search_next() }
        }
    }

    fn history(&self, a: &App) {
        let (id, back, forward) = (self.id, self.view.can_go_back(), self.view.can_go_forward());
        a.tell(|c| c.on_history(id, back, forward, Vec::new()));
    }

    fn listen(self: &Rc<Self>) {
        let (v, id) = (&self.view, self.id);
        v.connect_uri_notify(move |v| {
            // There is none after a crash. The tab keeps its own.
            let Some(u) = v.uri().filter(|u| !u.is_empty()) else { return };
            with(|a| {
                a.tell(|c| c.on_url(id, &u));
                if let Some(w) = a.web(id) {
                    w.history(a);
                }
            });
        });
        v.connect_title_notify(move |v| {
            let t = v.title().unwrap_or_default();
            if !t.is_empty() {
                with(|a| a.tell(|c| c.on_title(id, &t)));
            }
        });
        v.connect_is_loading_notify(move |v| {
            let on = v.is_loading();
            with(|a| a.tell(|c| c.on_loading(id, on)));
        });
        v.connect_favicon_notify(|v| {
            if let (Some(t), Some(u)) = (v.favicon(), v.uri()) {
                with(|a| a.set_icon(&u, t));
            }
        });
        v.connect_load_changed(move |v, e| with(|a| {
            let Some(w) = a.web(id) else { return };
            let url = v.uri().unwrap_or_default();
            match e {
                // An address inside the page does not come this way.
                LoadEvent::Started | LoadEvent::Redirected => w.prepare(a, &url),
                LoadEvent::Committed => w.history(a),
                LoadEvent::Finished => {
                    // A page without a title is called by its address. One that is loaded again has no news of its title.
                    let t = v.title().unwrap_or_default();
                    a.tell(|c| c.on_title(id, &t));
                    w.history(a);
                    w.hide_ads();
                    // Much of a page comes after it is finished.
                    glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || with(|a| {
                        if let Some(w) = a.web(id) {
                            w.hide_ads();
                        }
                    }));
                }
                _ => {}
            }
        }));
        v.connect_load_failed(move |v, _, url, e| {
            if e.matches(NetworkError::Cancelled) || e.matches(PolicyError::FrameLoadInterruptedByPolicyChange) {
                return false;
            }
            // WebKit sometimes says only this of a site whose certificate it refuses. Asked again, it gives the reason.
            if e.matches(gio::IOErrorEnum::Cancelled) {
                let mut first = false;
                with(|a| first = a.web(id).is_some_and(|w| !w.again.replace(true)));
                if first {
                    let (v, url) = (v.clone(), url.to_string());
                    glib::idle_add_local_once(move || v.load_uri(&url));
                } else {
                    sorry(v, url, "This page cannot be opened", "The connection was broken off. The site may be unsafe or out of order.");
                }
                return true;
            }
            sorry(v, url, "This page cannot be opened", e.message());
            true
        });
        v.connect_load_failed_with_tls_errors(|v, url, _, _| {
            sorry(v, url, "This page is not safe to open", "The site cannot prove that it is the one you asked for. Someone may be reading along, or its certificate has run out.");
            true
        });
        v.connect_web_process_terminated(move |_, _| with(|a| {
            if let Some(w) = a.web(id) {
                w.crashed.set(true);
            }
            a.tell(|c| c.on_title(id, "Crashed: press Reload"));
            a.tell(|c| c.on_loading(id, false));
        }));
        v.connect_decide_policy(move |v, d, kind| decide(id, v, d, kind));
        v.connect_create(move |v, _| {
            let mut made = None;
            with(|a| made = a.open_from(v));
            made
        });
        v.connect_close(move |_| with(|a| a.tell(|c| c.close(id))));
        v.connect_permission_request(|v, r| permission(v, r));
        v.connect_query_permission_state(|_, q| {
            let name = match q.name().unwrap_or_default().as_str() {
                "geolocation" => "location",
                "notifications" => "notifications",
                "camera" => "camera",
                "microphone" => "microphone",
                _ => return false,
            };
            let host = q.security_origin().and_then(|o| o.host()).unwrap_or_default();
            let mut known = None;
            with(|a| known = a.core.borrow().store.sites.get(host.strip_prefix("www.").unwrap_or(&host)).and_then(|s| s.permissions.get(name).copied()));
            q.finish(match known {
                Some(Choice::Allow) => PermissionState::Granted,
                Some(Choice::Block) => PermissionState::Denied,
                None => PermissionState::Prompt,
            });
            true
        });
        v.connect_mouse_target_changed(|_, h, _| {
            let link = h.link_uri().unwrap_or_default();
            with(|a| a.ui.hint(&link));
        });
        v.connect_enter_fullscreen(|_| {
            with(|a| a.ui.fill(true));
            false
        });
        v.connect_leave_fullscreen(|_| {
            with(|a| a.ui.fill(false));
            false
        });
        if let Some(f) = v.find_controller() {
            f.connect_counted_matches(|_, n| with(|a| a.ui.found(n as usize)));
            f.connect_failed_to_find_text(|_| with(|a| a.ui.found(0)));
        }
    }
}

/// A plain page in place of one that did not come. It has the address of the other, so that Reload tries again.
fn sorry(v: &WebView, url: &str, head: &str, why: &str) {
    let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let page = format!(
        "<!doctype html><meta charset=utf-8><meta name=color-scheme content='light dark'><title>{0}</title><style>body{{font:15px/1.5 sans-serif;max-width:34em;margin:18vh auto;padding:0 2em}}h1{{font-size:1.4em;font-weight:600}}p{{opacity:.75;overflow-wrap:anywhere}}</style><h1>{0}</h1><p>{1}</p><p>{2}</p>",
        safe(head), safe(why), safe(url)
    );
    v.load_alternate_html(&page, url, None);
}

fn decide(id: TabId, v: &WebView, d: &PolicyDecision, kind: PolicyDecisionType) -> bool {
    if kind == PolicyDecisionType::Response {
        let Some(r) = d.downcast_ref::<ResponsePolicyDecision>() else { return false };
        let to_keep = r.response().and_then(|r| r.http_headers()).and_then(|h| h.one("Content-Disposition")).is_some_and(|h| h.trim_start().to_ascii_lowercase().starts_with("attachment"));
        if to_keep || !r.is_mime_type_supported() {
            d.download();
            return true;
        }
        return false;
    }
    let Some(n) = d.downcast_ref::<NavigationPolicyDecision>().and_then(|n| n.navigation_action()) else { return false };
    let url = n.request().and_then(|r| r.uri()).unwrap_or_default().to_string();
    let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
    if !["http", "https", "about", "data", "blob", "file", "javascript", "webkit", "ws", "wss"].contains(&scheme.as_str()) {
        d.ignore();
        // Without a click, a page could ask again and again.
        if n.is_user_gesture() || n.navigation_type() == NavigationType::LinkClicked {
            with(|a| a.outside(&url));
        }
        return true;
    }
    let link = n.navigation_type() == NavigationType::LinkClicked && scheme.starts_with("http");
    let ctrl = n.modifiers() & gdk::ModifierType::CONTROL_MASK.bits() != 0;
    if link && (n.mouse_button() == 2 || ctrl) {
        d.ignore();
        with(|a| a.tell(|c| c.open_behind(id, &url)));
        return true;
    }
    if kind == PolicyDecisionType::NewWindowAction {
        // A plain link opens like any other. A window that a script opens stays in touch with its page.
        if link {
            d.ignore();
            with(|a| a.tell(|c| c.open(&url)));
            return true;
        }
        return false;
    }
    let get = n.request().and_then(|r| r.http_method()).is_none_or(|m| m == "GET");
    if link && get && n.is_user_gesture() && !n.is_redirect() {
        let from = v.uri().unwrap_or_default();
        if leaves_search(&from, &url) {
            d.ignore();
            with(|a| a.tell(|c| c.on_link(id, &url)));
            return true;
        }
        if let Some(plain) = strip_tracking(&url) {
            d.ignore();
            v.load_uri(&plain);
            return true;
        }
    }
    false
}

// ---- Asking the user ----

fn permission(v: &WebView, r: &PermissionRequest) -> bool {
    let here = v.uri().unwrap_or_default().to_string();
    let mut other = String::new();
    let (name, what) = if r.is::<GeolocationPermissionRequest>() {
        ("location", "know where you are")
    } else if r.is::<NotificationPermissionRequest>() {
        ("notifications", "show notifications")
    } else if let Some(m) = r.downcast_ref::<UserMediaPermissionRequest>() {
        if m.is_for_video_device() && m.is_for_audio_device() { ("camera and microphone", "use your camera and microphone") } else if m.is_for_video_device() { ("camera", "use your camera") } else { ("microphone", "use your microphone") }
    } else if r.is::<ClipboardPermissionRequest>() {
        ("clipboard", "read what you have copied")
    } else if r.is::<MediaKeySystemPermissionRequest>() {
        ("protected content", "play protected content, which can identify this computer")
    } else if let Some(w) = r.downcast_ref::<WebsiteDataAccessPermissionRequest>() {
        other = w.requesting_domain().unwrap_or_default().to_string();
        ("cookies of others", "")
    } else if r.is::<PointerLockPermissionRequest>() {
        ("mouse pointer", "take over the mouse pointer")
    } else {
        // Names of cameras and the like.
        r.deny();
        return true;
    };
    let text = if other.is_empty() { format!("{} wants to {what}", site(&here)) } else { format!("{other} wants to use its cookies on {}", site(&here)) };
    let name = if other.is_empty() { name.to_string() } else { format!("{name}: {other}") };
    let key = site(&here).to_string();
    let r = r.clone();
    with(|a| {
        let known = a.core.borrow().store.sites.get(&key).and_then(|s| s.permissions.get(&name).copied());
        match known {
            Some(Choice::Allow) => return r.allow(),
            Some(Choice::Block) => return r.deny(),
            None => {}
        }
        a.ask(&text, "Pane remembers the answer for this site.", "Block", "Allow", move |a, yes| {
            // Closing the question is no answer, so it is not kept.
            let Some(yes) = yes else { return r.deny() };
            a.core.borrow_mut().store.sites.entry(key).or_default().permissions.insert(name, if yes { Choice::Allow } else { Choice::Block });
            if yes { r.allow() } else { r.deny() }
        });
    });
    true
}

// ---- Downloads ----

/// A file name from the web, made harmless.
pub fn file_name(said: &str) -> String {
    let last = said.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = last.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    // A leading dot would hide the file.
    let clean = clean.trim().trim_start_matches('.').trim();
    let mut short = String::new();
    let (stem, end) = clean.rsplit_once('.').filter(|e| e.1.len() <= 12).map_or((clean, String::new()), |(a, b)| (a, format!(".{b}")));
    for c in stem.chars() {
        if short.len() + c.len_utf8() + end.len() > 200 {
            break;
        }
        short.push(c);
    }
    if short.is_empty() && end.is_empty() { "download".into() } else { short + &end }
}

/// The first name that no file has yet.
fn unused(dir: &Path, name: &str) -> PathBuf {
    let (stem, end) = name.rsplit_once('.').map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
    std::iter::once(name.to_string()).chain((1..).map(|n| format!("{stem} ({n}){end}"))).map(|n| dir.join(n)).find(|p| !p.exists()).unwrap_or_else(|| dir.join(name))
}

fn download(d: &Download) {
    d.set_allow_overwrite(false);
    d.connect_decide_destination(|d, said| {
        let dir = glib::user_special_dir(glib::UserDirectory::Downloads).unwrap_or_else(|| glib::home_dir().join("Downloads"));
        let _ = fs::create_dir_all(&dir);
        let to = unused(&dir, &file_name(said));
        d.set_destination(&to.to_string_lossy());
        let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        with(|a| {
            a.downloads.set(a.downloads.get() + 1);
            a.ui.notice(&format!("Downloading {name}"), None);
        });
        true
    });
    let failed = Rc::new(Cell::new(false));
    let f = failed.clone();
    d.connect_failed(move |_, e| {
        f.set(true);
        let e = e.message().to_string();
        with(|a| a.ui.notice(&format!("The download failed: {e}"), None));
    });
    d.connect_finished(move |d| {
        let path = d.destination().map(|p| PathBuf::from(p.as_str()));
        with(|a| {
            a.downloads.set(a.downloads.get().saturating_sub(1));
            if let (Some(p), false) = (path, failed.get()) {
                a.ui.notice(&format!("Saved {} in Downloads", p.file_name().unwrap_or_default().to_string_lossy()), p.parent().map(Path::to_path_buf));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_the_web_are_harmless() {
        for (said, name) in [
            ("../../.bashrc", "bashrc"), ("a/b\\c.pdf", "c.pdf"), ("", "download"), ("...", "download"), ("photo\u{202e}gpj.exe", "photogpj.exe"),
            ("a\nb.txt", "ab.txt"), ("report 1.pdf", "report 1.pdf"),
        ] {
            assert_eq!(file_name(said), name, "{said:?}");
        }
        let long = file_name(&format!("{}.tar", "\u{e9}".repeat(400)));
        assert!(long.len() <= 200 && long.ends_with(".tar"));
    }

    #[test]
    fn nothing_is_overwritten() {
        let d = std::env::temp_dir().join(format!("pane-names-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.txt"), "").unwrap();
        fs::write(d.join("a (1).txt"), "").unwrap();
        assert_eq!(unused(&d, "a.txt"), d.join("a (2).txt"));
        fs::remove_dir_all(d).unwrap();
    }
}