//! Fault injection for crash tests, enabled by the feature `faults`.
//!
//! `QLDM_FAULT=<point>[:<n>][:power]` terminates the process when the point is reached for the n-th time.
//! `power` also overwrites all data written since the last flush.

#[cfg(not(feature = "faults"))]
mod off {
    use std::fs::File;

    #[inline(always)]
    pub fn at(_point: &str) {}
    #[inline(always)]
    pub fn wrote(_file: &File, _at: u64, _len: usize) {}
    #[inline(always)]
    pub fn sync(file: &File) -> std::io::Result<()> {
        file.sync_data()
    }
}
#[cfg(not(feature = "faults"))]
pub use off::*;

#[cfg(feature = "faults")]
mod on {
    use std::fs::File;
    use std::mem::ManuallyDrop;
    #[cfg(unix)]
    use std::os::fd::{AsRawFd, FromRawFd};
    #[cfg(windows)]
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{LazyLock, Mutex};

    struct Fault {
        point: String,
        nth: u32,
        power: bool,
    }

    static FAULT: LazyLock<Option<Fault>> = LazyLock::new(|| {
        let text = std::env::var("QLDM_FAULT").ok()?;
        let mut parts = text.split(':');
        let point = parts.next()?.to_string();
        let (mut nth, mut power) = (1, false);
        for p in parts {
            if p == "power" {
                power = true
            } else {
                nth = p.parse().expect("QLDM_FAULT")
            }
        }
        Some(Fault { point, nth, power })
    });
    static HITS: AtomicU32 = AtomicU32::new(0);
    static UNFLUSHED: Mutex<Vec<(usize, u64, usize)>> = Mutex::new(Vec::new());

    #[cfg(windows)]
    fn number(file: &File) -> usize {
        file.as_raw_handle() as usize
    }

    #[cfg(unix)]
    fn number(file: &File) -> usize {
        file.as_raw_fd() as usize
    }

    #[cfg(windows)]
    unsafe fn file(number: usize) -> File {
        // SAFETY: see the caller.
        unsafe { File::from_raw_handle(number as _) }
    }

    #[cfg(unix)]
    unsafe fn file(number: usize) -> File {
        // SAFETY: see the caller.
        unsafe { File::from_raw_fd(number as _) }
    }

    fn overwrite(file: &File, bytes: &[u8], at: u64) {
        #[cfg(windows)]
        let _ = std::os::windows::fs::FileExt::seek_write(file, bytes, at);
        #[cfg(unix)]
        let _ = std::os::unix::fs::FileExt::write_all_at(file, bytes, at);
    }

    pub fn at(point: &str) {
        let Some(f) = &*FAULT else { return };
        if f.point != point || HITS.fetch_add(1, Ordering::SeqCst) + 1 != f.nth {
            return;
        }
        let lost = ManuallyDrop::new(UNFLUSHED.lock().unwrap());
        if f.power {
            for &(number, at, len) in lost.iter() {
                // SAFETY: whoever calls `wrote` keeps the file open until it is flushed, and `sync` forgets its entries then.
                let file = ManuallyDrop::new(unsafe { file(number) });
                overwrite(&file, &vec![0xAA; len], at);
            }
        }
        // SAFETY: ends this process; no memory is involved.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            TerminateProcess(GetCurrentProcess(), 99);
        }
        // SAFETY: as above.
        #[cfg(unix)]
        unsafe {
            libc::_exit(99)
        }
        #[cfg(windows)]
        unreachable!("the process was ended");
    }

    pub fn wrote(file: &File, at: u64, len: usize) {
        if FAULT.as_ref().is_some_and(|f| f.power) {
            UNFLUSHED.lock().unwrap().push((number(file), at, len));
        }
    }

    pub fn sync(file: &File) -> std::io::Result<()> {
        let before = UNFLUSHED.lock().unwrap().len();
        file.sync_data()?;
        let number = number(file);
        let mut i = 0;
        UNFLUSHED.lock().unwrap().retain(|&(h, ..)| {
            i += 1;
            i > before || h != number
        });
        Ok(())
    }
}
#[cfg(feature = "faults")]
pub use on::*;
