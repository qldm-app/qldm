//! Progress on the taskbar button.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_NOPROGRESS, TBPF_NORMAL, TaskbarList};

pub fn progress(handle: isize, percent: Option<u64>) {
    let window = HWND(handle as *mut _);
    // SAFETY: COM calls on a thread that a program with windows has prepared for them.
    let _ = unsafe {
        CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).and_then(|list| match percent {
            Some(p) => list
                .SetProgressState(window, TBPF_NORMAL)
                .and_then(|()| list.SetProgressValue(window, p.min(100), 100)),
            None => list.SetProgressState(window, TBPF_NOPROGRESS),
        })
    };
}
