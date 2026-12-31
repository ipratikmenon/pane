//! One browser for each data folder. The first one holds a lock in it and listens; a second start hands its
//! address over and ends. The desktop's own way (D-Bus) would need another name for each folder, and with it
//! the window would lose its icon.

use std::fs::{self, File, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gtk::glib;

pub enum Start {
    /// Keep this as long as the program runs.
    First(Option<File>),
    Told,
}

/// The way to the first one. In the folder of the running session, which only this user can open; the address
/// of a socket must be short.
fn socket(data: &Path) -> PathBuf {
    let whole = fs::canonicalize(data).unwrap_or_else(|_| data.into());
    let hash = whole.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
        Some(d) => d.join(format!("pane-{hash:016x}")),
        None => data.join("socket"),
    }
}

pub fn first(data: &Path, open: Option<&str>) -> Start {
    // Without a lock the browser still works, only without this.
    let Ok(lock) = File::create(data.join("lock")) else { return Start::First(None) };
    let path = socket(data);
    if lock.try_lock().is_err() {
        // It may be starting or ending just now.
        for _ in 0..30 {
            if let Ok(mut s) = UnixStream::connect(&path) {
                let token = std::env::var("XDG_ACTIVATION_TOKEN").or_else(|_| std::env::var("DESKTOP_STARTUP_ID")).unwrap_or_default();
                let _ = write!(s, "{}\n{}", token.replace('\n', ""), open.unwrap_or(""));
                return Start::Told;
            }
            if lock.try_lock().is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = fs::remove_file(&path);
    if let Ok(l) = UnixListener::bind(&path) {
        let _ = fs::set_permissions(&path, Permissions::from_mode(0o600));
        std::thread::spawn(move || listen(&l));
    }
    Start::First(Some(lock))
}

fn listen(l: &UnixListener) {
    for s in l.incoming().flatten() {
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let mut t = String::new();
        if s.take(1 << 20).read_to_string(&mut t).is_err() {
            continue;
        }
        let (token, open) = t.split_once('\n').map_or((String::new(), t.clone()), |(a, b)| (a.into(), b.into()));
        glib::MainContext::default().invoke(move || super::with(|a| a.told(&open, &token)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_hands_over() {
        let d = std::env::temp_dir().join(format!("pane-once-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let Start::First(l) = first(&d, None) else { panic!("nobody is there") };
        assert!(matches!(first(&d, Some("example.com")), Start::Told));
        drop(l);
        assert!(matches!(first(&d, None), Start::First(Some(_))));
        fs::remove_dir_all(&d).unwrap();
    }
}