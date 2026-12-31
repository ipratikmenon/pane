//! One browser for each data folder. A second start hands its address to the first through a socket in the folder,
//! which only this user can enter.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::on_main;

fn socket(data: &Path) -> PathBuf {
    let p = data.join("pane.sock");
    // The system allows 103 bytes. `/tmp` has short names, and the lock says who is first either way.
    if p.as_os_str().len() < 100 {
        return p;
    }
    let n = p.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    // SAFETY: a plain question.
    let dir = PathBuf::from(format!("/tmp/pane-{}", unsafe { libc::getuid() }));
    let _ = std::fs::create_dir(&dir);
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    dir.join(format!("{n:016x}"))
}

/// Whether the folder is ours now. If not, the browser that has it has been told what to open.
pub fn first(data: &Path, open: Option<&str>) -> bool {
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data.join("lock")) else { return true };
    // SAFETY: an open file.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        // Held until the program ends, however it ends.
        std::mem::forget(f);
        let _ = std::fs::remove_file(socket(data));
        return true;
    }
    // The other one may have started just now, too.
    for _ in 0..50 {
        if let Ok(mut s) = UnixStream::connect(socket(data)) {
            let _ = s.write_all(open.unwrap_or("").as_bytes());
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("Pane runs already with this folder, but does not answer.");
    false
}

pub fn listen(data: &Path) {
    let p = socket(data);
    // On a Mac the folder's rights count for the socket; its own are set as well.
    let Ok(l) = UnixListener::bind(&p) else { return };
    let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut url = String::new();
            if s.take(64 << 10).read_to_string(&mut url).is_err() {
                continue;
            }
            on_main(move |a| {
                if url.trim().is_empty() {
                    a.window.makeKeyAndOrderFront(None);
                } else {
                    a.open(&url);
                }
            });
        }
    });
}
