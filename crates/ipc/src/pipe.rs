//! Named pipe with access restricted to the current user.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const MOST_CLIENTS: u32 = 64;
const BUFFER: u32 = 64 * 1024;

fn checked(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: it came from a function documented to be freed this way, and is freed once.
        unsafe { LocalFree(self.0) };
    }
}

fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: `sid` is valid for the call; the result is a zero-terminated string that `Local` frees.
    unsafe {
        checked(ConvertSidToStringSidW(sid, &mut text))?;
        let _free = Local(text.cast());
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16(std::slice::from_raw_parts(text, len)).map_err(io::Error::other)
    }
}

pub fn user_sid() -> io::Result<String> {
    let mut info = [0u64; 32];
    // SAFETY: the buffer's size is passed on and the token is closed; `TOKEN_USER` is read only after success.
    unsafe {
        let mut token: HANDLE = null_mut();
        checked(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
        let mut len = 0;
        let size = std::mem::size_of_val(&info) as u32;
        let got = checked(GetTokenInformation(
            token,
            TokenUser,
            info.as_mut_ptr().cast(),
            size,
            &mut len,
        ));
        CloseHandle(token);
        got?;
        sid_text((*info.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

fn access_list(sid: &str) -> String {
    format!("O:{sid}D:P(A;;GA;;;{sid})S:(ML;;NWNR;;;ME)")
}

pub struct Listener {
    name: Vec<u16>,
    access: Local,
    next: OwnedHandle,
}

// SAFETY: the security descriptor is only read, and owned by the listener.
unsafe impl Send for Listener {}

impl Listener {
    /// Fails if the pipe already exists.
    pub fn bind(name: &str) -> io::Result<Listener> {
        let name: Vec<u16> = std::ffi::OsStr::new(name).encode_wide().chain([0]).collect();
        let sddl: Vec<u16> = access_list(&user_sid()?).encode_utf16().chain([0]).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the text is zero-terminated; the descriptor is freed by `Local`.
        checked(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        })?;
        let access = Local(descriptor);
        let next = instance(&name, &access, true)?;
        Ok(Listener { name, access, next })
    }

    pub fn accept(&mut self) -> io::Result<File> {
        loop {
            // SAFETY: the handle is a pipe of ours, opened without overlapped I/O.
            let connected = checked(unsafe { ConnectNamedPipe(self.next.as_raw_handle() as HANDLE, null_mut()) });
            let gone = match connected {
                Ok(()) => false,
                Err(e) => match e.raw_os_error().map(|c| c as u32) {
                    Some(ERROR_PIPE_CONNECTED) => false,
                    Some(ERROR_NO_DATA) => true,
                    _ => return Err(e),
                },
            };
            let client = std::mem::replace(&mut self.next, instance(&self.name, &self.access, false)?);
            if !gone {
                return Ok(File::from(client));
            }
        }
    }
}

fn instance(name: &[u16], access: &Local, first: bool) -> io::Result<OwnedHandle> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: access.0,
        bInheritHandle: 0,
    };
    let first = if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: the name is zero-terminated, the attributes outlive the call, and the handle is owned from here on.
    unsafe {
        let handle = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | first,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            MOST_CLIENTS,
            BUFFER,
            BUFFER,
            0,
            &attributes,
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(handle as _))
    }
}

pub fn connect(name: &str, patience: Duration) -> io::Result<File> {
    let until = Instant::now() + patience;
    let pipe = loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)
        {
            Ok(p) => break p,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    };
    if owner(&pipe)? != user_sid()? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the pipe belongs to another user",
        ));
    }
    Ok(pipe)
}

