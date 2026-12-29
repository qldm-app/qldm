//! Encrypts cookies and credentials with DPAPI.

use std::io;

use serde::{Deserialize, Serialize};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Secrets {
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub authorization: Option<String>,
}

impl Secrets {
    pub fn is_empty(&self) -> bool {
        self.cookie.is_none() && self.authorization.is_none()
    }

    pub fn seal(&self) -> io::Result<Vec<u8>> {
        dpapi::protect(&serde_json::to_vec(self)?)
    }

    pub fn open(sealed: &[u8]) -> io::Result<Secrets> {
        Ok(serde_json::from_slice(&dpapi::unprotect(sealed)?)?)
    }
}

/// The encrypted text in hexadecimal digits.
pub fn seal_text(text: &str) -> io::Result<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    let sealed = dpapi::protect(text.as_bytes())?;
    Ok(sealed.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn open_text(sealed: &str) -> io::Result<String> {
    if sealed.is_empty() {
        return Ok(String::new());
    }
    let digits = |i: usize| sealed.get(i..i + 2).and_then(|d| u8::from_str_radix(d, 16).ok());
    let bytes: Option<Vec<u8>> = (0..sealed.len()).step_by(2).map(digits).collect();
    let plain = dpapi::unprotect(&bytes.ok_or(io::ErrorKind::InvalidData)?)?;
    String::from_utf8(plain).map_err(io::Error::other)
}

#[cfg(windows)]
mod dpapi {
    use std::io;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    const PURPOSE: &[u8] = b"qldm/download-secrets/1";

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        }
    }

    fn call(input: &[u8], seal: bool) -> io::Result<Vec<u8>> {
        let (input, purpose, mut out) = (
            blob(input),
            blob(PURPOSE),
            CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: null_mut(),
            },
        );
        // SAFETY: the inputs are only read; the output is copied, wiped and freed as documented.
        unsafe {
            let ok = if seal {
                CryptProtectData(
                    &input,
                    null(),
                    &purpose,
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    null_mut(),
                    &purpose,
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
            let copy = data.to_vec();
            data.fill(0);
            LocalFree(out.pbData.cast());
            Ok(copy)
        }
    }

    pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
        call(plain, true)
    }

    pub fn unprotect(sealed: &[u8]) -> io::Result<Vec<u8>> {
        call(sealed, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_sealed_and_opened() {
        for text in ["", "p\u{e4}ss"] {
            let sealed = seal_text(text).unwrap();
            assert!(sealed.is_empty() == text.is_empty() && sealed.is_ascii());
            assert_eq!(open_text(&sealed).unwrap(), text);
        }
        assert!(open_text("no digits").is_err() && open_text("abc").is_err());
    }

    #[test]
    fn sealed_and_opened() {
        let s = Secrets {
            cookie: Some("session=s3cret".into()),
            authorization: None,
        };
        let mut sealed = s.seal().unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"s3cret"));
        assert!(Secrets::open(&sealed).unwrap() == s);
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(Secrets::open(&sealed).is_err(), "changed data is noticed");
    }
}
