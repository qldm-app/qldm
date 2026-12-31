//! The extension in the extension stores.
//!
//! Windows browsers read a registry key for extensions that other programs install. They only accept extensions
//! of their stores there, and ask the user before they turn one on.

use std::io;

#[cfg(windows)]
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::register::{Family, family};

/// The IDs that the stores gave the extension, or `None` while it is not published there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stores {
    /// Chrome Web Store
    pub chrome: Option<&'static str>,
    /// Microsoft Edge Add-ons
    pub edge: Option<&'static str>,
    /// Name in the address of the page on addons.mozilla.org
    pub firefox: Option<&'static str>,
}

pub const STORES: Stores = Stores {
    chrome: None,
    edge: None,
    firefox: None,
};

/// IDs of extensions that wait for the approval of a store. They may use the host, but are not offered yet.
pub const IN_REVIEW: &[&str] = &[
    // Chrome Web Store
    "ghlifgbdhkmfchhljihgakigiafiemih",
];

const CHROME_UPDATES: &str = "https://clients2.google.com/service/update2/crx";
const EDGE_UPDATES: &str = "https://edge.microsoft.com/extensionwebstorebase/v1/crx";

impl Stores {
    /// The page of the extension in the store that a browser installs from.
    pub fn page(&self, browser: &str) -> Option<String> {
        if family(browser) == Family::Firefox {
            return self
                .firefox
                .map(|name| format!("https://addons.mozilla.org/firefox/addon/{name}/"));
        }
        match (browser, self.edge) {
            ("Edge", Some(id)) => Some(format!("https://microsoftedge.microsoft.com/addons/detail/{id}")),
            _ => self
                .chrome
                .map(|id| format!("https://chromewebstore.google.com/detail/{id}")),
        }
    }

    /// IDs in the stores for Chromium-based browsers, also before the extension is published.
    pub fn chromium_ids(&self) -> impl Iterator<Item = &'static str> + use<> {
        let published = [self.chrome, self.edge].into_iter().flatten();
        published.chain(IN_REVIEW.iter().copied())
    }

    /// Registry key, ID and update address of each offer. Brave and other browsers based on Chromium read the key of
    /// Chrome.
    pub fn offers(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let chrome = self.chrome.map(|id| (id, CHROME_UPDATES));
        let edge = self.edge.map(|id| (id, EDGE_UPDATES)).or(chrome);
        let all = [
            (r"Google\Chrome\Extensions", chrome),
            (r"Microsoft\Edge\Extensions", edge),
        ];
        all.into_iter()
            .filter_map(|(key, offer)| offer.map(|(id, updates)| (key, id, updates)))
            .collect()
    }

    /// Lets the browsers install the extension at their next start.
    #[cfg(windows)]
    pub fn offer(&self, root: &str) -> io::Result<()> {
        for (key, id, updates) in self.offers() {
            let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"{root}\{key}\{id}"))?;
            key.set_value("update_url", &updates)?;
        }
        Ok(())
    }

    /// Browsers remove an extension that is not offered anymore.
    #[cfg(windows)]
    pub fn withdraw(&self, root: &str) -> io::Result<()> {
        for (key, id, _) in self.offers() {
            let key = format!(r"{root}\{key}\{id}");
            crate::register::absent_is_fine(RegKey::predef(HKEY_CURRENT_USER).delete_subkey(key))?;
        }
        Ok(())
    }

    /// Chrome reads a file for each extension, Edge does the same in its own folder.
    #[cfg(target_os = "macos")]
    fn files(&self, root: &str) -> Vec<(std::path::PathBuf, String)> {
        let folder = |key: &str| match key.starts_with("Microsoft") {
            true => "Microsoft Edge",
            false => "Google/Chrome",
        };
        let support = std::path::Path::new(root).join("Library/Application Support");
        let offers = self.offers().into_iter();
        offers
            .map(|(key, id, updates)| {
                let folder = support.join(folder(key)).join("External Extensions");
                (folder.join(format!("{id}.json")), updates.to_string())
            })
            .collect()
    }

    /// Lets the browsers offer the extension at their next start.
    #[cfg(target_os = "macos")]
    pub fn offer(&self, root: &str) -> io::Result<()> {
        for (file, updates) in self.files(root) {
            let Some(folder) = file.parent().filter(|f| f.parent().is_some_and(|p| p.is_dir())) else {
                continue;
            };
            std::fs::create_dir_all(folder)?;
            std::fs::write(&file, serde_json::json!({ "external_update_url": updates }).to_string())?;
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn withdraw(&self, root: &str) -> io::Result<()> {
        for (file, _) in self.files(root) {
            crate::register::absent_is_fine(std::fs::remove_file(file))?;
        }
        Ok(())
    }

    /// Browsers on Linux only read folders of the system. The Debian package adds the files.
    #[cfg(target_os = "linux")]
    pub fn offer(&self, _: &str) -> io::Result<()> {
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub fn withdraw(&self, _: &str) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Stores = Stores {
        chrome: Some("aaaabbbbccccddddeeeeffffgggghhhh"),
        edge: Some("hhhhggggffffeeeeddddccccbbbbaaaa"),
        firefox: Some("qldm"),
    };

    #[test]
    fn every_browser_gets_the_page_of_its_store() {
        let page = |browser| BOTH.page(browser).unwrap();
        assert!(page("Brave").starts_with("https://chromewebstore.google.com/detail/aaaa"));
        assert!(page("Opera").starts_with("https://chromewebstore.google.com/detail/aaaa"));
        assert!(page("Edge").starts_with("https://microsoftedge.microsoft.com/addons/detail/hhhh"));
        assert!(page("LibreWolf").starts_with("https://addons.mozilla.org/firefox/addon/qldm"));
        let one = Stores { edge: None, ..BOTH };
        assert!(one.page("Edge").unwrap().contains("chromewebstore"));
        assert_eq!(Stores::default().page("Chrome"), None);
    }

    #[test]
    fn an_extension_in_review_may_connect_but_is_not_offered() {
        for id in IN_REVIEW {
            assert!(id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b)), "{id}");
            assert!(crate::chromium_ids().any(|ours| ours == *id));
            assert!(STORES.offers().iter().all(|(_, offered, _)| offered != id));
        }
    }

    #[test]
    fn edge_uses_the_chrome_store_if_the_extension_is_only_there() {
        assert_eq!(BOTH.offers()[1].1, BOTH.edge.unwrap());
        let one = Stores { edge: None, ..BOTH };
        assert_eq!(
            one.offers()[1],
            (r"Microsoft\Edge\Extensions", one.chrome.unwrap(), CHROME_UPDATES)
        );
        assert!(Stores::default().offers().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn offering_and_taking_it_back() {
        let root = format!(r"Software\qldm-test-stores-{}", std::process::id());
        let user = RegKey::predef(HKEY_CURRENT_USER);
        BOTH.offer(&root).unwrap();
        BOTH.offer(&root).unwrap();
        let key = format!(r"{root}\Google\Chrome\Extensions\{}", BOTH.chrome.unwrap());
        let told: String = user.open_subkey(&key).unwrap().get_value("update_url").unwrap();
        assert_eq!(told, CHROME_UPDATES);
        BOTH.withdraw(&root).unwrap();
        BOTH.withdraw(&root).unwrap();
        assert!(user.open_subkey(&key).is_err());
        user.delete_subkey_all(&root).unwrap();
    }
}
