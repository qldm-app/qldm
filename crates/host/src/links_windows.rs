//! Registers the application for magnet links and `.torrent` files.

use std::io;
use std::path::Path;

use windows_sys::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_PROGID, AssocQueryStringW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify,
};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_WRITE};

use crate::register::absent_is_fine;

const NAME: &str = "QLDM";
const MAGNET: &str = "QLDM.Magnet";
const TORRENT: &str = "QLDM.Torrent";

/// The registry key that `offer` and `withdraw` change.
pub fn usual() -> io::Result<String> {
    Ok("Software".into())
}

fn user() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

fn command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

pub fn offer(software: &str, exe: &Path) -> io::Result<()> {
    let put = |key: &str, values: &[(&str, &str)]| -> io::Result<()> {
        let (key, _) = user().create_subkey(format!(r"{software}\{key}"))?;
        values.iter().try_for_each(|(name, value)| key.set_value(name, value))
    };
    let (open, icon) = (command(exe), format!("{},0", exe.display()));
    for (class, name) in [(MAGNET, "Magnet link"), (TORRENT, "Torrent")] {
        put(&format!(r"Classes\{class}"), &[("", name)])?;
        put(&format!(r"Classes\{class}\DefaultIcon"), &[("", &icon)])?;
        put(&format!(r"Classes\{class}\shell\open\command"), &[("", &open)])?;
    }
    put(&format!(r"Classes\{MAGNET}"), &[("URL Protocol", "")])?;
    put(r"Classes\.torrent\OpenWithProgids", &[(TORRENT, "")])?;
    let about = [
        ("ApplicationName", NAME),
        ("ApplicationDescription", "Download manager"),
        ("ApplicationIcon", &icon),
    ];
    put(r"QLDM\Capabilities", &about)?;
    put(r"QLDM\Capabilities\URLAssociations", &[("magnet", MAGNET)])?;
    put(r"QLDM\Capabilities\FileAssociations", &[(".torrent", TORRENT)])?;
    put(
        "RegisteredApplications",
        &[(NAME, &format!(r"{software}\QLDM\Capabilities"))],
    )?;
    tell();
    Ok(())
}

pub fn withdraw(software: &str, exe: &Path) -> io::Result<()> {
    let open = user().open_subkey(format!(r"{software}\Classes\{MAGNET}\shell\open\command"));
    let open: String = open.and_then(|k| k.get_value("")).unwrap_or_default();
    if !open.eq_ignore_ascii_case(&command(exe)) {
        return Ok(());
    }
    for key in [
        format!(r"Classes\{MAGNET}"),
        format!(r"Classes\{TORRENT}"),
        r"QLDM\Capabilities".into(),
    ] {
        absent_is_fine(user().delete_subkey_all(format!(r"{software}\{key}")))?;
    }
    let _ = user().delete_subkey(format!(r"{software}\QLDM"));
    for (key, value) in [
        (r"Classes\.torrent\OpenWithProgids", TORRENT),
        ("RegisteredApplications", NAME),
    ] {
        let key = user().open_subkey_with_flags(format!(r"{software}\{key}"), KEY_WRITE);
        absent_is_fine(key.and_then(|k| k.delete_value(value)))?;
    }
    tell();
    Ok(())
}

fn tell() {
    // SAFETY: needs no arguments for this.
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
}

/// Whether Windows opens these links with this application.
pub fn are_ours() -> bool {
    let opens = |what: &str| {
        let what: Vec<u16> = what.encode_utf16().chain([0]).collect();
        let (mut class, mut length) = ([0u16; 128], 128);
        // SAFETY: zero-terminated text, and a buffer of the length that is given.
        let found = unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                ASSOCSTR_PROGID,
                what.as_ptr(),
                std::ptr::null(),
                class.as_mut_ptr(),
                &mut length,
            )
        };
        let end = (length as usize).saturating_sub(1).min(class.len());
        (found == 0).then(|| String::from_utf16_lossy(&class[..end]))
    };
    opens("magnet").as_deref() == Some(MAGNET) && opens(".torrent").as_deref() == Some(TORRENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_and_taken_back() {
        let root = format!(r"Software\qldm-links-{}", std::process::id());
        let (exe, other) = (Path::new(r"C:\A b\qldm-desktop.exe"), Path::new(r"C:\c.exe"));
        let value = |key: &str, name: &str| -> Option<String> {
            user().open_subkey(format!(r"{root}\{key}")).ok()?.get_value(name).ok()
        };
        withdraw(&root, exe).unwrap();
        offer(&root, other).unwrap();
        offer(&root, exe).unwrap();
        let open = value(r"Classes\QLDM.Magnet\shell\open\command", "").unwrap();
        assert_eq!(open, r#""C:\A b\qldm-desktop.exe" "%1""#);
        assert_eq!(value(r"Classes\QLDM.Magnet", "URL Protocol").unwrap(), "");
        assert_eq!(value(r"Classes\.torrent", ""), None, "the default is left alone");
        let at = value("RegisteredApplications", "QLDM").unwrap();
        assert_eq!(at, format!(r"{root}\QLDM\Capabilities"));
        assert_eq!(value(r"QLDM\Capabilities\URLAssociations", "magnet").unwrap(), MAGNET);
        withdraw(&root, other).unwrap();
        assert!(value(r"Classes\QLDM.Torrent", "").is_some());
        let (list, _) = user()
            .create_subkey(format!(r"{root}\Classes\.torrent\OpenWithProgids"))
            .unwrap();
        list.set_value("Other.Torrent", &"").unwrap();
        withdraw(&root, exe).unwrap();
        assert!(
            value(r"Classes\QLDM.Torrent", "").is_none() && value(r"QLDM\Capabilities", "ApplicationName").is_none()
        );
        assert!(value("RegisteredApplications", "QLDM").is_none());
        assert!(value(r"Classes\.torrent\OpenWithProgids", "QLDM.Torrent").is_none());
        assert!(value(r"Classes\.torrent\OpenWithProgids", "Other.Torrent").is_some());
        user().delete_subkey_all(&root).unwrap();
    }
}
