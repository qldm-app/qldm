//! Makes the application open magnet links and `.torrent` files. Its bundle lists both in `Info.plist`.

use std::io;
use std::path::Path;

use objc2_core_foundation::{CFRetained, CFString, CFURL};
use objc2_core_services::LSRegisterURL;

/// The identifier of the application, as in `Info.plist`
pub const BUNDLE: &str = "io.github.qldm-app.qldm";
const SCHEME: &str = "magnet";
const TYPE: &str = "org.bittorrent.torrent";
const ALL_ROLES: u32 = u32::MAX;

// Deprecated in favor of functions that need an event loop and report the result later.
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSSetDefaultHandlerForURLScheme(scheme: &CFString, bundle: &CFString) -> i32;
    fn LSCopyDefaultHandlerForURLScheme(scheme: &CFString) -> Option<std::ptr::NonNull<CFString>>;
    fn LSSetDefaultRoleHandlerForContentType(kind: &CFString, roles: u32, bundle: &CFString) -> i32;
    fn LSCopyDefaultRoleHandlerForContentType(kind: &CFString, roles: u32) -> Option<std::ptr::NonNull<CFString>>;
}

/// The bundle, which `offer` registers.
pub fn usual() -> io::Result<String> {
    let bundle = qldm_ipc::bundle().ok_or_else(|| io::Error::other("this program is not part of QLDM.app"))?;
    let path = bundle.into_os_string().into_string();
    path.map_err(|_| io::Error::other("the path of the application is not valid text"))
}

fn done(status: i32) -> io::Result<()> {
    match status {
        0 => Ok(()),
        status => Err(io::Error::other(format!("macOS reports the error {status}"))),
    }
}

/// macOS does this by itself when an application is copied to the Applications folder.
pub fn offer(bundle: &str, _: &Path) -> io::Result<()> {
    let url = CFURL::from_file_path(Path::new(bundle)).ok_or(io::ErrorKind::InvalidInput)?;
    // SAFETY: a valid address.
    done(unsafe { LSRegisterURL(&url, true) })
}

/// The registration ends when the application is deleted.
pub fn withdraw(_: &str, _: &Path) -> io::Result<()> {
    Ok(())
}

pub fn make_default() -> io::Result<()> {
    offer(&usual()?, Path::new(""))?;
    let text = CFString::from_str;
    // SAFETY: texts that outlive the calls.
    unsafe {
        done(LSSetDefaultHandlerForURLScheme(&text(SCHEME), &text(BUNDLE)))?;
        done(LSSetDefaultRoleHandlerForContentType(
            &text(TYPE),
            ALL_ROLES,
            &text(BUNDLE),
        ))
    }
}

pub fn are_ours() -> bool {
    let text = CFString::from_str;
    // SAFETY: the functions return texts that the caller has to release.
    let handlers = unsafe {
        [
            LSCopyDefaultHandlerForURLScheme(&text(SCHEME)),
            LSCopyDefaultRoleHandlerForContentType(&text(TYPE), ALL_ROLES),
        ]
        .map(|h| h.map(|h| CFRetained::from_raw(h).to_string()))
    };
    handlers
        .iter()
        .all(|h| h.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(BUNDLE)))
}
