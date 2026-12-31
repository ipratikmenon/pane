//! Pane: a small, private web browser for Windows.
#![windows_subsystem = "windows"]

mod access;
mod agent;
mod apart;
mod app;
mod edge;
mod engine;
mod gate;
mod keys;
mod reading;
mod scripts;
mod shields;
mod store;
mod tabmenu;
mod tabs;
mod ui;
mod vault;

use std::path::PathBuf;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

/// `pane-browser [--private] [--data FOLDER] [ADDRESS]`, or `--mcp` for AI agents (see `agent`)
fn main() {
    let mut args = std::env::args_os().skip(1);
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    let mut o = app::Options { data: base.join("PaneBrowser"), private: false, open: None, no_reading: false, disposable: None };
    let mut mode = agent::Mode::default();
    let (mut owner, mut home) = (0, None);
    let (mut mcp, mut press, mut parent, mut dark) = (false, false, 0, false);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--update-filters") => {
                let dir = args.next().map(PathBuf::from).unwrap_or_else(|| o.data.join("filters"));
                std::process::exit(i32::from(shields::update(&dir).is_err()));
            }
            Some("--mcp") => mcp = true,
            // With `--mcp`: a browser for this agent alone, erased afterwards, and an agent that only looks.
            Some("--disposable") => mode.disposable = true,
            Some("--read-only") => mode.read_only = true,
            Some("--allow") => mode.allow = args.next().and_then(|v| v.into_string().ok()),
            // An agent's process starts the disposable browser like this.
            Some("--disposable-for") => owner = args.next().and_then(|v| v.to_str()?.parse().ok()).unwrap_or(0),
            Some("--home") => home = args.next().map(PathBuf::from),
            // Ends with an error when the record of what agents did was changed.
            Some("--check-record") => {
                let text = args.next().and_then(|f| std::fs::read_to_string(f).ok());
                let bad = text.as_deref().map_or(Some(0), agent::Record::broken);
                println!("{}", bad.map_or_else(|| "The record is whole.".into(), |l| format!("The record was changed at line {l}.")));
                std::process::exit(i32::from(bad.is_some()));
            }
            // Pane starts itself like this for the reading engine.
            Some("--press") => press = true,
            Some("--window") => parent = args.next().and_then(|v| v.to_str()?.parse().ok()).unwrap_or(0),
            Some("--dark") => dark = true,
            Some("--no-reading") => o.no_reading = true,
            Some("--private") => o.private = true,
            // A private window reads no settings, so it is told.
            Some("--search") => keys::choose_search(args.next().unwrap_or_default().to_str().unwrap_or("")),
            Some("--data") => o.data = args.next().map(PathBuf::from).unwrap_or(o.data),
            Some(u) => o.open = Some(u.into()),
            None => {}
        }
    }
    if mcp {
        return agent::mcp(&o.data, mode);
    }
    if press {
        if parent != 0 {
            reading::run(parent, o.data, dark);
        }
        return;
    }
    // The folder has to exist before its name is used to find an open browser.
    let _ = std::fs::create_dir_all(&o.data);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let (data, private) = (o.data.clone(), o.private);
    if let Some(home) = home.filter(|_| owner != 0) {
        // Only a folder made for this may be erased.
        if !data.file_name().is_some_and(|n| n.to_string_lossy().starts_with(agent::DISPOSABLE)) {
            std::process::exit(1);
        }
        cage();
        o.disposable = Some(app::Disposable { owner, home, allow: mode.allow });
    }
    let disposable = o.disposable.is_some();
    let ran = app::run(o);
    if disposable {
        edge::erase(&data);
    } else if private {
        edge::erase_private(&data);
    }
    if let Err(e) = ran {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

/// Holds a disposable browser and its engine to a fair share of memory, and ends all of it with this
/// process.
fn cage() {
    use windows::Win32::System::JobObjects::*;
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else { return };
        let mut l = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_JOB_MEMORY;
        l.ProcessMemoryLimit = 2 << 30;
        l.JobMemoryLimit = 4 << 30;
        let _ = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const l).cast(), size_of_val(&l) as u32);
        // Left open on purpose: it closes with the process.
        let _ = AssignProcessToJobObject(job, GetCurrentProcess());
    }
}
