//! What this process costs the computer.

#[cfg(windows)]
#[path = "mem/windows.rs"]
mod sys;
#[cfg(unix)]
#[path = "mem/unix.rs"]
mod sys;

pub use sys::*;