//! Unix socket with access restricted to the current user.

use std::fs::{File, Permissions};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

fn user() -> u32 {
    // SAFETY: always succeeds.
    unsafe { libc::geteuid() }
}

/// User of the process at the other end.
#[cfg(target_os = "macos")]
fn owner(socket: &UnixStream) -> io::Result<u32> {
    let (mut user, mut group) = (0, 0);
    // SAFETY: the socket is open, and both numbers outlive the call.
    match unsafe { libc::getpeereid(socket.as_raw_fd(), &mut user, &mut group) } {
        0 => Ok(user),
        _ => Err(io::Error::last_os_error()),
    }
}

/// User of the process at the other end.
#[cfg(not(target_os = "macos"))]
fn owner(socket: &UnixStream) -> io::Result<u32> {
    let mut about = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the buffer has the size that is passed on.
    let ok = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut about).cast(),
            &mut size,
        )
    };
    if ok != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(about.uid)
}

fn checked(socket: UnixStream) -> io::Result<File> {
    if owner(&socket)? != user() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the socket belongs to another user",
        ));
    }
    Ok(File::from(OwnedFd::from(socket)))
}

pub struct Listener {
    socket: UnixListener,
    path: PathBuf,
}

impl Listener {
    /// Fails if another process accepts connections. The socket of a process that was killed is replaced.
    pub fn bind(name: &str) -> io::Result<Listener> {
        let path = PathBuf::from(name);
        match UnixStream::connect(&path) {
            Ok(_) => return Err(io::ErrorKind::AddrInUse.into()),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => std::fs::remove_file(&path)?,
            Err(_) => {}
        }
        let socket = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        Ok(Listener { socket, path })
    }

    pub fn accept(&mut self) -> io::Result<File> {
        loop {
            // Other users are refused even if the folder and the permissions let them in.
            if let Ok(client) = checked(self.socket.accept()?.0) {
                return Ok(client);
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `patience` is only needed for named pipes; a socket queues its clients.
pub fn connect(name: &str, _patience: Duration) -> io::Result<File> {
    checked(UnixStream::connect(name)?)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    fn name(test: &str) -> String {
        let folder = std::env::temp_dir();
        format!("{}/qldm-test-{test}-{}.sock", folder.display(), std::process::id())
    }

    #[test]
    fn a_client_talks_to_the_listener_and_there_is_only_one() {
        let name = name("talk");
        assert_eq!(
            connect(&name, Duration::ZERO).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let mut listener = Listener::bind(&name).unwrap();
        let mode = std::fs::metadata(&name).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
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
                let mut c = connect(&name, Duration::ZERO).unwrap();
                c.write_all(b"ping").unwrap();
                let mut b = [0; 4];
                c.read_exact(&mut b).unwrap();
                assert_eq!(&b, b"ping");
            }
        });
        assert!(Listener::bind(&name).is_err(), "a second daemon");
        drop(listener);
        assert!(!std::path::Path::new(&name).exists());
    }

    #[test]
    fn the_socket_of_a_killed_daemon_is_replaced() {
        let name = name("killed");
        let killed = std::mem::ManuallyDrop::new(Listener::bind(&name).unwrap());
        // Closes the socket and leaves its file.
        // SAFETY: the listener is never dropped, so the number is not used again.
        unsafe { libc::close(killed.socket.as_raw_fd()) };
        let refused = connect(&name, Duration::ZERO).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
        drop(Listener::bind(&name).unwrap());
    }

    #[test]
    fn both_ends_know_the_user_of_the_other() {
        let (a, b) = UnixStream::pair().unwrap();
        assert_eq!((owner(&a).unwrap(), owner(&b).unwrap()), (user(), user()));
    }
}
