//! Runs a program with time and output limits.

use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub struct Output {
    pub ok: bool,
    pub out: Vec<u8>,
    pub err: String,
}

#[derive(Debug)]
pub enum Broken {
    Stopped,
    TooLong,
    TooMuch,
    Io(io::Error),
}

const LONGEST_COMPLAINT: usize = 16 * 1024;

pub fn run(
    command: &mut Command,
    input: &[u8],
    patience: Duration,
    most: usize,
    stopped: &dyn Fn() -> bool,
) -> Result<Output, Broken> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
        command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(Broken::Io)?;
    let group = Group::of(&child)
        .inspect_err(|_| drop(child.kill()))
        .map_err(Broken::Io)?;
    let (mut stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let input = input.to_vec();
    std::thread::spawn(move || stdin.take().map(|mut s| s.write_all(&input)));
    let (tell, out) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let read = stdout.map(|s| s.take(most as u64 + 1).read_to_end(&mut all));
        let _ = tell.send(read.transpose().map(|_| all));
    });
    let (tell, err) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut end, mut buf) = (Vec::new(), [0; 4096]);
        if let Some(mut s) = stderr {
            while let Ok(n @ 1..) = s.read(&mut buf) {
                end.extend_from_slice(&buf[..n]);
                let extra = end.len().saturating_sub(LONGEST_COMPLAINT);
                end.drain(..extra);
            }
        }
        let _ = tell.send(String::from_utf8_lossy(&end).into_owned());
    });

    let began = Instant::now();
    let mut written = None;
    let status = loop {
        if stopped() {
            return Err(Broken::Stopped);
        }
        if began.elapsed() > patience {
            return Err(Broken::TooLong);
        }
        if written.is_none()
            && let Ok(read) = out.try_recv()
        {
            let all = read.map_err(Broken::Io)?;
            if all.len() > most {
                return Err(Broken::TooMuch);
            }
            written = Some(all);
        }
        if let Some(status) = child.try_wait().map_err(Broken::Io)? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    drop(group);
    let wait = Duration::from_secs(5);
    let late = |_| Broken::Io(io::Error::other("the program's output did not end"));
    let out = match written {
        Some(all) => all,
        None => out.recv_timeout(wait).map_err(late)?.map_err(Broken::Io)?,
    };
    if out.len() > most {
        return Err(Broken::TooMuch);
    }
    Ok(Output {
        ok: status.success(),
        out,
        err: err.recv_timeout(wait).map_err(late)?,
    })
}

/// A job object that ends the program together with its child processes.
struct Group(#[cfg(windows)] windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Group {
    fn of(child: &Child) -> io::Result<Group> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: the job is a handle of its own, closed in `drop`; the structure is plain data of the size that is given.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let group = Group(job);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&limits) as u32;
            let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size);
            if set == 0 || AssignProcessToJobObject(job, child.as_raw_handle()) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(group)
        }
    }
}

#[cfg(windows)]
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: made in `of` and closed only here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn shell(line: &str) -> Command {
        let mut c = Command::new("cmd.exe");
        c.args(["/d", "/c", line]);
        c
    }
    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn what_it_says_and_how_it_ends() {
        let r = run(
            &mut shell("findstr x & echo bad 1>&2 & exit 3"),
            b"axb\nc\n",
            LONG,
            100,
            &|| false,
        )
        .unwrap();
        assert_eq!(
            (r.ok, String::from_utf8_lossy(&r.out).trim(), r.err.trim()),
            (false, "axb", "bad")
        );
        assert!(run(&mut shell("exit 0"), b"", LONG, 0, &|| false).unwrap().ok);
        assert!(matches!(
            run(&mut Command::new("no-such-program.exe"), b"", LONG, 0, &|| false),
            Err(Broken::Io(_))
        ));
    }

    #[test]
    fn it_is_ended_with_everything_it_started() {
        let mut c = shell("ping -n 20 127.0.0.1");
        let began = Instant::now();
        let r = run(&mut c, b"", Duration::from_millis(300), 1 << 20, &|| false);
        assert!(matches!(r, Err(Broken::TooLong)));
        let r = run(&mut c, b"", LONG, 1 << 20, &|| {
            began.elapsed() > Duration::from_millis(700)
        });
        assert!(matches!(r, Err(Broken::Stopped)));
        let r = run(&mut c, b"", LONG, 10, &|| false);
        assert!(matches!(r, Err(Broken::TooMuch)));
        assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    }
}
