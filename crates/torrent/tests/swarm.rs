use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qldm_engine::{Ledger, Phase, part_of};
use qldm_torrent::veil::{self, Cipher, Secret};
use qldm_torrent::{Count, Info, Job, Network, Options, Order, Proxy, Share, Torrents, adapters};
use testkit::{Folder, MB, folder, noise, torrent};

const KEEP: Share = Share { on: true, ratio: 0. };
const NOT: Share = Share { on: false, ratio: 1. };

fn local(peers: Vec<SocketAddr>) -> Options {
    Options {
        listen: Some("127.0.0.1:0".parse().unwrap()),
        search: false,
        peers,
        linger: Duration::ZERO,
        ..Default::default()
    }
}

fn order(info: &Info, dir: &Path) -> Order {
    Order {
        link: format!("magnet:?xt=urn:btih:{}", info.hash),
        chosen: None,
        dir: dir.to_path_buf(),
        name: None,
        ledger: None,
        share: NOT,
        given: 0,
        only_look: false,
    }
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Giver {
    torrents: Arc<Torrents>,
    job: Job,
    address: SocketAddr,
    info: Info,
}

impl Giver {
    fn new(dir: &Path, bytes: &[u8], files: &[(&[&str], &[u8])]) -> Giver {
        let torrents = Torrents::new(&dir.join("giver"), local(vec![]));
        let info = torrents.remember(bytes).unwrap();
        let root = dir.join("given");
        for (entry, (_, content)) in info.files.iter().zip(files) {
            let file = if info.single {
                root.clone()
            } else {
                root.join(&entry.path)
            };
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, content).unwrap();
        }
        let job = Job::finished(
            &root,
            Order {
                share: KEEP,
                ..order(&info, dir)
            },
            &torrents,
        )
        .unwrap();
        job.share(KEEP);
        until("the giver", || torrents.address().is_some());
        Giver {
            address: torrents.address().unwrap(),
            torrents,
            job,
            info,
        }
    }

    fn limit(&self, rate: usize) {
        self.torrents.set_limits(0, rate as u32);
    }
}

fn watched(giver: SocketAddr) -> (SocketAddr, Arc<Mutex<(usize, usize)>>) {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let (address, counts) = (door.local_addr().unwrap(), Arc::new(Mutex::new((0, 0))));
    let told = counts.clone();
    std::thread::spawn(move || {
        for caller in door.incoming() {
            let (told, caller) = (told.clone(), caller.unwrap());
            std::thread::spawn(move || behind(caller, giver, &told).ok());
        }
    });
    (address, counts)
}

fn behind(mut caller: TcpStream, giver: SocketAddr, told: &Mutex<(usize, usize)>) -> io::Result<()> {
    let mut first = [0; 96];
    caller.read_exact(&mut first[..20])?;
    if first[..20] == *veil::GREETING {
        told.lock().unwrap().0 += 1;
        return Ok(());
    }
    caller.read_exact(&mut first[20..])?;
    let secret = Secret::make();
    let shared = secret.shared(&first);
    caller.write_all(&[&secret.public()[..], &[7; 123]].concat())?;
    let mark = veil::hash(&[b"req1", &shared]);
    let mut heard = Vec::new();
    while !heard.ends_with(&mark) {
        let mut one = [0];
        caller.read_exact(&mut one)?;
        heard.push(one[0]);
        assert!(heard.len() <= 512 + 20, "it does not say what it should");
    }
    let mut which = [0; 20];
    caller.read_exact(&mut which)?;
    let torrent = TORRENT.lock().unwrap().clone();
    let mask = veil::hash(&[b"req3", &shared]);
    let said: Vec<u8> = which.iter().zip(mask).map(|(a, b)| a ^ b).collect();
    assert_eq!(said, veil::hash(&[b"req2", &torrent]));

    let mut back = Cipher::new(b"keyA", &shared, &torrent);
    let mut out = Cipher::new(b"keyB", &shared, &torrent);
    let mut offer = [0; 14];
    caller.read_exact(&mut offer)?;
    back.apply(&mut offer);
    assert_eq!(offer, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0]);
    let mut length = [0; 2];
    caller.read_exact(&mut length)?;
    back.apply(&mut length);
    let mut opening = vec![0; u16::from_be_bytes(length).into()];
    caller.read_exact(&mut opening)?;
    back.apply(&mut opening);
    assert!(opening.starts_with(veil::GREETING));
    let mut answer = [&[0; 8][..], &[0, 0, 0, 2], &[0, 9], &[0; 9]].concat();
    out.apply(&mut answer);
    caller.write_all(&answer)?;
    told.lock().unwrap().1 += 1;

    let mut there = TcpStream::connect(giver)?;
    there.write_all(&opening)?;
    let (mut from, mut to) = (there.try_clone()?, caller.try_clone()?);
    std::thread::spawn(move || carry(&mut from, &mut to, out).ok());
    carry(&mut caller, &mut there, back)
}

