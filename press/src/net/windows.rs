//! Requests through WinHTTP, which is part of Windows: its TLS, proxy settings and HTTP/2, at no
//! cost to the program.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::{learn, Ask, Head, AGENT, MAX};
use crate::url;

/// A worker starts: pictures are read by a part of Windows that wants this.
pub fn begin() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn end(_last: bool) {
    unsafe { CoUninitialize() };
}

struct H(*mut c_void);
unsafe impl Send for H {}
unsafe impl Sync for H {}
impl Drop for H {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn session() -> &'static H {
    static S: OnceLock<H> = OnceLock::new();
    S.get_or_init(|| unsafe {
        let h = WinHttpOpen(&HSTRING::from(AGENT), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        let _ = WinHttpSetOption(Some(h), WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, Some(&WINHTTP_PROTOCOL_FLAG_HTTP2.to_le_bytes()));
        let _ = WinHttpSetTimeouts(h, 8000, 8000, 10000, 15000);
        H(h)
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn header(r: &H, what: u32) -> String {
    let mut b = [0u16; 512];
    let mut n = (b.len() * 2) as u32;
    let ok = unsafe { WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some(b.as_mut_ptr().cast()), &mut n, std::ptr::null_mut()) };
    if ok.is_ok() { String::from_utf16_lossy(&b[..n as usize / 2]) } else { String::new() }
}

fn learn_from(r: &H) {
    let mut b = [0u16; 256];
    let mut n = (b.len() * 2) as u32;
    let ok = unsafe { WinHttpQueryHeaders(r.0, WINHTTP_QUERY_CUSTOM, w!("Strict-Transport-Security"), Some(b.as_mut_ptr().cast()), &mut n, std::ptr::null_mut()) };
    // After a redirect the header is that of another site.
    let mut a = vec![0u16; 4096];
    let mut m = (a.len() * 2) as u32;
    let at = unsafe { WinHttpQueryOption(r.0, WINHTTP_OPTION_URL, Some(a.as_mut_ptr().cast()), &mut m) };
    let at = if at.is_ok() { String::from_utf16_lossy(&a[..m as usize / 2]) } else { String::new() };
    if ok.is_ok() && at.starts_with("https:") {
        learn(url::host(&at), &String::from_utf16_lossy(&b[..n as usize / 2]));
    }
}

pub fn request(a: Ask, stop: &AtomicBool, each: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, String> {
    let Ask { url: u, host, port, path, tls, head, quick } = a;
    let why = |e: windows::core::Error| match e.code().0 as u32 & 0xFFFF {
        12002 => "the site does not answer".to_string(),
        12007 => "there is no such site".to_string(),
        12029 | 12030 => "the site cannot be reached".to_string(),
        12175 | 12037 | 12038 | 12044 | 12045 | 12057 | 12157 | 12169 | 12170 | 12179 => "the connection to the site is not secure".to_string(),
        _ => e.message(),
    };
    unsafe {
        let c = H(WinHttpConnect(session().0, &HSTRING::from(host), port, 0));
        let flags = if tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = H(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if r.0.is_null() {
            return Err(why(windows::core::Error::from_thread()));
        }
        let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_COOKIES.to_le_bytes()));
        if quick {
            let _ = WinHttpSetTimeouts(r.0, 3000, 3000, 5000, 10000);
        }
        WinHttpSendRequest(r.0, Some(&wide(&head)), None, 0, 0, 0).map_err(why)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(why)?;
        let mut h = Head { ctype: header(&r, WINHTTP_QUERY_CONTENT_TYPE), gz: header(&r, WINHTTP_QUERY_CONTENT_ENCODING).contains("gzip"), ..Default::default() };
        h.status = header(&r, WINHTTP_QUERY_STATUS_CODE).parse().unwrap_or(0);
        if tls {
            learn_from(&r);
        }
        let mut b = vec![0u16; 4096];
        let mut n = (b.len() * 2) as u32;
        h.url = match WinHttpQueryOption(r.0, WINHTTP_OPTION_URL, Some(b.as_mut_ptr().cast()), &mut n) {
            Ok(()) => String::from_utf16_lossy(&b[..n as usize / 2]).trim_end_matches('\0').to_string(),
            Err(_) => u.to_string(),
        };
        let mut buf = vec![0u8; 32 << 10];
        let mut total = 0;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            let mut n = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).map_err(why)?;
            total += n as usize;
            if n == 0 || !each(&h, &buf[..n as usize]) || total > MAX {
                return Ok(h);
            }
        }
    }
}
