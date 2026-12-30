//! Saved passwords.
//!
//! The whole file is encrypted by Windows for the signed-in user (DPAPI), so site names are not
//! readable either. Nothing is kept in memory: each call decrypts, answers and wipes.
//!
//! A login belongs to one exact origin. It is never offered to another subdomain, another port,
//! or a page that is not encrypted.

use std::path::{Path, PathBuf};
use std::{fs, io, ptr, slice};

use serde::{Deserialize, Serialize};
use windows::core::w;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::*;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Login {
    pub origin: String,
    pub user: String,
    pub password: String,
}

impl Drop for Login {
    fn drop(&mut self) {
        // SAFETY: zeros are valid UTF-8.
        wipe(unsafe { self.password.as_bytes_mut() });
    }
}

pub struct Vault {
    path: PathBuf,
}

impl Vault {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("passwords.vault") }
    }

    /// Logins for the page at `url`.
    pub fn for_page(&self, url: &str) -> io::Result<Vec<Login>> {
        let Some(origin) = origin(url) else { return Ok(Vec::new()) };
        let mut all = self.read()?;
        all.retain(|l| l.origin == origin);
        Ok(all)
    }

    /// Origins and user names, for the password list. Passwords are left out.
    pub fn list(&self) -> io::Result<Vec<(String, String)>> {
        Ok(self.read()?.iter().map(|l| (l.origin.clone(), l.user.clone())).collect())
    }

    /// Adds a login or replaces the password of an existing one. False if the page may not have one.
    pub fn save(&self, url: &str, user: &str, password: &str) -> io::Result<bool> {
        let Some(origin) = origin(url) else { return Ok(false) };
        let mut all = self.read()?;
        all.retain(|l| l.origin != origin || l.user != user);
        all.push(Login { origin, user: user.into(), password: password.into() });
        self.write(&all)?;
        Ok(true)
    }

    pub fn remove(&self, origin: &str, user: &str) -> io::Result<()> {
        let mut all = self.read()?;
        all.retain(|l| l.origin != origin || l.user != user);
        self.write(&all)
    }

    /// A vault that cannot be decrypted is an error, never an empty list: saving over it would
    /// destroy the passwords in it.
    fn read(&self) -> io::Result<Vec<Login>> {
        let sealed = match fs::read(&self.path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut plain = crypt(&sealed, false)?;
        let logins = serde_json::from_slice(&plain).map_err(io::Error::from);
        wipe(&mut plain);
        logins
    }

    fn write(&self, all: &[Login]) -> io::Result<()> {
        let mut plain = serde_json::to_vec(all)?;
        let sealed = crypt(&plain, true);
        wipe(&mut plain);
        let tmp = self.path.with_extension("tmp");
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&tmp, sealed?)?;
        fs::rename(&tmp, &self.path)
    }
}

/// `https://host:port` of a page that may hold a login, else `None`.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let host = authority.rsplit('@').next()?.to_ascii_lowercase();
    let name = if host.starts_with('[') {
        host.split_inclusive(']').next()?
    } else {
        host.split(':').next()?
    };
    let local = matches!(name, "localhost" | "127.0.0.1" | "[::1]");
    if name.is_empty() || !(scheme == "https" || scheme == "http" && local) {
        return None;
    }
    let host = if scheme == "https" { host.strip_suffix(":443").unwrap_or(&host) } else { &host };
    Some(format!("{scheme}://{host}"))
}

fn crypt(data: &[u8], seal: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(io::Error::other)?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the input outlives the call; Windows allocates the output and we free it.
    unsafe {
        if seal {
            CryptProtectData(&input, w!("Pane passwords"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        }
        let bytes = slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = bytes.to_vec();
        wipe(bytes);
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(copy)
    }
}

fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        // Volatile, so the compiler cannot drop it.
        unsafe { ptr::write_volatile(b, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_secure_origin() {
        assert_eq!(origin("https://A.com/login?x").as_deref(), Some("https://a.com"));
        assert_eq!(origin("https://a.com:443/").as_deref(), Some("https://a.com"));
        assert_eq!(origin("https://a.com:8443/").as_deref(), Some("https://a.com:8443"));
        assert_eq!(origin("https://a.com@evil.com/").as_deref(), Some("https://evil.com"));
        assert_eq!(origin("https://evil.com\\@a.com/").as_deref(), Some("https://evil.com"));
        assert_eq!(origin("http://localhost:3000/").as_deref(), Some("http://localhost:3000"));
        assert_eq!(origin("http://a.com/"), None);
        assert_eq!(origin("http://localhost.evil.com/"), None);
        assert_eq!(origin("about:blank"), None);
    }

    #[test]
    fn round_trip_encrypted_and_never_overwrites_damage() {
        let dir = std::env::temp_dir().join(format!("pane-vault-{}", std::process::id()));
        let v = Vault::new(&dir);
        assert!(v.save("https://a.com/x", "me", "first").unwrap());
        assert!(v.save("https://a.com/y", "me", "s3cret-value").unwrap());
        assert!(!v.save("http://a.com/", "me", "x").unwrap());
        let got = v.for_page("https://a.com/z").unwrap();
        assert!(got.len() == 1 && got[0].password == "s3cret-value");
        assert!(v.for_page("https://sub.a.com/").unwrap().is_empty());
        let raw = fs::read(&v.path).unwrap();
        for secret in ["s3cret-value", "a.com"] {
            assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
        fs::write(&v.path, b"damaged").unwrap();
        assert!(v.save("https://b.com/", "me", "x").is_err());
        assert_eq!(fs::read(&v.path).unwrap(), b"damaged");
        fs::remove_dir_all(&dir).unwrap();
    }
}