fn carry(from: &mut TcpStream, to: &mut TcpStream, mut cipher: Cipher) -> io::Result<()> {
    let mut some = [0; 5000];
    loop {
        let n = from.read(&mut some)?;
        if n == 0 {
            return to.shutdown(std::net::Shutdown::Both);
        }
        cipher.apply(&mut some[..n]);
        to.write_all(&some[..n])?;
    }
}

static TORRENT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn taker(dir: &Path, giver: &Giver, bytes: Option<&[u8]>) -> (Arc<Torrents>, PathBuf) {
    let torrents = Torrents::new(&dir.join("taker"), local(vec![giver.address]));
    if let Some(bytes) = bytes {
        torrents.remember(bytes).unwrap();
    }
    (torrents, dir.join("taken"))
}

#[derive(Default)]
struct Told(Mutex<Vec<String>>);

impl Ledger for Told {
    fn placed(&self, target: &Path) -> io::Result<()> {
        assert!(part_of(target).exists());
        self.0
            .lock()
            .unwrap()
            .push(format!("placed {}", target.file_name().unwrap().display()));
        Ok(())
    }
    fn finished(&self, file: &Path, size: u64) -> io::Result<()> {
        assert!(file.exists());
        self.0
            .lock()
            .unwrap()
            .push(format!("finished {} {size}", file.file_name().unwrap().display()));
        Ok(())
    }
}

#[track_caller]
fn done(job: &Job) -> PathBuf {
    match job.wait().phase {
        Phase::Done(p) => p,
        other => panic!("not finished: {other:?}"),
    }
}

