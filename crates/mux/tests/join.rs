use std::path::{Path, PathBuf};

use qldm_mux::{Codec, Container, Error, Kind, Order, SubtitleFile, join, open};

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files").join(name)
}

fn order(files: &[&str], to: &Path) -> Order {
    let ext = to.extension().unwrap().to_str().unwrap();
    Order {
        files: files.iter().map(|f| file(f)).collect(),
        only_sound: false,
        subtitles: Vec::new(),
        container: Container::by_ending(ext).unwrap(),
        title: "Ein Täst & <more>".into(),
        to: to.to_path_buf(),
    }
}

struct Stream {
    codec: Codec,
    packets: Vec<(f64, Vec<u8>, bool)>,
}

fn read(path: &Path, kind: Kind) -> Stream {
    let mut source = open(path).unwrap();
    let track = source.tracks().iter().position(|t| t.kind == kind).expect("a track");
    let (codec, scale) = (source.tracks()[track].codec(), f64::from(source.tracks()[track].scale));
    let mut packets = Vec::new();
    while let Some(p) = source.next().unwrap() {
        if p.track == track {
            packets.push((p.pts as f64 / scale, p.data, p.key));
        }
    }
    Stream { codec, packets }
}

fn same(a: &Stream, b: &Stream, what: &str) {
    assert_eq!((a.codec, a.packets.len()), (b.codec, b.packets.len()), "{what}");
    let base = a.packets[0].0 - b.packets[0].0;
    for (i, (x, y)) in a.packets.iter().zip(&b.packets).enumerate() {
        assert!(x.1 == y.1, "{what}: packet {i} is another");
        let is_fine = (x.0 - y.0 - base).abs() < 0.03 || y.0 == 0.0;
        assert!(is_fine, "{what}: packet {i} at {} and {}", x.0, y.0);
        assert_eq!(x.2, y.2, "{what}: packet {i} is a key");
    }
}

const CASES: [(&[&str], &str); 12] = [
    (&["h264.mp4", "aac.mp4"], "mp4"),
    (&["h264.mp4", "bare.aac"], "mp4"),
    (&["h264.mp4", "vp9-opus.webm"], "mkv"),
    (&["h264-aac.ts"], "mp4"),
    (&["h264-aac.ts"], "mkv"),
    (&["hevc-ac3.ts"], "mp4"),
    (&["hevc-ac3.ts"], "mkv"),
    (&["vp9-opus.webm"], "webm"),
    (&["vp9-opus.webm"], "mp4"),
    (&["av1.mp4", "aac.mp4"], "mp4"),
    (&["av1.mp4", "vp9-opus.webm"], "webm"),
    (&["h264.mp4", "bare.mp3"], "mp4"),
];

#[test]
fn every_packet_arrives() {
    let dir = testkit::folder("mux", "packets");
    for (i, (files, ext)) in CASES.iter().enumerate() {
        let what = format!("{files:?} to {ext}");
        let to = dir.join(format!("{i}.{ext}"));
        let seconds = join(&order(files, &to), &|| false).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!((seconds - 2.0).abs() < 0.15, "{what}: {seconds}");
        same(&read(&file(files[0]), Kind::Picture), &read(&to, Kind::Picture), &what);
        same(
            &read(&file(files[files.len() - 1]), Kind::Sound),
            &read(&to, Kind::Sound),
            &what,
        );
    }
}

#[test]
fn only_the_sound() {
    let dir = testkit::folder("mux", "sound");
    for (from, ext) in [
        ("h264-aac.ts", "m4a"),
        ("bare.aac", "m4a"),
        ("vp9-opus.webm", "webm"),
        ("bare.mp3", "mp3"),
    ] {
        let to = dir.join(format!("{from}.{ext}"));
        let order = Order {
            only_sound: true,
            ..order(&[from], &to)
        };
        join(&order, &|| false).unwrap();
        assert_eq!(open(&to).unwrap().tracks().len(), 1);
        same(&read(&file(from), Kind::Sound), &read(&to, Kind::Sound), from);
    }
    let to = dir.join("a.opus");
    let opus = Order {
        only_sound: true,
        ..order(&["vp9-opus.webm"], &to)
    };
    assert!((join(&opus, &|| false).unwrap() - 2.0).abs() < 0.1);
    let ogg = std::fs::read(&to).unwrap();
    assert!(ogg.starts_with(b"OggS") && ogg.windows(8).any(|w| w == b"OpusTags"));
    let wrong = Order {
        only_sound: true,
        ..order(&["bare.aac"], &dir.join("b.opus"))
    };
    assert!(matches!(join(&wrong, &|| false), Err(Error::Unknown(_))));
}

