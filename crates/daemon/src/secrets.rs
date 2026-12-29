//! Encrypts cookies and credentials: on Windows with DPAPI, on Linux with a key that only the user can read.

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
        cipher::protect(&serde_json::to_vec(self)?)
    }

    pub fn open(sealed: &[u8]) -> io::Result<Secrets> {
        Ok(serde_json::from_slice(&cipher::unprotect(sealed)?)?)
    }
}

/// The encrypted text in hexadecimal digits.
pub fn seal_text(text: &str) -> io::Result<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    let sealed = cipher::protect(text.as_bytes())?;
    Ok(sealed.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn open_text(sealed: &str) -> io::Result<String> {
    if sealed.is_empty() {
        return Ok(String::new());
    }
    let digits = |i: usize| sealed.get(i..i + 2).and_then(|d| u8::from_str_radix(d, 16).ok());
    let bytes: Option<Vec<u8>> = (0..sealed.len()).step_by(2).map(digits).collect();
    let plain = cipher::unprotect(&bytes.ok_or(io::ErrorKind::InvalidData)?)?;
    String::from_utf8(plain).map_err(io::Error::other)
}

#[cfg(unix)]
pub use cipher::load_key;

#[cfg(unix)]
mod cipher {
    use std::io::{self, Read, Write};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::Path;
    use std::sync::OnceLock;

    use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};

    const PURPOSE: &[u8] = b"qldm/download-secrets/1";
    static KEY: OnceLock<RandomizedNonceKey> = OnceLock::new();

    /// The key is a file in the data folder, not an entry of the keyring: the daemon also has to work before the keyring
    /// is unlocked, and on systems without one.
    pub fn load_key(data_dir: &Path) -> io::Result<()> {
        let path = data_dir.join("secrets.key");
        let key = match read(&path)? {
            Some(key) => key,
            None => create(&path)?,
        };
        let _ = KEY.set(made(&key)?);
        Ok(())
    }

    fn read(path: &Path) -> io::Result<Option<[u8; 32]>> {
        let mut file = match std::fs::File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            file => file?,
        };
        if file.metadata()?.permissions().mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        let mut key = Vec::new();
        file.read_to_end(&mut key)?;
        // A file of another size is damaged; what it encrypted is lost.
        Ok(key.try_into().ok())
    }

    fn create(path: &Path) -> io::Result<[u8; 32]> {
        let mut key = [0; 32];
        aws_lc_rs::rand::fill(&mut key).map_err(io::Error::other)?;
        let new = path.with_extension("new");
        let _ = std::fs::remove_file(&new);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&key)?;
        file.sync_all()?;
        std::fs::rename(new, path)?;
        Ok(key)
    }

    fn made(key: &[u8]) -> io::Result<RandomizedNonceKey> {
        RandomizedNonceKey::new(&AES_256_GCM, key).map_err(io::Error::other)
    }

    /// Without `load_key`, which only tests omit, the key is valid for this process.
    fn key() -> &'static RandomizedNonceKey {
        KEY.get_or_init(|| {
            let mut key = [0; 32];
            aws_lc_rs::rand::fill(&mut key).expect("random numbers");
            made(&key).expect("a key of the right size")
        })
    }

    pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut data = plain.to_vec();
        let nonce = key()
            .seal_in_place_append_tag(Aad::from(PURPOSE), &mut data)
            .map_err(io::Error::other)?;
        Ok([nonce.as_ref().as_slice(), &data].concat())
    }

    pub fn unprotect(sealed: &[u8]) -> io::Result<Vec<u8>> {
        let (nonce, data) = sealed.split_at_checked(NONCE_LEN).ok_or(io::ErrorKind::InvalidData)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(io::Error::other)?;
        let mut data = data.to_vec();
        let plain = key()
            .open_in_place(nonce, Aad::from(PURPOSE), &mut data)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the data cannot be decrypted"))?;
        Ok(plain.to_vec())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_key_is_kept_and_only_the_user_can_read_it() {
            let dir = testkit::folder("daemon", "key");
            let path = dir.join("secrets.key");
            assert!(read(&path).unwrap().is_none());
            let key = create(&path).unwrap();
            assert_eq!(read(&path).unwrap(), Some(key));
            let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(), 0o600);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!((read(&path).unwrap(), mode()), (Some(key), 0o600));
            std::fs::write(&path, "damaged").unwrap();
            assert!(read(&path).unwrap().is_none());
            assert_ne!(create(&path).unwrap(), key);
        }
    }
}

#[cfg(windows)]
mod cipher {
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