fn all(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.push((name, std::fs::read(path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn everything_arrives_and_nothing_outside_the_folder() {
    let dir = folder("swarm", "all");
    let (a, b, c) = (noise(700_000, 1), noise(90_001, 2), noise(5, 3));
    let files: &[(&[&str], &[u8])] = &[
        (&["...", "NUL", "evil.txt"], &a),
        (&["C:evil.txt"], &b),
        (&["sub", "Same.txt"], &c),
        (&["sub", "same.TXT"], &c),
        (&["empty"], b""),
        (&["sub", "file.txt:stream"], &b),
    ];
    let bytes = torrent("My: files", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    let (torrents, to) = taker(&dir, &giver, Some(&bytes));
    std::fs::create_dir_all(to.join("My_ files")).unwrap();
    let told = Arc::new(Told::default());
    let ledger: Arc<dyn Ledger> = told.clone();
    let job = Job::paused(
        Order {
            ledger: Some(ledger),
            ..order(&giver.info, &to)
        },
        &torrents,
    )
    .unwrap();
    job.resume();
    let root = done(&job);
    assert_eq!(root, to.join("My_ files (2)"));
    let expected = [
        ("download/_NUL/evil.txt", 0),
        ("C_evil.txt", 1),
        ("empty", 4),
        ("sub/Same.txt", 2),
        ("sub/file.txt_stream", 5),
        ("sub/same (2).TXT", 3),
    ];
    let got = all(&root);
    for (name, i) in expected {
        let content = got.iter().find(|(n, _)| n == name).map(|(_, c)| c);
        assert!(
            content.is_some_and(|c| c == files[i].1),
            "{name} of {:?}",
            got.iter().map(|g| &g.0).collect::<Vec<_>>()
        );
    }
    assert_eq!(got.len(), files.len());
    assert_eq!(std::fs::read_dir(&to).unwrap().count(), 2, "nothing beside it");
    let size = files.iter().map(|f| f.1.len()).sum::<usize>();
    assert_eq!(
        *told.0.lock().unwrap(),
        [
            "placed My_ files (2)".to_string(),
            format!("finished My_ files (2) {size}")
        ]
    );
    if cfg!(windows) {
        let mark = std::fs::read_to_string(root.join("C_evil.txt:Zone.Identifier")).unwrap();
        assert!(mark.contains("ZoneId=3"), "{mark}");
    }
    let s = job.status();
    assert_eq!((s.done, s.total, s.sharing), (size as u64, Some(size as u64), false));
    let worse = torrent("x", &[(&["..", "evil.txt"], &a)], 65536);
    assert!(torrents.remember(&worse).is_err());
    until("the end of the connections", || !torrents.is_running());
}

#[test]
fn only_what_was_chosen_appears() {
    let dir = folder("swarm", "chosen");
    let (a, b, c) = (noise(100_000, 1), noise(200_000, 2), noise(100_000, 3));
    let files: &[(&[&str], &[u8])] = &[(&["a"], &a), (&["x", "b"], &b), (&["y", "c"], &c)];
    let bytes = torrent("some", files, 32768);
    let giver = Giver::new(&dir, &bytes, files);
    let (torrents, to) = taker(&dir, &giver, Some(&bytes));
    let chosen = Order {
        chosen: Some(vec![1]),
        share: KEEP,
        ..order(&giver.info, &to)
    };
    let job = Job::paused(chosen.clone(), &torrents).unwrap();
    job.resume();
    let root = done(&job);
    assert_eq!(all(&root), [("x/b".to_string(), b.clone())]);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "no folder for the others");
    let s = job.status();
    assert_eq!((s.done, s.total, s.sharing), (200_000, Some(200_000), true));
    let rest = |t: &str| dir.join("taker").join(format!("{}.{t}", giver.info.hash));
    assert_eq!(std::fs::read_dir(rest("rest")).unwrap().count(), 2);

    until("the second", || job.status().sharing && torrents.address().is_some());
    let third = Torrents::new(&dir.join("third"), local(vec![torrents.address().unwrap()]));
    third.remember(&bytes).unwrap();
    let again = Job::paused(
        Order {
            dir: dir.join("third-taken"),
            share: NOT,
            ..chosen
        },
        &third,
    )
    .unwrap();
    again.resume();
    assert_eq!(all(&done(&again)), [("x/b".to_string(), b)]);
    until("what was given", || job.status().given >= 200_000);
    job.share(NOT);
    job.wait_until_idle();
    assert!(!job.status().sharing);
    torrents.forget(&giver.info.hash);
    assert!(!rest("rest").exists() && !rest("torrent").exists() && !rest("pieces").exists() && !rest("name").exists());

    let none = Order {
        chosen: Some(vec![7]),
        ..order(&giver.info, &to)
    };
    torrents.remember(&bytes).unwrap();
    let none = Job::paused(none, &torrents).unwrap();
    none.resume();
    assert!(matches!(none.wait().phase, Phase::Failed(why) if why.contains("no files selected")));
}

#[test]
fn a_link_is_enough() {
    let dir = folder("swarm", "link");
    let body = noise(MB, 7);
    let files: &[(&[&str], &[u8])] = &[(&[], &body)];
    let bytes = torrent("one.bin", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    let (torrents, to) = taker(&dir, &giver, None);
    let link = format!("magnet:?xt=urn:btih:{}&dn=something", giver.info.hash);
    let info = torrents.look(&link, &|| false).unwrap().unwrap();
    assert_eq!(
        (info.name.as_str(), info.size(), info.single),
        ("one.bin", MB as u64, true)
    );
    torrents.forget(&info.hash);
    let look = Job::paused(
        Order {
            only_look: true,
            ..order(&info, &to)
        },
        &torrents,
    )
    .unwrap();
    look.resume();
    assert_eq!(look.wait().phase, Phase::Paused);
    assert!(look.info().is_some() && look.target().is_none() && !to.exists());
    torrents.forget(&info.hash);
    let job = Job::paused(order(&info, &to), &torrents).unwrap();
    job.resume();
    let file = done(&job);
    assert_eq!(file, to.join("one.bin"));
    assert!(std::fs::read(file).unwrap() == body);
    assert_eq!(std::fs::read_dir(&to).unwrap().count(), 1);

    let unknown = format!("magnet:?xt=urn:btih:{}", "ab".repeat(20));
    let began = Instant::now();
    let stop = || began.elapsed() > Duration::from_millis(300);
    assert!(!matches!(torrents.look(&unknown, &stop), Ok(Some(_))));
}

/// Answers scrape requests over UDP. The first request gets no answer, as if it was lost.
fn udp_tracker(hash: [u8; 20]) -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut lost = false;
        let mut b = [0; 100];
        while let Ok((n, from)) = socket.recv_from(&mut b) {
            if !std::mem::replace(&mut lost, true) {
                continue;
            }
            let number = &b[12..16];
            let answer = match (n, &b[8..12]) {
                (16, [0, 0, 0, 0]) if b[..8] == 0x0417_2710_1980u64.to_be_bytes() => {
                    [&[0; 4], number, b"connects"].concat()
                }
                (36, [0, 0, 0, 2]) if b[..8] == *b"connects" && b[16..36] == hash => {
                    [&[0, 0, 0, 2], number, &[0, 0, 1, 0], &[0, 0, 0, 9], &[0, 0, 0, 7]].concat()
                }
                _ => [&[0, 0, 0, 3], number, b"wrong".as_slice()].concat(),
            };
            socket.send_to(&answer, from).unwrap();
        }
    });
    address
}

fn http_tracker(hash: [u8; 20]) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let asked = request(&mut stream);
            assert!(asked.starts_with("GET /key/scrape?info_hash=%"), "{asked}");
            let body = [b"d5:filesd20:".as_slice(), &hash, b"d8:completei5e10:incompletei2eeee"].concat();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(&[head.as_bytes(), &body].concat()).unwrap();
            testkit::close(stream);
        }
    });
    address
}

