//! What the browser needs from a web engine. The window only ever talks to this, so a tab can run
//! in either engine and be moved between them.

use std::path::PathBuf;
use std::rc::Rc;

use windows::Win32::Foundation::RECT;

use crate::keys::Cmd;

pub type TabId = u32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// WebView2: every site, and all that needs scripts, cookies or typing.
    Edge,
    Servo,
    /// `press`: pages to read, in very little memory.
    Press,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Edge => "WebView2",
            Kind::Servo => "Servo",
            Kind::Press => "the reading engine",
        }
    }
}

pub enum Event {
    Url(String),
    Title(String),
    Loading(bool),
    History { back: bool, forward: bool },
    /// A PNG file, or empty when the page has no icon.
    Icon(Vec<u8>),
    Audio(bool),
    /// The page holds text the user typed: it must not be unloaded.
    Typed(bool),
    /// The page asks to fill the screen, or stops.
    Fullscreen(bool),
    /// One more request blocked: its address.
    Blocked(String),
    Popup { popup: Box<dyn Popup>, background: bool },
    Permission(Ask),
    /// A shortcut pressed while the page had the keyboard.
    Key(Cmd),
    /// A download began: this tab must not be unloaded.
    Download,
    /// The page closed itself.
    Closed,
    Crashed,
    /// A message from one of our scripts (`scripts`), and the page it came from. Pages can forge these.
    Message { from: String, json: String },
    /// How many cookies the page's site has stored.
    Cookies(usize),
    /// Open an address in a new tab, chosen from the page's right-click menu.
    Open { url: String, background: bool },
    Extensions(Result<Vec<Extension>, String>),
    /// Something to tell the user in a message.
    Say(String),
    /// The engine could not open a page at all.
    Failed(String),
    /// The addresses before this one, which only the reading engine tells.
    Behind(Vec<String>),
    /// The user follows a link, and which engine it belongs to has to be decided first.
    Link(String),
    /// This page is not for the reading engine. `failed` when it could not even be fetched.
    HandOver { url: String, why: String, failed: bool },
    /// Whether the page did go to sleep when it was told to.
    Asleep(bool),
}

#[derive(Clone)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub on: bool,
}

pub enum ExtensionChange {
    None,
    Add(PathBuf),
    Turn(String, bool),
    Remove(String),
}

/// A page asks for a permission. Dropping it unanswered refuses.
pub struct Ask {
    pub site: String,
    pub what: &'static str,
    pub answer: Option<Box<dyn FnOnce(bool)>>,
}

impl Drop for Ask {
    fn drop(&mut self) {
        if let Some(f) = self.answer.take() {
            f(false);
        }
    }
}

/// A window a page wants to open. It keeps its link to the opener, which sign-in windows need.
pub trait Popup {
    fn open(self: Box<Self>, tab: TabId, private: bool) -> Rc<dyn Page>;
    /// Whether it opens in Servo rather than WebView2.
    fn servo(&self) -> bool {
        false
    }
}

/// Where engines send events: queued, so an engine may call it at any moment.
pub type Sink = Rc<dyn Fn(TabId, Event)>;

pub trait Page {
    fn go(&self, url: &str);
    fn back(&self);
    fn forward(&self);
    fn reload(&self);
    fn stop(&self);
    fn place(&self, r: RECT);
    fn show(&self, visible: bool);
    fn focus(&self);
    fn zoom(&self, factor: f64);
    /// Runs a script and hands back its result as JSON (`null` when it fails).
    fn eval(&self, js: &str, done: Box<dyn FnOnce(String)>);
    /// Saves a picture of the visible page as PNG.
    fn shot(&self, to: PathBuf, done: Box<dyn FnOnce(bool)>);
    /// Stops all work in a hidden page until it is shown again.
    fn sleep(&self);
    /// Lets a sleeping page run again while it stays hidden.
    fn wake(&self);
    fn mute(&self, on: bool);
    fn find(&self, text: &str);
    fn find_next(&self);
    fn find_stop(&self);
    /// Counts the cookies the site at `url` has, for `Event::Cookies`.
    fn cookies(&self, url: &str);
    /// Deletes cookies and stored data: of the site at `url`, or of every site.
    fn forget(&self, url: Option<&str>);
    /// Makes a change, then reports all extensions as `Event::Extensions`.
    fn extensions(&self, change: ExtensionChange);
    fn print(&self);
    fn devtools(&self);
}