#[test]
fn readers_agree() {
    let ts = file("h264-aac.ts");
    same(&read(&file("aac.mp4"), Kind::Sound), &read(&ts, Kind::Sound), "sound");
    let (a, b) = (read(&file("h264.mp4"), Kind::Picture), read(&ts, Kind::Picture));
    assert_eq!(a.packets.len(), b.packets.len());
    for (x, y) in a.packets.iter().zip(&b.packets) {
        assert!((x.0 - y.0 + b.packets[0].0 - a.packets[0].0).abs() < 0.002);
        assert!(
            x.1.ends_with(&y.1[..]) || y.1.ends_with(&x.1[..]),
            "{} {}",
            x.1.len(),
            y.1.len()
        );
    }
}

#[test]
fn subtitles_and_title_are_in_it() {
    let dir = testkit::folder("mux", "subtitles");
    let text = dir.join("s.vtt");
    std::fs::write(&text, "WEBVTT\n\n00:00.500 --> 00:01.000\nGr\u{fc}\u{df}e\n").unwrap();
    for ext in ["mp4", "mkv", "webm"] {
        let to = dir.join(format!("a.{ext}"));
        let files: &[&str] = if ext == "webm" {
            &["vp9-opus.webm"]
        } else {
            &["h264-aac.ts"]
        };
        let mut order = order(files, &to);
        order.subtitles.push(SubtitleFile {
            path: text.clone(),
            language: "de".into(),
            name: "Deutsch".into(),
        });
        join(&order, &|| false).unwrap();
        let bytes = std::fs::read(&to).unwrap();
        let has = |s: &str| bytes.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(has("Grüße") && has("Ein Täst & <more>") && has("Deutsch"), "{ext}");
    }
}

#[test]
fn it_stops_when_asked() {
    let dir = testkit::folder("mux", "stop");
    let mut long = Vec::new();
    let one = std::fs::read(file("bare.aac")).unwrap();
    (0..20).for_each(|_| long.extend(&one));
    std::fs::write(dir.join("long.aac"), long).unwrap();
    let order = Order {
        files: vec![dir.join("long.aac")],
        ..order(&[], &dir.join("a.m4a"))
    };
    assert!(matches!(join(&order, &|| true), Err(Error::Stopped)));
}

#[test]
fn damaged_files_do_no_harm() {
    let dir = testkit::folder("mux", "damage");
    let names = [
        "h264.mp4",
        "aac.mp4",
        "h264-aac.ts",
        "hevc-ac3.ts",
        "vp9-opus.webm",
        "av1.mp4",
        "bare.aac",
        "bare.mp3",
    ];
    let rounds: u64 = std::env::var("QLDM_ROUNDS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(400);
    std::thread::scope(|s| {
        for (n, name) in names.iter().enumerate() {
            let dir = &dir;
            s.spawn(move || {
                let whole = std::fs::read(file(name)).unwrap();
                let from = dir.join(name);
                let mut seed = 0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(n as u64 + 1);
                let mut random = move |below: usize| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 11) as usize % below.max(1)
                };
                for round in 0..rounds {
                    let mut bytes = whole.clone();
                    let near = if round % 2 == 0 {
                        bytes.len().min(2000)
                    } else {
                        bytes.len()
                    };
                    match random(5) {
                        0 => bytes.truncate(random(bytes.len())),
                        1 => {
                            let at = random(near);
                            let end = (at + 1 + random(300)).min(bytes.len());
                            bytes.drain(at..end);
                        }
                        2 => {
                            let at = random(near);
                            let end = (at + 1 + random(8)).min(bytes.len());
                            bytes[at..end].fill(if random(2) == 0 { 0xFF } else { 0 });
                        }
                        _ => {
                            for _ in 0..=random(6) {
                                let at = random(near);
                                bytes[at] = random(256) as u8;
                            }
                        }
                    }
                    std::fs::write(&from, &bytes).unwrap();
                    let ext = ["mp4", "mkv"][random(2)];
                    let to = dir.join(format!("{name}.out.{ext}"));
                    let order = Order {
                        files: vec![from.clone()],
                        ..order(&[], &to)
                    };
                    let begun = std::time::Instant::now();
                    let _ = join(&order, &|| false);
                    assert!(begun.elapsed().as_secs() < 5, "{name}, round {round}: it took too long");
                    let size = std::fs::metadata(&to).map_or(0, |m| m.len());
                    assert!(
                        size < 4 * whole.len() as u64 + 100_000,
                        "{name}, round {round}: {size} bytes"
                    );
                }
            });
        }
    });
}