/// Used to reject a pipe created by another user.
fn owner(pipe: &File) -> io::Result<String> {
    let (mut sid, mut descriptor): (PSID, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
    // SAFETY: the owner points into the descriptor, which `Local` frees after the text was made.
    unsafe {
        let handle = pipe.as_raw_handle() as HANDLE;
        let what = OWNER_SECURITY_INFORMATION;
        let e = GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            what,
            &mut sid,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if e != 0 {
            return Err(io::Error::from_raw_os_error(e as i32));
        }
        let _free = Local(descriptor);
        sid_text(sid)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::ptr::null;

    use windows_sys::Win32::Security::{
        CreateRestrictedToken, CreateWellKnownSid, DuplicateTokenEx, RevertToSelf, SID_AND_ATTRIBUTES,
        SecurityImpersonation, SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_MANDATORY_LABEL, TokenImpersonation,
        TokenIntegrityLevel, WinLowLabelSid,
    };
    use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
    use windows_sys::Win32::System::Threading::SetThreadToken;

    use super::*;

    fn name(test: &str) -> String {
        format!(r"\\.\pipe\qldm-test-{test}-{}", std::process::id())
    }

    #[test]
    fn a_client_talks_to_the_listener_and_there_is_only_one() {
        let name = name("talk");
        assert_eq!(
            connect(&name, Duration::ZERO).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let mut listener = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err(), "a second daemon");
        std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..3 {
                    let mut c = listener.accept().unwrap();
                    let mut b = [0; 4];
                    c.read_exact(&mut b).unwrap();
                    c.write_all(&b).unwrap();
                }
            });
            for _ in 0..3 {
                let mut c = connect(&name, Duration::from_secs(5)).unwrap();
                c.write_all(b"ping").unwrap();
                let mut b = [0; 4];
                c.read_exact(&mut b).unwrap();
                assert_eq!(&b, b"ping");
            }
        });
    }

    fn with_token<R: Send>(change: impl FnOnce(HANDLE) -> HANDLE + Send, f: impl FnOnce() -> R + Send) -> R {
        std::thread::scope(|s| {
            s.spawn(|| {
                // SAFETY: plain token calls; the thread ends right after and its token with it.
                unsafe {
                    let (mut own, mut copy): (HANDLE, HANDLE) = (null_mut(), null_mut());
                    checked(OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own)).unwrap();
                    let changed = change(own);
                    checked(DuplicateTokenEx(
                        changed,
                        TOKEN_ALL_ACCESS,
                        null(),
                        SecurityImpersonation,
                        TokenImpersonation,
                        &mut copy,
                    ))
                    .unwrap();
                    lower_if(copy, changed == own);
                    checked(SetThreadToken(null(), copy)).unwrap();
                    let r = f();
                    RevertToSelf();
                    r
                }
            })
            .join()
            .unwrap()
        })
    }

    unsafe fn lower_if(token: HANDLE, lower: bool) {
        if !lower {
            return;
        }
        let mut sid = [0u64; 9];
        let mut len = std::mem::size_of_val(&sid) as u32;
        // SAFETY: the buffer is large enough for any SID (68 bytes).
        unsafe {
            checked(CreateWellKnownSid(
                WinLowLabelSid,
                null_mut(),
                sid.as_mut_ptr().cast(),
                &mut len,
            ))
            .unwrap();
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: sid.as_mut_ptr().cast(),
                    Attributes: SE_GROUP_INTEGRITY as u32,
                },
            };
            let size = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + len;
            checked(SetTokenInformation(
                token,
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size,
            ))
            .unwrap();
        }
    }

    #[test]
    fn nobody_but_the_user_gets_in() {
        let name = name("access");
        let _listener = Listener::bind(&name).unwrap();
        let open = || connect(&name, Duration::ZERO).map(drop).map_err(|e| e.kind());
        let denied = Err(io::ErrorKind::PermissionDenied);
        assert_eq!(with_token(|own| own, open), denied, "a sandboxed process");
        let not_the_user = |own: HANDLE| {
            let mut info = [0u64; 32];
            let (mut len, mut restricted) = (0, null_mut());
            // SAFETY: as in `user_sid`.
            unsafe {
                let size = std::mem::size_of_val(&info) as u32;
                checked(GetTokenInformation(
                    own,
                    TokenUser,
                    info.as_mut_ptr().cast(),
                    size,
                    &mut len,
                ))
                .unwrap();
                let user = (*info.as_ptr().cast::<TOKEN_USER>()).User.Sid;
                let disable = SID_AND_ATTRIBUTES {
                    Sid: user,
                    Attributes: 0,
                };
                checked(CreateRestrictedToken(
                    own,
                    0,
                    1,
                    &disable,
                    0,
                    null(),
                    0,
                    null(),
                    &mut restricted,
                ))
                .unwrap();
            }
            restricted
        };
        assert_eq!(with_token(not_the_user, open), denied, "somebody else");
        assert_eq!(open(), Ok(()), "and the user does");
    }
}
