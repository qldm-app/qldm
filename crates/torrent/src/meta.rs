//! Torrent metadata and magnet links.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use librqbit::{ByteBufOwned, ValidatedTorrentMetaV1Info, torrent_from_bytes};
use qldm_engine::names::{candidates, safe};

const MOST_FILES: usize = 50_000;
pub const LARGEST: usize = 32 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub size: u64,
    pub padding: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub hash: String,
    pub name: String,
    pub files: Vec<Entry>,
    pub single: bool,
    pub private: bool,
    pub piece: u64,
}

impl Info {
    pub fn size(&self) -> u64 {
        self.shown().map(|(_, f)| f.size).sum()
    }

    pub fn shown(&self) -> impl Iterator<Item = (usize, &Entry)> {
        self.files.iter().enumerate().filter(|(_, f)| !f.padding)
    }

    pub fn size_of(&self, chosen: Option<&[usize]>) -> u64 {
        self.shown()
            .filter(|(i, _)| chosen.is_none_or(|c| c.contains(i)))
            .map(|(_, f)| f.size)
            .sum()
    }

    pub fn read(bytes: &[u8]) -> io::Result<Info> {
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
        if bytes.len() > LARGEST {
            return Err(bad("This torrent file is too large.".into()));
        }
        let torrent = torrent_from_bytes(bytes).map_err(|e| bad(format!("Invalid torrent file: {e}")))?;
        let hash = torrent.info_hash.as_string();
        let private = torrent.info.data.private;
        let single = torrent.info.data.files.is_none();
        let info = librqbit::CloneToOwned::clone_to_owned(&torrent.info.data, None)
            .validate()
            .map_err(|e| bad(format!("Unsupported torrent: {e}")))?;
        Info::of(&info, hash, single, private).map_err(bad)
    }

    /// The tracker addresses of a torrent file.
    pub fn trackers(bytes: &[u8]) -> Vec<String> {
        let torrent = torrent_from_bytes(bytes);
        let all = torrent.iter().flat_map(|t| t.iter_announce());
        all.map(|a| String::from_utf8_lossy(a.as_ref()).into_owned()).collect()
    }

    /// The torrent without UDP trackers, which cannot be reached through a proxy.
    pub(crate) fn without_udp(bytes: &[u8]) -> io::Result<Vec<u8>> {
        let torrent = torrent_from_bytes(bytes);
        let torrent = torrent.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let mut new = b"d13:announce-listl".to_vec();
        for t in Info::trackers(bytes).iter().filter(|t| !is_udp(t)) {
            new.extend(format!("l{}:{t}e", t.len()).into_bytes());
        }
        new.extend(b"e4:info");
        new.extend(torrent.info.raw_bytes.as_ref());
        new.push(b'e');
        Ok(new)
    }

    fn of(
        info: &ValidatedTorrentMetaV1Info<ByteBufOwned>,
        hash: String,
        single: bool,
        private: bool,
    ) -> Result<Info, String> {
        let raw: Vec<(Vec<String>, u64, bool)> = info
            .iter_file_details()
            .take(MOST_FILES + 1)
            .map(|f| (f.filename.to_vec(), f.len, f.attrs().padding))
            .collect();
        if raw.len() > MOST_FILES {
            return Err(format!("This torrent has more than {MOST_FILES} files."));
        }
        let paths = paths(&raw.iter().map(|(names, ..)| names.as_slice()).collect::<Vec<_>>());
        let files: Vec<Entry> = raw
            .iter()
            .zip(paths)
            .map(|((_, size, padding), path)| Entry {
                path,
                size: *size,
                padding: *padding,
            })
            .collect();
        let name = match info.name().filter(|n| !n.trim().is_empty()) {
            Some(name) => safe(&name),
            None if single => files[0].path.to_string_lossy().into_owned(),
            None => format!("Torrent {}", &hash[..8]),
        };
        Ok(Info {
            hash,
            name,
            files,
            single,
            private,
            piece: info.lengths().default_piece_length().into(),
        })
    }
}

fn is_udp(tracker: &str) -> bool {
    let start = tracker.trim_start().get(..4);
    start.is_some_and(|s| s.eq_ignore_ascii_case("udp:"))
}

