//! The counters of Linux and macOS, and files that are mapped instead of read.

use std::os::fd::AsRawFd;
use std::path::Path;

/// Memory of its own, the most it ever had in all, and what it asked for, in bytes.
#[cfg(not(target_os = "macos"))]
pub fn now() -> (usize, usize, usize) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let n = |name: &str| s.lines().find_map(|l| l.strip_prefix(name)?.trim().split(' ').next()?.parse::<usize>().ok()).unwrap_or(0) * 1024;
    (n("RssAnon:"), n("VmHWM:"), n("RssAnon:") + n("VmSwap:"))
}

/// Memory as the Activity Monitor counts it, the most resident memory it ever had, and the most of
/// the first, in bytes.
#[cfg(target_os = "macos")]
pub fn now() -> (usize, usize, usize) {
    unsafe {
        let mut r: libc::rusage_info_v4 = std::mem::zeroed();
        let _ = libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut r).cast());
        let mut u: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut u);
        (r.ri_phys_footprint as usize, u.ru_maxrss as usize, r.ri_lifetime_max_phys_footprint as usize)
    }
}

#[cfg(target_os = "macos")]
extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: usize) -> usize;
}

/// Gives memory freed after a page was made back to the system now, instead of when it runs short.
pub fn tidy() {
    unsafe {
        #[cfg(target_os = "macos")]
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        libc::malloc_trim(0);
    }
}

/// Left alone, glibc keeps a heap for each thread, each with its own unused rest.
pub(crate) fn few_heaps() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            libc::mallopt(libc::M_ARENA_MAX, 2);
        });
    }
}

/// A file as memory. Only the parts that are looked at cost any, and the system can take it back.
pub struct Mapped {
    ptr: *mut libc::c_void,
    len: usize,
}

// SAFETY: a read-only mapping belongs to no thread.
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}

impl Mapped {
    pub fn open(path: &Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
        (ptr != libc::MAP_FAILED).then_some(Self { ptr, len })
    }
}

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr.cast(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}