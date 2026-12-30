//! Opens files, moves them to the Recycle Bin and manages the startup entry.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_NODEFAULT};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW,
    SetCurrentProcessExplicitAppUserModelID, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW, SW_SHOWNORMAL,
};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, RegType};

pub const APP_ID: &str = "QLDM.Desktop";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Task Manager stores disabled startup entries here.
const RUN_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_NAME: &str = "QLDM";

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn open(what: &OsStr) -> io::Result<()> {
    let what = wide(what);
    // SAFETY: zero-terminated text; the other arguments may be null.
    let result = unsafe { ShellExecuteW(null_mut(), null(), what.as_ptr(), null(), null(), SW_SHOWNORMAL) } as usize;
    if result > 32 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result as i32))
    }
}

pub fn reveal(file: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    if !file.exists() {
        let folder = file.parent().unwrap_or(file);
        return open(folder.as_os_str());
    }
    let argument = format!("/select,\"{}\"", file.display());
    std::process::Command::new("explorer.exe")
        .raw_arg(argument)
        .spawn()
        .map(drop)
}

pub fn recycle(file: &Path) -> io::Result<()> {
    let from: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: null_mut(),
        lpszProgressTitle: null(),
    };
    // SAFETY: the list of one name ends with two zeros, as documented, and outlives the call.
    let result = unsafe { SHFileOperationW(&mut operation) };
    if result != 0 || operation.fAnyOperationsAborted != 0 || file.exists() {
        return Err(io::Error::other(format!(
            "{} could not be moved to the Recycle Bin",
            file.display()
        )));
    }
    Ok(())
}

pub fn wait_for_end(pid: u32, patience: Duration) {
    // SAFETY: the handle is checked and closed.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            WaitForSingleObject(process, patience.as_millis() as u32);
            CloseHandle(process);
        }
    }
}

/// The *Transparency effects* setting of Windows.
pub fn transparency() -> bool {
    let key =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    !key.and_then(|k| k.get_value::<u32, _>("EnableTransparency"))
        .is_ok_and(|on| on == 0)
}

/// Plays a WAV file, or the sound of the system.
pub fn play(file: Option<&Path>) {
    if let Some(file) = file {
        let file = wide(file);
        std::thread::spawn(move || {
            // SAFETY: zero-terminated text that lives until the call returns.
            if unsafe { PlaySoundW(file.as_ptr(), null_mut(), SND_FILENAME | SND_NODEFAULT) } == 0 {
                beep();
            }
        });
        return;
    }
    beep();
}

fn beep() {
    // SAFETY: a plain call.
    unsafe { MessageBeep(MB_ICONINFORMATION) };
}

pub fn error_box(text: &str) {
    let (text, title) = (wide(text), wide("QLDM"));
    // SAFETY: zero-terminated texts.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

pub fn take_identity() {
    let id = wide(APP_ID);
    // SAFETY: zero-terminated text.
    unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
}

pub fn introduce(icon: &[u8]) -> io::Result<()> {
    take_identity();
    let file = qldm_ipc::data_dir()?.join("icon.png");
    if std::fs::read(&file).is_ok_and(|old| old == icon) {
    } else {
        std::fs::write(&file, icon)?;
    }
    let (key, _) =
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))?;
    key.set_value("DisplayName", &"QLDM")?;
    key.set_value("IconUri", &file.as_os_str())
}

fn startup_command() -> io::Result<String> {
    let program = qldm_ipc::beside("qldm-desktop")?;
    Ok(format!("\"{}\" --tray", program.display()))
}

pub fn starts_at_login() -> bool {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let command = user.open_subkey(RUN).and_then(|k| k.get_value::<String, _>(RUN_NAME));
    let ours = command.is_ok_and(|c| startup_command().is_ok_and(|s| s.eq_ignore_ascii_case(&c)));
    let approved = user.open_subkey(RUN_APPROVED).and_then(|k| k.get_raw_value(RUN_NAME));
    ours && !approved.is_ok_and(|v| v.vtype == RegType::REG_BINARY && v.bytes.first().is_some_and(|b| b % 2 == 1))
}

pub fn start_at_login(on: bool) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let forget = |path: &str| match user.open_subkey_with_flags(path, KEY_READ | KEY_WRITE) {
        Ok(k) => match k.delete_value(RUN_NAME) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    forget(RUN_APPROVED)?;
    if !on {
        return forget(RUN);
    }
    user.create_subkey(RUN)?.0.set_value(RUN_NAME, &startup_command()?)
}
