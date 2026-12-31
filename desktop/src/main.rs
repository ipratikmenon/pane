//! Pane for Linux and Mac: `pane [--private] [--data FOLDER] [ADDRESS]`.
//!
//! `core` is the browser without a window. `linux` and `mac` are its windows, each made of what the system
//! brings: GTK and WebKitGTK, AppKit and WKWebView. The modules under `../src` are shared with Windows.
// Shared modules hold parts that only another system uses.
#![allow(dead_code)]

mod core;
#[path = "../../src/keys.rs"]
mod keys;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[path = "../../src/shields.rs"]
mod shields;
#[path = "../../src/store.rs"]
mod store;
#[path = "../../src/tabs.rs"]
mod tabs;

use std::path::PathBuf;

pub struct Options {
    pub data: PathBuf,
    pub private: bool,
    pub open: Option<String>,
}

fn data() -> PathBuf {
    let home = || std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Pane")
    } else {
        std::env::var_os("XDG_DATA_HOME").map_or_else(|| home().join(".local/share"), PathBuf::from).join("pane")
    }
}

fn main() {
    let mut o = Options { data: data(), private: false, open: None };
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            // The browser starts itself like this: compiling the lists needs far more memory than using them.
            Some("--update-filters") => {
                let dir = args.next().map(PathBuf::from).unwrap_or_else(|| o.data.join("filters"));
                std::process::exit(i32::from(shields::update(&dir).is_err()));
            }
            Some("--private") => o.private = true,
            Some("--search") => keys::choose_search(args.next().unwrap_or_default().to_str().unwrap_or("")),
            Some("--data") => o.data = args.next().map(PathBuf::from).unwrap_or(o.data),
            Some(u) => o.open = Some(u.into()),
            None => {}
        }
    }
    if !o.private {
        let _ = std::fs::create_dir_all(&o.data);
    }
    #[cfg(target_os = "linux")]
    linux::run(o);
    #[cfg(target_os = "macos")]
    mac::run(o);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = o;
        eprintln!("This program is for Linux and Mac. On Windows, use pane-browser.");
    }
}