#[test]
fn peers_and_trackers_are_reported() {
    let dir = folder("swarm", "report");
    let body = noise(4 * MB, 9);
    let files: &[(&[&str], &[u8])] = &[(&[], &body)];
    let bytes = torrent("one.bin", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    giver.limit(700_000);
    let hash = std::array::from_fn(|i| u8::from_str_radix(&giver.info.hash[2 * i..2 * i + 2], 16).unwrap());
    let (udp, http) = (udp_tracker(hash), http_tracker(hash));
    let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let (torrents, to) = taker(&dir, &giver, Some(&bytes));
    let mut order = order(&giver.info, &to);
    let trackers = [
        format!("udp://{udp}/announce"),
        format!("http://{http}/key/announce"),
        format!("http://{nobody}/announce"),
        format!("http://{http}/else"),
    ];
    for t in &trackers {
        order.link += &format!("&tr={}", t.replace(':', "%3A").replace('/', "%2F"));
    }
    let job = Job::paused(order, &torrents).unwrap();
    let before = job.swarm();
    assert_eq!((before.peers.len(), before.trackers.len()), (0, 4));
    assert!(
        before.trackers.iter().all(|t| t.answer.is_none()),
        "nobody is asked yet"
    );

    job.resume();
    until("a seeder", || job.swarm().seeders == 1);
    until("its speed", || {
        std::thread::sleep(Duration::from_millis(300));
        job.swarm().peers.first().is_some_and(|p| p.down > 0)
    });
    until("the count in the status", || job.status().seeders == 1);
    let swarm = job.swarm();
    assert_eq!(swarm.peers.len(), 1);
    let peer = &swarm.peers[0];
    assert!(peer.address == giver.address.to_string() && peer.received > 0 && peer.client.is_some());
    until("all answers", || {
        job.swarm().trackers.iter().all(|t| t.answer.is_some())
    });
    let count = |seeders, leechers| Ok(Count { seeders, leechers });
    let answers: Vec<_> = job
        .swarm()
        .trackers
        .into_iter()
        .map(|t| (t.name, t.answer.unwrap()))
        .collect();
    assert_eq!(
        answers,
        [
            (format!("udp://{udp}"), count(256, 7)),
            (format!("http://{http}"), count(5, 2)),
            (format!("http://{nobody}"), Err("no response".into())),
            (format!("http://{http}"), Err("does not provide statistics".into())),
        ]
    );
    giver.limit(0);
    done(&job);
    let after = job.swarm();
    assert!(after.peers.is_empty() && after.seeders == 0 && after.trackers.len() == 4);
}

/// A SOCKS5 proxy with the user `me` and the password `secret`. The name `tracker.test` leads to `tracker`.
fn socks(tracker: SocketAddr) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let (address, asked) = (door.local_addr().unwrap(), Arc::new(Mutex::new(Vec::new())));
    let told = asked.clone();
    std::thread::spawn(move || {
        for caller in door.incoming().flatten() {
            let told = told.clone();
            std::thread::spawn(move || through(caller, tracker, &told).ok());
        }
    });
    (address, asked)
}

fn read(mut from: &TcpStream, n: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0; n];
    from.read_exact(&mut b)?;
    Ok(b)
}

