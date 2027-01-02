//! Allows a single instance and forwards commands to it.

use std::io;
use std::time::Duration;

use qldm_ipc::pipe::{self, Listener};
use serde::{Deserialize, Serialize};

const LONGEST: usize = 256 * 1024;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Show,
    Tray,
    Add(Vec<String>),
    Video(String),
    /// The links on a page
    Links(String),
    /// The images on a page
    Images(String),
    Place(i64),
    Details(i64),
    About,
    Finished(Vec<i64>),
    /// The computer is about to be switched off.
    Ending,
    /// A device wants to connect.
    Visitor,
    /// A known device asks for help with a download.
    Invited,
    Panel(i32, i32),
    /// The small window that stays in front of others
    Mini,
    Closed,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    Clock,
    Window,
}

fn name(seat: Seat) -> io::Result<String> {
    let whose = match seat {
        Seat::Clock => "window",
        Seat::Window => "view",
    };
    Ok(format!("{}-{whose}", qldm_ipc::pipe_name(&qldm_ipc::data_dir()?)?))
}

pub fn tell(seat: Seat, order: &Order) -> io::Result<Option<u32>> {
    let mut there = match pipe::connect(&name(seat)?, Duration::from_secs(5)) {
        // Linux and macOS keep the socket of a program that was killed.
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => return Ok(None),
        there => there?,
    };
    #[cfg(windows)]
    // SAFETY: allows any process to come to the front once. Without it the window would only blink in the taskbar.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
            windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
        )
    };
    qldm_ipc::write(&mut there, order, LONGEST)?;
    qldm_ipc::read(&mut there, LONGEST)
}

pub fn listen(seat: Seat, mut obey: impl FnMut(Order) + Send + 'static) -> io::Result<()> {
    let mut listener = Listener::bind(&name(seat)?)?;
    std::thread::spawn(move || {
        while let Ok(mut client) = listener.accept() {
            if let Ok(Some(order)) = qldm_ipc::read(&mut client, LONGEST) {
                let _ = qldm_ipc::write(&mut client, &std::process::id(), LONGEST);
                obey(order);
            }
        }
    });
    Ok(())
}

pub fn show(order: &Order) -> io::Result<()> {
    if tell(Seat::Window, order)?.is_none() {
        let order = serde_json::to_string(order)?;
        let mut window = qldm_ipc::start_beside("qldm-window", &["--order", &order], &qldm_ipc::data_dir()?)?;
        // Linux and macOS keep an entry for a program that has ended until its end is noticed.
        if cfg!(unix) {
            std::thread::spawn(move || window.wait());
        }
    }
    Ok(())
}
