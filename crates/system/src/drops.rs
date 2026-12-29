//! Drag and drop of links and files into the window.

use std::cell::Cell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::{DV_E_FORMATETC, HGLOBAL, HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget,
    IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

pub enum Drop {
    Over(bool),
    Text(String),
    Torrents(Vec<PathBuf>),
}

const MOST: usize = 1 << 20;

#[implement(IDropTarget)]
struct Target {
    effect: Cell<DROPEFFECT>,
    tell: Box<dyn Fn(Drop)>,
}

pub fn take(handle: isize, tell: impl Fn(Drop) + 'static) -> Result<()> {
    let window = HWND(handle as *mut _);
    let target: IDropTarget = Target {
        effect: Cell::new(DROPEFFECT_NONE),
        tell: Box::new(tell),
    }
    .into();
    // SAFETY: a window of this thread, which the toolkit has prepared for dropping. It revokes at the end of the window what is
    // registered then; Windows keeps the target until that.
    unsafe {
        let _ = RevokeDragDrop(window);
        RegisterDragDrop(window, &target)
    }
}

const TEXT: FORMATETC = FORMATETC {
    cfFormat: CF_UNICODETEXT.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

fn text(data: &IDataObject) -> Result<String> {
    // SAFETY: the memory is read only as far as its size goes, while it is locked, and given back afterwards.
    unsafe {
        let mut medium = data.GetData(&TEXT)?;
        let memory: HGLOBAL = medium.u.hGlobal;
        let start = GlobalLock(memory).cast::<u16>();
        let text = (!start.is_null()).then(|| {
            let all = std::slice::from_raw_parts(start, GlobalSize(memory).min(MOST) / 2);
            let end = all.iter().position(|c| *c == 0).unwrap_or(all.len());
            String::from_utf16_lossy(&all[..end])
        });
        let _ = GlobalUnlock(memory);
        ReleaseStgMedium(&mut medium);
        text.ok_or_else(|| DV_E_FORMATETC.into())
    }
}

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ..TEXT
};

/// Browsers also offer links as files. Only `.torrent` files are accepted.
fn torrents(data: &IDataObject) -> Vec<PathBuf> {
    // SAFETY: the list is read only by the functions made for it, and given back afterwards.
    unsafe {
        let Ok(mut medium) = data.GetData(&FILES) else {
            return Vec::new();
        };
        let list = HDROP(medium.u.hGlobal.0);
        let mut found = Vec::new();
        for i in 0..DragQueryFileW(list, u32::MAX, None) {
            let mut path = vec![0; DragQueryFileW(list, i, None) as usize + 1];
            let length = DragQueryFileW(list, i, Some(&mut path)) as usize;
            let path = PathBuf::from(OsString::from_wide(&path[..length.min(path.len())]));
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent")) {
                found.push(path);
            }
        }
        ReleaseStgMedium(&mut medium);
        found
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: Windows gives a valid pointer, here and below.
        unsafe {
            let has_text = |d: &IDataObject| d.QueryGetData(&TEXT).is_ok() || !torrents(d).is_empty();
            let has_text = data.as_ref().is_some_and(has_text);
            let allowed = *effect;
            self.effect.set(match () {
                _ if !has_text => DROPEFFECT_NONE,
                _ if allowed.0 & DROPEFFECT_COPY.0 != 0 => DROPEFFECT_COPY,
                _ if allowed.0 & DROPEFFECT_LINK.0 != 0 => DROPEFFECT_LINK,
                _ => DROPEFFECT_NONE,
            });
            *effect = self.effect.get();
        }
        if self.effect.get() != DROPEFFECT_NONE {
            (self.tell)(Drop::Over(true));
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { *effect = self.effect.get() };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        (self.tell)(Drop::Over(false));
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { *effect = self.effect.get() };
        (self.tell)(Drop::Over(false));
        if self.effect.get() != DROPEFFECT_NONE {
            let data = data.ok()?;
            let torrents = torrents(data);
            (self.tell)(match torrents.is_empty() {
                true => Drop::Text(text(data)?),
                false => Drop::Torrents(torrents),
            });
        }
        Ok(())
    }
}