/// Validates the paths of the torrent and makes them valid for Windows.
fn paths(all: &[&[String]]) -> Vec<PathBuf> {
    let key = |p: &std::path::Path| p.to_string_lossy().to_lowercase();
    let clean = |parts: &[String]| -> Vec<String> {
        let parts = parts.iter().filter(|p| !p.is_empty() && *p != ".").map(|p| safe(p));
        let mut parts: Vec<String> = parts.collect();
        if parts.len() > 32 {
            parts.drain(16..parts.len() - 16);
        }
        if parts.is_empty() {
            vec!["download".into()]
        } else {
            parts
        }
    };
    let cleaned: Vec<Vec<String>> = all.iter().map(|p| clean(p)).collect();
    let folders: HashSet<String> = cleaned
        .iter()
        .flat_map(|p| (1..p.len()).map(|n| key(&p[..n].iter().collect::<PathBuf>())))
        .collect();
    let mut taken = HashSet::new();
    cleaned
        .iter()
        .map(|parts| {
            let (file, folder) = parts.split_last().expect("there is one");
            let folder: PathBuf = folder.iter().collect();
            candidates(&folder, file)
                .find(|p| !folders.contains(&key(p)) && taken.insert(key(p)))
                .expect("numbers do not end")
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Magnet {
    pub hash: String,
    pub name: Option<String>,
    pub trackers: Vec<String>,
}

impl Magnet {
    pub fn read(link: &str) -> Result<Magnet, String> {
        let link = librqbit::Magnet::parse(link.trim()).map_err(|e| format!("Invalid magnet link: {e}"))?;
        let hash = link.as_id20().ok_or("BitTorrent v2 magnet links are not supported.")?;
        Ok(Magnet {
            hash: hash.as_string(),
            trackers: link.trackers,
            name: link.name.filter(|n| !n.trim().is_empty()).map(|n| safe(&n)),
        })
    }

    pub(crate) fn without_udp(&self) -> String {
        let trackers = self.trackers.iter().filter(|t| !is_udp(t));
        let trackers: String = trackers
            .map(|t| url::form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>())
            .map(|t| format!("&tr={t}"))
            .collect();
        format!("magnet:?xt=urn:btih:{}{trackers}", self.hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(all: &[&[&str]]) -> Vec<String> {
        let all: Vec<Vec<String>> = all.iter().map(|p| p.iter().map(|s| s.to_string()).collect()).collect();
        paths(&all.iter().map(Vec::as_slice).collect::<Vec<_>>())
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn names_stay_in_the_folder() {
        let bad = of(&[
            &["..", "..", "evil.exe"],
            &["C:evil.exe"],
            &["C:\\Windows\\evil.exe"],
            &["/etc/passwd"],
            &["\\\\server\\share\\x"],
            &["a.txt:stream"],
            &["CON", "nul.txt"],
            &[".", "", "x."],
            &[],
        ]);
        for p in &bad {
            let path = std::path::Path::new(p);
            assert!(
                path.components().all(|c| matches!(c, std::path::Component::Normal(_))) && !p.contains(':'),
                "{p}"
            );
        }
        assert_eq!(bad[1], "C_evil.exe");
        assert_eq!(bad[5], "a.txt_stream");
        assert_eq!(bad[6], "_CON/_nul.txt");
        assert_eq!(bad[7], "x");
    }

    #[test]
    fn no_two_files_share_a_place() {
        assert_eq!(
            of(&[&["A.txt"], &["a.TXT"], &["a?.txt"], &["a*.txt"]]),
            ["A.txt", "a (2).TXT", "a_.txt", "a_ (2).txt"]
        );
        assert_eq!(of(&[&["x"], &["X", "y"]]), ["x (2)", "X/y"], "a file and a folder");
        assert_eq!(of(&[&["x (2)"], &["x"], &["x"]]), ["x (2)", "x", "x (3)"]);
    }

    #[test]
    fn magnet_links() {
        let hash = "cab507494d02ebb1178b38f2e9d7be299c86b862";
        let m = Magnet::read(&format!(
            "magnet:?xt=urn:btih:{hash}&dn=a%2F..%2Fb&tr=udp%3A%2F%2Ft%3A1"
        ))
        .unwrap();
        assert_eq!((m.hash.as_str(), m.name.as_deref()), (hash, Some("a_.._b")));
        let link = "magnet:?xt=urn:btih:cab507494d02ebb1178b38f2e9d7be299c86b862&tr=UDP%3A%2F%2Ft%3A1&tr=https%3A%2F%2Fa%2Fb%3Fc%3D1%26d";
        let reduced = Magnet::read(&Magnet::read(link).unwrap().without_udp()).unwrap();
        assert_eq!(
            (reduced.hash.as_str(), reduced.trackers),
            (hash, vec!["https://a/b?c=1&d".to_string()])
        );
        assert!(Magnet::read("magnet:?dn=x").is_err() && Magnet::read("https://a/").is_err());
    }
}