fn through(mut caller: TcpStream, tracker: SocketAddr, told: &Mutex<Vec<String>>) -> io::Result<()> {
    let methods = read(&caller, 2)?[1];
    assert!(read(&caller, methods.into())?.contains(&2), "a password is needed");
    (&caller).write_all(&[5, 2])?;
    let length = read(&caller, 2)?[1];
    let user = read(&caller, length.into())?;
    let length = read(&caller, 1)?[0];
    let password = read(&caller, length.into())?;
    let is_right = (user.as_slice(), password.as_slice()) == (b"me", b"secret");
    (&caller).write_all(&[1, u8::from(!is_right)])?;
    if !is_right {
        told.lock().unwrap().push("rejected".into());
        return Ok(());
    }
    let to = match read(&caller, 4)?[3] {
        1 => {
            let b = read(&caller, 6)?;
            SocketAddr::from(([b[0], b[1], b[2], b[3]], u16::from_be_bytes([b[4], b[5]])))
        }
        3 => {
            let length = read(&caller, 1)?[0];
            let name = read(&caller, length.into())?;
            read(&caller, 2)?;
            assert_eq!(name, b"tracker.test");
            told.lock().unwrap().push("tracker.test".into());
            tracker
        }
        other => panic!("address type {other}"),
    };
    told.lock().unwrap().push(to.to_string());
    let there = TcpStream::connect(to)?;
    (&caller).write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let (mut from, mut back) = (there.try_clone()?, caller.try_clone()?);
    std::thread::spawn(move || {
        let _ = io::copy(&mut from, &mut back);
        let _ = back.shutdown(std::net::Shutdown::Both);
    });
    io::copy(&mut caller, &mut &there)?;
    there.shutdown(std::net::Shutdown::Both)
}

/// The head of an HTTP request, which may arrive in several parts.
fn request(stream: &mut TcpStream) -> String {
    let (mut all, mut b) = (Vec::new(), [0; 4000]);
    while !all.ends_with(b"\r\n\r\n") {
        match stream.read(&mut b) {
            Ok(n) if n > 0 => all.extend(&b[..n]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// Answers every announcement with the address of `peer`.
fn announcing(peer: SocketAddr) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let SocketAddr::V4(peer) = peer else { unreachable!() };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let asked = request(&mut stream);
            assert!(asked.is_empty() || asked.starts_with("GET /announce?"), "{asked}");
            let body = [
                b"d8:intervali60e5:peers6:".as_slice(),
                &peer.ip().octets(),
                &peer.port().to_be_bytes(),
                b"e",
            ]
            .concat();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&[head.as_bytes(), &body].concat());
            testkit::close(stream);
        }
    });
    address
}

#[test]
fn everything_goes_through_the_proxy() {
    let dir = folder("swarm", "proxy");
    let body = noise(3 * MB, 21);
    let files: &[(&[&str], &[u8])] = &[(&[], &body)];
    let bytes = torrent("one.bin", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    let (proxy, asked) = socks(announcing(giver.address));
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_nonblocking(true).unwrap();
    let network = |password: &str| Network {
        adapter: None,
        vpn: false,
        proxy: Some(Proxy {
            address: proxy.to_string(),
            user: "me".into(),
            password: password.into(),
        }),
    };
    // The peer is known only to the tracker, and the name of the tracker only to the proxy.
    let options = |password| Options {
        network: network(password),
        search: true,
        ..local(vec![])
    };
    let torrents = Torrents::new(&dir.join("taker"), options("wrong"));
    let mut order = order(&giver.info, &dir.join("taken"));
    order.link += "&tr=http%3A%2F%2Ftracker.test%2Fannounce";
    order.link += &format!("&tr=udp%3A%2F%2F{}%2Fannounce", udp.local_addr().unwrap());
    let job = Job::paused(order, &torrents).unwrap();
    job.resume();
    let why = format!("the proxy {proxy} rejected the user name or password");
    assert_eq!(job.wait().phase, Phase::Failed(why));
    assert_eq!(*asked.lock().unwrap(), ["rejected"]);

    torrents.set_options(options("secret"));
    job.resume();
    assert!(std::fs::read(done(&job)).unwrap() == body);
    let asked = asked.lock().unwrap();
    assert!(asked.contains(&"tracker.test".into()) && asked.contains(&giver.address.to_string()));
    let e = udp.recv(&mut [0; 100]).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::WouldBlock, "UDP trackers are not asked");
}