#[test]
fn pictures_that_go_on_in_the_next_packet() {
    const PACKET: usize = 188;
    let whole = std::fs::read(file("h264-aac.ts")).unwrap();
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let begins = |p: &[u8]| p[1] & 0x40 != 0;
    let body = |p: &[u8]| p[if p[3] & 0x20 == 0 { 4 } else { 5 + p[4] as usize }..].to_vec();
    let (mut film, mut heads) = (Vec::new(), Vec::new());
    let mut tables = Vec::new();
    for p in whole.as_chunks::<PACKET>().0 {
        if pid(p) == 0x100 {
            let mut b = body(p);
            if begins(p) {
                let rest = b.split_off(9 + b[8] as usize);
                heads.push((film.len(), b));
                b = rest;
            }
            film.extend(b);
        } else if tables.len() < 3 * PACKET && pid(p) != 0x101 {
            tables.extend(p);
        }
    }
    assert!(heads.len() == 30, "{}", heads.len());
    let dir = testkit::folder("mux", "cut");
    for shift in [-30, 1, 2, 3] {
        let at = |n: usize| match heads.get(n) {
            Some((0, _)) => 0,
            Some((at, _)) => at.checked_add_signed(shift).unwrap(),
            None => film.len(),
        };
        let mut out = tables.clone();
        for (n, (_, head)) in heads.iter().enumerate() {
            let mut rest: &[u8] = &[&head[..], &film[at(n)..at(n + 1)]].concat();
            let mut first = true;
            while !rest.is_empty() {
                let len = rest.len().min(PACKET - 4);
                let fill = PACKET - 4 - len;
                out.extend([
                    0x47,
                    if first { 0x41 } else { 0x01 },
                    0x00,
                    if fill > 0 { 0x30 } else { 0x10 },
                ]);
                if fill > 0 {
                    out.push(fill as u8 - 1);
                    out.extend((1..fill).map(|i| if i == 1 { 0 } else { 0xFF }));
                }
                out.extend(&rest[..len]);
                (rest, first) = (&rest[len..], false);
            }
        }
        let path = dir.join(format!("cut{shift}.ts"));
        std::fs::write(&path, out).unwrap();
        same(
            &read(&file("h264-aac.ts"), Kind::Picture),
            &read(&path, Kind::Picture),
            &format!("shift {shift}"),
        );
    }
}

#[test]
fn parts_with_other_numbers() {
    let whole = std::fs::read(file("h264-aac.ts")).unwrap();
    let mut other = whole.clone();
    for p in other.as_chunks_mut::<188>().0 {
        match (p[1] & 0x1F, p[2]) {
            (1, n) => p[2] = n + 0x40,
            (0x10, 0) => {
                let table = &mut p[5..];
                table[9] += 0x40;
                for at in (0..table.len() - 5).filter(|i| *i >= 12).collect::<Vec<_>>() {
                    if matches!(table[at..at + 3], [0x1B | 0x0F, 0xE1, 0 | 1]) {
                        table[at + 2] += 0x40;
                    }
                }
            }
            _ => {}
        }
    }
    let dir = testkit::folder("mux", "parts");
    let path = dir.join("three.ts");
    std::fs::write(&path, [&whole[..], &other, &whole].concat()).unwrap();
    let to = dir.join("three.mp4");
    let seconds = join(
        &Order {
            files: vec![path],
            ..order(&[], &to)
        },
        &|| false,
    )
    .unwrap();
    assert!((seconds - 6.0).abs() < 0.2, "{seconds}");
    for kind in [Kind::Picture, Kind::Sound] {
        let (one, three) = (read(&file("h264-aac.ts"), kind), read(&to, kind));
        assert!(
            three.packets.len() >= 3 * one.packets.len() - 2,
            "{}",
            three.packets.len()
        );
        assert!(
            three
                .packets
                .is_sorted_by(|a, b| kind == Kind::Picture || a.0 + 0.01 < b.0)
        );
    }
}
