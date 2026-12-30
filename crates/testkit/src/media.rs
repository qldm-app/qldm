//! Generates media files for tests.

use std::path::Path;

use qldm_mux::{Container, Kind, Order, join, open};

const H264: &[u8] = include_bytes!("../../mux/tests/files/h264.mp4");
const AAC: &[u8] = include_bytes!("../../mux/tests/files/aac.mp4");
const TS: &[u8] = include_bytes!("../../mux/tests/files/h264-aac.ts");
const WEBM: &[u8] = include_bytes!("../../mux/tests/files/vp9-opus.webm");
const BARE: &[u8] = include_bytes!("../../mux/tests/files/bare.aac");

fn filled(film: &[u8], size: usize, seed: u32) -> Vec<u8> {
    let rest = size.checked_sub(film.len() + 8).expect("too small for the film");
    let len = u32::try_from(rest + 8).unwrap().to_be_bytes();
    [film, &len, b"free", &crate::noise(rest, seed)].concat()
}

pub fn picture(size: usize) -> Vec<u8> {
    filled(H264, size, 1)
}

pub fn sound(size: usize) -> Vec<u8> {
    filled(AAC, size, 2)
}

pub fn stream(size: usize) -> Vec<u8> {
    let mut all = TS.to_vec();
    while all.len() < size {
        all.extend([0x47, 0x1F, 0xFF, 0x10]);
        all.extend(crate::noise(184, all.len() as u32));
    }
    all.truncate(size);
    all
}

pub fn for_pages(dir: &Path) {
    for (name, from) in [("long.mp4", TS.repeat(15)), ("clip.webm", WEBM.to_vec())] {
        let (to, part) = (dir.join(name), dir.join("part"));
        std::fs::write(&part, from).unwrap();
        let order = Order {
            files: vec![part.clone(), part.clone()],
            pieces: Vec::new(),
            only_sound: false,
            subtitles: Vec::new(),
            container: Container::by_ending(to.extension().unwrap().to_str().unwrap()).unwrap(),
            title: "For pages".into(),
            about: Default::default(),
            cut: None,
            to,
        };
        join(&order, &|| false).unwrap();
        std::fs::remove_file(part).unwrap();
    }
}

fn packets(path: &Path, kind: Kind) -> Vec<Vec<u8>> {
    let mut source = open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let Some(track) = source.tracks().iter().position(|t| t.kind == kind) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    while let Some(p) = source.next().unwrap_or_else(|e| panic!("{}: {e}", path.display())) {
        if p.track == track {
            all.push(p.data);
        }
    }
    all
}

pub fn check(path: &Path) {
    let dir = std::env::temp_dir().join(format!(
        "qldm-film-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (kind, whole) in [(Kind::Picture, H264), (Kind::Sound, BARE)] {
        let file = dir.join("whole");
        std::fs::write(&file, whole).unwrap();
        let (want, have) = (packets(&file, kind), packets(path, kind));
        assert_eq!(want.len(), have.len(), "{}: {kind:?}", path.display());
        let same = |a: &Vec<u8>, b: &Vec<u8>| a.ends_with(b) || b.ends_with(a);
        assert!(
            want.iter().zip(&have).all(|(a, b)| same(a, b)),
            "{}: {kind:?}",
            path.display()
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}