#[test]
fn only_the_selected_adapter_is_used() {
    let dir = folder("swarm", "adapter");
    let body = noise(3 * MB, 22);
    let files: &[(&[&str], &[u8])] = &[(&[], &body)];
    let bytes = torrent("one.bin", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let (address, arrived) = (door.local_addr().unwrap(), Arc::new(Mutex::new(0)));
    let (told, to) = (arrived.clone(), giver.address);
    std::thread::spawn(move || {
        for caller in door.incoming().flatten() {
            *told.lock().unwrap() += 1;
            let there = TcpStream::connect(to).unwrap();
            let (mut a, mut b) = (caller.try_clone().unwrap(), there.try_clone().unwrap());
            std::thread::spawn(move || io::copy(&mut a, &mut b));
            std::thread::spawn(move || io::copy(&mut &there, &mut &caller));
        }
    });
    let options = |adapter: Option<&str>| Options {
        network: Network {
            adapter: adapter.map(Into::into),
            ..Default::default()
        },
        ..local(vec![address])
    };
    let torrents = Torrents::new(&dir.join("taker"), options(Some("no such adapter")));
    torrents.remember(&bytes).unwrap();
    let job = Job::paused(order(&giver.info, &dir.join("taken")), &torrents).unwrap();
    job.resume();
    let status = job.wait();
    let why = "the network adapter \"no such adapter\" is not connected";
    assert_eq!(status.phase, Phase::Failed(why.into()));
    assert!(status.may_pass && !torrents.is_running());

    // The giver is on the loopback interface, which no other adapter leads to.
    if let Some(adapter) = adapters().first() {
        torrents.set_options(options(Some(&adapter.name)));
        job.resume();
        until("a session", || torrents.is_running());
        assert!(
            torrents.address().is_none(),
            "a local port is not opened to the network"
        );
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!((job.phase(), *arrived.lock().unwrap()), (Phase::Running, 0));
        torrents.set_options(options(None));
    } else {
        println!("no adapter is connected");
        torrents.set_options(options(None));
        job.resume();
    }
    assert!(std::fs::read(done(&job)).unwrap() == body);
    assert!(*arrived.lock().unwrap() > 0);
}

#[test]
fn a_network_that_cuts_torrents_does_not_recognise_them() {
    let dir = folder("swarm", "watched");
    let body = noise(5 * MB, 8);
    let files: &[(&[&str], &[u8])] = &[(&[], &body)];
    let bytes = torrent("one.bin", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    let hash = &giver.info.hash;
    *TORRENT.lock().unwrap() = (0..20)
        .map(|i| u8::from_str_radix(&hash[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let (address, counts) = watched(giver.address);

    let open = Options {
        veil: false,
        ..local(vec![address])
    };
    let torrents = Torrents::new(&dir.join("open"), open);
    let job = Job::paused(order(&giver.info, &dir.join("taken")), &torrents).unwrap();
    job.resume();
    until("a try", || counts.lock().unwrap().0 > 0);
    assert!(job.info().is_none());
    job.pause();
    job.wait();
    assert_eq!(counts.lock().unwrap().1, 0);

    let torrents = Torrents::new(&dir.join("veiled"), local(vec![address]));
    let job = Job::paused(order(&giver.info, &dir.join("taken")), &torrents).unwrap();
    counts.lock().unwrap().0 = 0;
    job.resume();
    assert!(std::fs::read(done(&job)).unwrap() == body);
    let (cut, through) = *counts.lock().unwrap();
    assert!(cut == 0 && through > 0, "{cut} cut, {through} through");
}

#[test]
fn a_pause_costs_nothing_and_a_new_start_neither() {
    let dir = folder("swarm", "pause");
    let body = noise(6 * MB, 9);
    let files: &[(&[&str], &[u8])] = &[(&["f"], &body)];
    let bytes = torrent("paused", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    giver.limit(2 * MB);
    let (torrents, to) = taker(&dir, &giver, Some(&bytes));
    let job = Job::paused(order(&giver.info, &to), &torrents).unwrap();
    job.resume();
    until("some of it", || job.status().done > MB as u64);
    job.pause();
    let s = job.wait();
    assert_eq!(s.phase, Phase::Paused);
    assert!(to.join("paused.qlpart").is_dir() && !to.join("paused").exists());
    assert_eq!(s.segments.iter().map(|s| s.done).sum::<u64>(), s.done);
    drop(job);
    until("the end of the connections", || !torrents.is_running());

    let torrents = Torrents::new(&dir.join("taker"), local(vec![giver.address]));
    let job = Job::restore(&to.join("paused"), order(&giver.info, &to), &torrents).unwrap();
    assert_eq!((job.phase(), job.status().done), (Phase::Paused, s.done));
    giver.limit(0);
    job.resume();
    assert!(all(&done(&job)) == [("f".to_string(), body)]);
    let given = giver.job.status().given;
    assert!(given < 7 * MB as u64, "{given} bytes were sent for {}", 6 * MB);
}

#[test]
fn what_is_cancelled_leaves_nothing_but_what_was_there() {
    let dir = folder("swarm", "cancel");
    let body = noise(4 * MB, 11);
    let files: &[(&[&str], &[u8])] = &[(&["deep", "er", "f"], &body), (&["g"], b"g")];
    let bytes = torrent("gone", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    giver.limit(MB);
    let (torrents, to) = taker(&dir, &giver, Some(&bytes));
    for paused in [true, false] {
        torrents.remember(&bytes).unwrap();
        let job = Job::paused(order(&giver.info, &to), &torrents).unwrap();
        job.resume();
        until("some of it", || job.status().done > 65536);
        let mine = to.join("gone.qlpart/mine.txt");
        if paused {
            job.pause();
            job.wait();
            std::fs::write(&mine, "mine").unwrap();
        }
        job.cancel();
        assert_eq!(job.wait().phase, Phase::Cancelled);
        if paused {
            assert_eq!(all(&to), [("gone.qlpart/mine.txt".to_string(), b"mine".to_vec())]);
            assert_eq!(std::fs::read_dir(mine.parent().unwrap()).unwrap().count(), 1);
            std::fs::remove_dir_all(mine.parent().unwrap()).unwrap();
        } else {
            assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0);
        }
        let kept = std::fs::read_dir(dir.join("taker")).unwrap().flatten();
        assert!(kept.into_iter().all(|e| e.file_name() == "session"));
    }
}

#[test]
fn somebody_who_greets_wrongly_does_not_keep_others_waiting() {
    let dir = folder("swarm", "greeting");
    let body = noise(MB, 21);
    let files: [(&[&str], &[u8]); 1] = [(&[], &body)];
    let giver = Giver::new(&dir, &torrent("f", &files, 1 << 18), &files);
    until("it to be checked", || giver.job.status().sharing);
    let hash: Vec<u8> = (0..20)
        .map(|i| u8::from_str_radix(&giver.info.hash[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let greeting = [&veil::GREETING[..], &[0; 8], &hash, &[7; 20]].concat();
    for _ in 0..3 {
        let mut wrong = TcpStream::connect(giver.address).unwrap();
        let mut right = TcpStream::connect(giver.address).unwrap();
        right.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        wrong.write_all(&[1; 100]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        right.write_all(&greeting).unwrap();
        let mut answer = [0; 68];
        right.read_exact(&mut answer).expect("an answer");
        assert!(answer[..20] == *veil::GREETING && answer[28..48] == *hash);
    }
}

#[test]
fn giving_back_ends_when_it_is_enough_and_harms_no_file() {
    let dir = folder("swarm", "share");
    let body = noise(MB, 13);
    let files: &[(&[&str], &[u8])] = &[(&["f"], &body)];
    let bytes = torrent("shared", files, 65536);
    let giver = Giver::new(&dir, &bytes, files);
    let (torrents, to) = taker(&dir, &giver, Some(&bytes));
    let once = Order {
        share: Share { on: true, ratio: 1. },
        ..order(&giver.info, &to)
    };
    let job = Job::paused(once.clone(), &torrents).unwrap();
    job.resume();
    let root = done(&job);
    assert!(job.status().sharing);
    until("the second", || torrents.address().is_some());
    let third = Torrents::new(&dir.join("third"), local(vec![torrents.address().unwrap()]));
    third.remember(&bytes).unwrap();
    let again = Job::paused(
        Order {
            dir: dir.join("third-taken"),
            share: NOT,
            ..once.clone()
        },
        &third,
    )
    .unwrap();
    again.resume();
    done(&again);
    until("the end of giving", || !job.status().sharing);
    let s = job.status();
    assert!(!s.sharing && s.given >= MB as u64, "{s:?}");

    std::fs::write(root.join("f"), noise(MB, 14)).unwrap();
    let changed = Job::finished(
        &root,
        Order {
            share: KEEP,
            ..once.clone()
        },
        &torrents,
    )
    .unwrap();
    changed.share(KEEP);
    until("the end of giving a changed file", || !changed.status().sharing);
    assert!(std::fs::read(root.join("f")).unwrap() == noise(MB, 14));
    std::fs::remove_dir_all(&root).unwrap();
    let gone = Job::finished(&root, Order { share: KEEP, ..once }, &torrents).unwrap();
    gone.share(KEEP);
    until("the end of giving what is gone", || !gone.status().sharing);
    assert!(!root.exists());
}

fn crash_files(body: &[u8]) -> [(&'static [&'static str], &[u8]); 3] {
    let (a, b) = body.split_at(MB);
    [(&["a"], a), (&["sub", "b"], b), (&["not wanted"], b"no")]
}

#[test]
#[ignore = "is run by the test below"]
fn child() {
    let Ok(dir) = std::env::var("SWARM_DIR") else { return };
    let dir = PathBuf::from(dir);
    let bytes = std::fs::read(dir.join("t.torrent")).unwrap();
    let peer = std::fs::read_to_string(dir.join("peer")).unwrap().parse().unwrap();
    let torrents = Torrents::new(&dir.join("taker"), local(vec![peer]));
    let info = torrents.remember(&bytes).unwrap();
    let book = Arc::new(Book(dir.join("book")));
    let ledger: Arc<dyn Ledger> = book.clone();
    let to = dir.join("taken");
    let order = Order {
        ledger: Some(ledger),
        chosen: Some(vec![0, 1]),
        ..order(&info, &to)
    };
    let job = match book.read() {
        Some(("placed", target)) => Job::restore(&target, order, &torrents).unwrap(),
        Some(_) => return,
        None => Job::paused(order, &torrents).unwrap(),
    };
    println!("had {}", job.status().done);
    job.resume();
    if let Phase::Failed(why) = job.wait().phase {
        panic!("{why}");
    }
    torrents.stop();
}

struct Book(PathBuf);

impl Book {
    fn write(&self, what: &str, path: &Path) -> io::Result<()> {
        qldm_engine::write_whole(&self.0, format!("{what}\n{}", path.display()).as_bytes())
    }
    fn read(&self) -> Option<(&'static str, PathBuf)> {
        let text = std::fs::read_to_string(&self.0).ok()?;
        let (what, path) = text.split_once('\n')?;
        Some((if what == "placed" { "placed" } else { "finished" }, path.into()))
    }
}

impl Ledger for Book {
    fn placed(&self, target: &Path) -> io::Result<()> {
        self.write("placed", target)
    }
    fn finished(&self, file: &Path, _: u64) -> io::Result<()> {
        self.write("finished", file)
    }
}

fn run_child(dir: &Folder, fault: Option<&str>) -> u64 {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["child", "--exact", "--ignored", "--nocapture"])
        .env("SWARM_DIR", &**dir);
    if let Some(fault) = fault {
        command.env("QLDM_FAULT", fault);
    }
    let out = command.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let expected = if fault.is_some() { 99 } else { 0 };
    assert_eq!(out.status.code(), Some(expected), "{fault:?}: {text}");
    let had = text
        .lines()
        .find_map(|l| l.split_once("had ").map(|(_, n)| n.trim().parse().unwrap()));
    had.unwrap_or(0)
}

#[test]
fn it_goes_on_from_every_point_a_crash_can_come() {
    let points = [
        "torrent-claimed",
        "torrent-placed",
        "torrent-started",
        "torrent-saved",
        "torrent-named",
        "torrent-renamed",
        "torrent-told",
    ];
    let body = noise(5 * MB, 17);
    let one = |point: &str, power: bool| {
        let dir = folder("swarm", &format!("crash-{point}-{power}"));
        let files = crash_files(&body);
        let bytes = torrent("crash", &files, 65536);
        std::fs::write(dir.join("t.torrent"), &bytes).unwrap();
        let giver = Giver::new(&dir, &bytes, &files);
        std::fs::write(dir.join("peer"), giver.address.to_string()).unwrap();
        if point == "torrent-saved" {
            giver.limit(MB / 4);
        }
        run_child(&dir, Some(&format!("{point}:1{}", if power { ":power" } else { "" })));
        giver.limit(0);
        let had = run_child(&dir, None);
        let (what, root) = Book(dir.join("book")).read().unwrap();
        let claimed = point == "torrent-claimed";
        let name = if claimed { "crash (2)" } else { "crash" };
        assert_eq!(
            (what, root.file_name().unwrap().to_str()),
            ("finished", Some(name)),
            "{point}"
        );
        let got = all(&root);
        assert!(
            got.len() == 2 && got[0].1 == body[..MB] && got[1].1 == body[MB..],
            "{point} {power}"
        );
        let beside = std::fs::read_dir(root.parent().unwrap()).unwrap().count();
        assert_eq!(beside, 1 + usize::from(claimed), "{point}");
        if point == "torrent-saved" {
            assert!(had > MB as u64, "only {had} bytes were kept");
        }
        if power {
            let given = giver.job.status().given;
            assert!(given < 7 * MB as u64, "{point}: {given} bytes were sent");
        }
    };
    std::thread::scope(|s| {
        for point in points {
            s.spawn(move || one(point, false));
        }
        for point in ["torrent-saved", "torrent-named"] {
            s.spawn(move || one(point, true));
        }
    });
}
