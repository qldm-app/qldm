use std::path::{Path, PathBuf};

use qldm_mux::{About, Chapter, Codec, Container, Cut, Error, Kind, Order, Pieces, SubtitleFile, join, open, samples};

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files").join(name)
}

fn order(files: &[&str], to: &Path) -> Order {
    let ext = to.extension().unwrap().to_str().unwrap();
    Order {
        files: files.iter().map(|f| file(f)).collect(),
        pieces: Vec::new(),
        only_sound: false,
        subtitles: Vec::new(),
        container: Container::by_ending(ext).unwrap(),
        title: "Ein Täst & <more>".into(),
        about: About::default(),
        cut: None,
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

fn chapter(start: u64, end: u64, title: &str) -> Chapter {
    Chapter {
        start,
        end,
        title: title.into(),
    }
}

#[test]
fn chapters_and_a_cover_are_in_it() {
    let dir = testkit::folder("mux", "chapters");
    // Long enough for more than one page of an Ogg file
    let cover = [&[0xFF, 0xD8, 0xFF, 0xE0][..], &[7; 70_000]].concat();
    for (from, ext) in [
        ("h264-aac.ts", "mp4"),
        ("h264-aac.ts", "mkv"),
        ("vp9-opus.webm", "webm"),
        ("vp9-opus.webm", "mkv"),
        ("bare.aac", "m4a"),
        ("bare.mp3", "mp3"),
        ("vp9-opus.webm", "opus"),
    ] {
        let to = dir.join(format!("{from}.{ext}"));
        let mut order = order(&[from], &to);
        order.only_sound = !matches!(ext, "mp4" | "mkv" | "webm");
        order.about = About {
            artist: Some("Die K\u{fc}nstler".into()),
            chapters: vec![chapter(0, 1000, "Anf\u{e4}nge"), chapter(1000, 2000, "Zweites")],
            cover: Some(cover.clone()),
        };
        let seconds = join(&order, &|| false).unwrap();
        assert!((seconds - 2.0).abs() < 0.15, "{from} to {ext}: {seconds}");
        let bytes = std::fs::read(&to).unwrap();
        let has = |s: &[u8]| bytes.windows(s.len()).any(|w| w == s);
        assert!(has("Anf\u{e4}nge".as_bytes()) && has(b"Zweites"), "{from} to {ext}");
        assert_eq!(
            has(&cover[..60_000]),
            !matches!(ext, "webm" | "opus"),
            "{from} to {ext}"
        );
        if ext != "opus" {
            let kind = if order.only_sound { Kind::Sound } else { Kind::Picture };
            same(&read(&file(from), kind), &read(&to, kind), ext);
        }
    }
}

#[test]
fn a_part_of_a_video() {
    let dir = testkit::folder("mux", "part");
    let cases: [(&[&str], &str); 7] = [
        (&["h264.mp4", "aac.mp4"], "mp4"),
        (&["h264-aac.ts"], "mkv"),
        (&["vp9-opus.webm"], "webm"),
        (&["vp9-opus.webm"], "mp4"),
        (&["bare.aac"], "m4a"),
        (&["bare.mp3"], "mp3"),
        (&["vp9-opus.webm"], "opus"),
    ];
    let (from, to) = (1.25, 1.75);
    for (files, ext) in cases {
        let what = format!("{files:?} to {ext}");
        let path = dir.join(format!("{}.{ext}", files[0]));
        let mut order = order(files, &path);
        order.only_sound = !matches!(ext, "mp4" | "mkv" | "webm");
        order.cut = Some(Cut {
            from,
            to,
            bases: Vec::new(),
        });
        order.about.chapters = vec![
            chapter(0, 1000, "before"),
            chapter(1000, 1500, "first"),
            chapter(1500, 2000, "second"),
        ];
        let seconds = join(&order, &|| false).unwrap_or_else(|e| panic!("{what}: {e}"));
        let bytes = std::fs::read(&path).unwrap();
        let has = |s: &str| bytes.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(has("first") && has("second"), "{what}");
        if order.only_sound {
            assert!(!has("before"), "{what}");
            assert!((seconds - 0.5).abs() < 0.08, "{what}: {seconds}");
            continue;
        }
        let (all, part) = (read(&file(files[0]), Kind::Picture), read(&path, Kind::Picture));
        let base = all.packets[0].0;
        let began = all.packets.iter().rposition(|p| p.2 && p.0 - base <= from).unwrap();
        assert!(part.packets[0].2, "{what} begins with a picture that can be shown");
        for (i, p) in part.packets.iter().enumerate() {
            assert!(all.packets[began + i].1 == p.1, "{what}: packet {i} is another");
        }
        let last = all.packets[began + part.packets.len() - 1].0 - base;
        assert!((last - to).abs() < 0.2, "{what} ends at {last}");
        let skipped = if ext == "mp4" {
            from
        } else {
            all.packets[began].0 - base
        };
        assert!((seconds - (to - skipped)).abs() < 0.2, "{what}: {seconds}");
        // Picture and sound still fit together.
        let sound = (
            read(&file(files[files.len() - 1]), Kind::Sound),
            read(&path, Kind::Sound),
        );
        let first = &sound.1.packets[0];
        let shift = all.packets[began].0 - part.packets[0].0;
        let mut same = sound.0.packets.iter().filter(|p| p.1 == first.1);
        assert!(same.any(|p| (p.0 - first.0 - shift).abs() < 0.03), "{what}");
    }
}

#[test]
fn files_that_begin_in_the_middle() {
    let dir = testkit::folder("mux", "middle");
    let to = dir.join("a.mp4");
    // Both files begin at 0, which stands for the 20th and 21st second of the video.
    let mut order = order(&["h264.mp4", "bare.aac"], &to);
    order.cut = Some(Cut {
        from: 21.5,
        to: 21.9,
        bases: vec![20.0, 21.0],
    });
    order.about.chapters = vec![chapter(0, 21_600, "one"), chapter(21_600, 90_000, "two")];
    let seconds = join(&order, &|| false).unwrap();
    assert!((seconds - 0.4).abs() < 0.2, "{seconds}");
    let (all, part) = (read(&file("bare.aac"), Kind::Sound), read(&to, Kind::Sound));
    let at = all.packets.iter().position(|p| p.1 == part.packets[0].1).unwrap();
    assert!((all.packets[at].0 - 0.5).abs() < 0.05, "{}", all.packets[at].0);
}

#[test]
fn only_the_needed_pieces_of_a_file() {
    let dir = testkit::folder("mux", "pieces");
    // A regular file, whose index is at its end
    let whole = dir.join("whole.mp4");
    let ts = std::fs::read(file("h264-aac.ts")).unwrap();
    std::fs::write(dir.join("long.ts"), ts.repeat(30)).unwrap();
    let long = Order {
        files: vec![dir.join("long.ts")],
        ..order(&[], &whole)
    };
    let seconds = join(&long, &|| false).unwrap();
    assert!(seconds > 55.0, "{seconds}");
    let bytes = std::fs::read(&whole).unwrap();
    let (from, to) = (31.3, 33.8);
    let mut asked = Vec::new();
    let mut read = |at: u64, len: u64| {
        asked.push((at, len));
        Some(bytes[at as usize..(at + len) as usize].to_vec())
    };
    let (pieces, begins) = samples(&bytes[..1000], bytes.len() as u64, from, to, &mut read).unwrap();
    assert!(asked.len() < 5, "{asked:?}");
    let some: Vec<u8> = pieces
        .iter()
        .flat_map(|p| bytes[p.at as usize..(p.at + p.len) as usize].to_vec())
        .collect();
    assert!(some.len() < bytes.len() / 3, "{} of {}", some.len(), bytes.len());
    std::fs::write(dir.join("some"), some).unwrap();
    let cut = |files, pieces, begins, name| {
        let order = Order {
            files,
            pieces,
            cut: Some(Cut {
                from,
                to,
                bases: vec![begins],
            }),
            ..order(&[], &dir.join(name))
        };
        let seconds = join(&order, &|| false).unwrap();
        assert!((seconds - 2.5).abs() < 0.1, "{seconds}");
        std::fs::read(order.to).unwrap()
    };
    let places: Vec<_> = pieces.iter().map(|p| (p.at, p.len)).collect();
    let part = cut(vec![dir.join("some")], vec![Pieces::new(&places)], begins, "part.mp4");
    let same = cut(vec![whole], Vec::new(), 0.0, "same.mp4");
    assert!(part == same, "the same file as from the whole video");
}
