//! Cooperative downloads: other devices load parts of the file.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use qldm_engine::{Download, Helper, Phase, Relay, Request, Route, Source, Standing, Status, Unhelped};
use testkit::{Serve, Server, noise, send_file};

const MB: usize = 1 << 20;

fn folder(name: &str) -> PathBuf {
    testkit::test_folder("helpers", name)
}

/// Serves one file with a limited speed for each connection.
fn server(body: &Arc<Vec<u8>>, rate: usize) -> Server {
    let body = body.clone();
    Server::start(move |asked, out| {
        let how = Serve {
            etag: Some("\"a\""),
            rate,
            ..Default::default()
        };
        send_file(asked, out, &body, how)
    })
}

/// Another device, which loads from its own address
struct Device {
    id: &'static str,
    relay: Relay,
    open: Arc<AtomicUsize>,
    most: usize,
    /// The bytes after which it is gone
    lasts: Arc<AtomicUsize>,
}

impl Device {
    fn new(id: &'static str, url: String) -> Device {
        let source = Source {
            url,
            ..Default::default()
        };
        Device {
            id,
            relay: Relay::open(source, None).unwrap(),
            open: Arc::default(),
            most: usize::MAX,
            lasts: Arc::new(AtomicUsize::new(usize::MAX)),
        }
    }
}

struct Sent {
    body: Box<dyn Read + Send>,
    open: Arc<AtomicUsize>,
    lasts: Arc<AtomicUsize>,
}

impl Read for Sent {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.body.read(buf)?;
        let take = |left: usize| left.checked_sub(n);
        if self.lasts.try_update(SeqCst, SeqCst, take).is_err() {
            self.lasts.store(0, SeqCst);
            return Err(std::io::ErrorKind::ConnectionReset.into());
        }
        Ok(n)
    }
}

impl Drop for Sent {
    fn drop(&mut self) {
        self.open.fetch_sub(1, SeqCst);
    }
}

impl Helper for Device {
    fn id(&self) -> &str {
        self.id
    }

    fn name(&self) -> &str {
        self.id
    }

    fn find(&self) -> Result<u64, Unhelped> {
        Ok(self.relay.size())
    }

    fn fetch(&self, from: u64, to: u64) -> Result<Box<dyn Read + Send>, Unhelped> {
        if self.open.fetch_add(1, SeqCst) >= self.most {
            self.open.fetch_sub(1, SeqCst);
            let why = "busy".into();
            return Err(Unhelped { why, is_full: true });
        }
        let (open, lasts) = (self.open.clone(), self.lasts.clone());
        match self.relay.fetch(from, to) {
            Ok(body) => Ok(Box::new(Sent { body, open, lasts })),
            Err(e) => {
                open.fetch_sub(1, SeqCst);
                Err(e)
            }
        }
    }
}

fn start(main: &Server, name: &str) -> Download {
    Download::start(Request {
        url: main.url("/big.iso"),
        dir: folder(name),
        ..Default::default()
    })
}

fn wait_for(d: &Download, what: &str, ok: impl Fn(&Status) -> bool) {
    let began = Instant::now();
    while !ok(&d.status()) {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}: {:?}", d.status());
        thread::sleep(Duration::from_millis(5));
    }
}

fn finish(d: &Download, body: &[u8]) -> Status {
    let end = d.wait();
    let Phase::Done(file) = &end.phase else {
        panic!("{end:?}")
    };
    assert!(std::fs::read(file).unwrap() == body, "the file is wrong");
    end
}

#[test]
fn devices_share_the_parts_of_a_file() {
    let body = Arc::new(noise(48 * MB, 1));
    let (main, other, third) = (server(&body, MB / 4), server(&body, MB / 4), server(&body, MB / 2));
    let d = start(&main, "share");
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    d.add_helper(Arc::new(Device::new("c", third.url("/big.iso"))));
    let end = finish(&d, &body);
    let helped: Vec<u64> = end.helpers.iter().map(|h| h.done).collect();
    assert!(helped.iter().all(|n| *n > 4 * MB as u64), "{helped:?}");
    assert!(helped[1] > helped[0], "the faster device loads more: {helped:?}");
    for (i, helped) in helped.iter().enumerate() {
        let parts = end.segments.iter().filter(|s| s.helper == Some(i));
        assert_eq!(parts.map(|s| s.done).sum::<u64>(), *helped);
    }
    let mut at = 0;
    for s in &end.segments {
        assert_eq!((s.start, s.done), (at, s.end - s.start));
        at = s.end;
    }
    assert_eq!(at, body.len() as u64);
}

/// Leads every host name to one address.
#[derive(Debug)]
struct Detour(SocketAddr, AtomicUsize);

impl Route for Detour {
    fn resolve(&self, host: &str, _: u16) -> std::io::Result<Vec<SocketAddr>> {
        assert_eq!(host, "files.invalid");
        Ok(vec![self.0])
    }

    fn connect(&self, to: SocketAddr, timeout: Duration) -> std::io::Result<TcpStream> {
        self.1.fetch_add(1, SeqCst);
        TcpStream::connect_timeout(&to, timeout)
    }
}

#[test]
fn a_device_loads_over_another_network() {
    let body = Arc::new(noise(3 * MB, 9));
    let server = server(&body, 64 * MB);
    let port = server
        .url("")
        .rsplit(':')
        .next()
        .unwrap()
        .trim_matches('/')
        .parse()
        .unwrap();
    let way = Arc::new(Detour(([127, 0, 0, 1], port).into(), AtomicUsize::new(0)));
    let source = Source {
        url: "http://files.invalid/big.iso".into(),
        ..Default::default()
    };
    let relay = Relay::open(source, Some(way.clone())).unwrap();
    assert_eq!(relay.size(), body.len() as u64);
    for from in [0, MB, 2 * MB] {
        let mut part = Vec::new();
        relay
            .fetch(from as u64, (from + MB) as u64)
            .unwrap()
            .read_to_end(&mut part)
            .unwrap();
        assert!(part == body[from..from + MB]);
    }
    // The size, and then a connection for each part, because this server closes them
    assert_eq!(way.1.load(SeqCst), 4);
}

#[test]
fn a_device_with_another_file_does_not_help() {
    let body = Arc::new(noise(24 * MB, 2));
    let mut changed = body.as_ref().clone();
    changed[12 * MB] ^= 1;
    let (main, other) = (server(&body, MB), server(&Arc::new(changed), MB));
    let d = start(&main, "other");
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    wait_for(&d, "the rejection", |s| {
        matches!(s.helpers[0].standing, Standing::Bad(_))
    });
    assert_eq!(finish(&d, &body).helpers[0].done, 0);
}

#[test]
fn the_others_continue_when_a_device_leaves() {
    let body = Arc::new(noise(32 * MB, 3));
    let (main, other) = (server(&body, MB / 4), server(&body, MB / 4));
    let d = start(&main, "leaves");
    let device = Device::new("b", other.url("/big.iso"));
    device.lasts.store(4 * MB, SeqCst);
    d.add_helper(Arc::new(device));
    wait_for(&d, "the loss", |s| matches!(s.helpers[0].standing, Standing::Bad(_)));
    let lost = d.status().helpers[0].clone();
    assert!(lost.done > 0 && lost.done <= 4 * MB as u64, "{lost:?}");
    // It comes back.
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    wait_for(&d, "the return", |s| s.helpers[0].done > lost.done);
    d.remove_helper("b");
    wait_for(&d, "the end of the help", |s| s.helpers[0].connections == 0);
    finish(&d, &body);
}

#[test]
fn a_device_with_few_connections_keeps_them() {
    let body = Arc::new(noise(32 * MB, 4));
    let (main, other) = (server(&body, MB / 4), server(&body, MB / 4));
    let d = start(&main, "few");
    let device = Device::new("b", other.url("/big.iso"));
    let open = device.open.clone();
    d.add_helper(Arc::new(Device { most: 2, ..device }));
    wait_for(&d, "both connections", |s| s.helpers[0].done > 2 * MB as u64);
    assert!(open.load(SeqCst) <= 3);
    let end = finish(&d, &body);
    assert_eq!(end.helpers[0].standing, Standing::Good);
}

#[test]
fn helpers_remain_after_a_pause() {
    let body = Arc::new(noise(48 * MB, 5));
    let (main, other) = (server(&body, MB / 4), server(&body, MB / 4));
    let d = start(&main, "pause");
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    wait_for(&d, "the help", |s| s.helpers[0].done > MB as u64);
    d.pause();
    assert_eq!(d.wait().phase, Phase::Paused);
    let done = d.status().helpers[0].done;
    d.resume();
    wait_for(&d, "the help after the pause", |s| s.helpers[0].done > done);
    finish(&d, &body);
}

/// A limit for all connections together
struct Line(Mutex<Instant>, f64);

impl Line {
    fn carry(&self, bytes: usize) {
        let until = {
            let mut at = self.0.lock().unwrap();
            *at = (*at).max(Instant::now()) + Duration::from_secs_f64(bytes as f64 / self.1);
            *at
        };
        thread::sleep(until.saturating_duration_since(Instant::now()));
    }
}

/// The bytes per second of this device and of its helpers
fn speeds(d: &Download, time: Duration) -> (f64, f64) {
    let now = || {
        let s = d.status();
        let helped = s.helpers.iter().map(|h| h.done).sum::<u64>();
        (s.done - helped, helped)
    };
    let (from, began) = (now(), Instant::now());
    thread::sleep(time);
    let (to, secs) = (now(), began.elapsed().as_secs_f64());
    ((to.0 - from.0) as f64 / secs, (to.1 - from.1) as f64 / secs)
}

#[test]
fn a_device_on_the_same_line_does_not_slow_down_this_one() {
    let body = Arc::new(noise(96 * MB, 6));
    let line = Arc::new(Line(Mutex::new(Instant::now()), 4.0 * MB as f64));
    let serve = || {
        let (body, line) = (body.clone(), line.clone());
        Server::start(move |asked, out| {
            let (from, to) = testkit::range(asked, body.len());
            testkit::send_head(out, (from, to), body.len(), "ETag: \"a\"\r\n");
            for chunk in body[from..=to].chunks(16 * 1024) {
                line.carry(chunk.len());
                if out.write_all(chunk).is_err() {
                    return;
                }
            }
        })
    };
    let (main, other) = (serve(), serve());
    let d = start(&main, "line");
    thread::sleep(Duration::from_secs(4));
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    wait_for(&d, "the help", |s| s.helpers[0].connections > 8);
    thread::sleep(Duration::from_secs(8));
    let (own, helped) = speeds(&d, Duration::from_secs(2));
    assert!(own > helped * 1.7, "{own} {helped}");
    assert!(d.status().helpers[0].no_gain);
    d.cancel();
}

#[test]
fn a_device_leaves_the_places_of_the_server_to_this_one() {
    const PLACES: usize = 20;
    let body = Arc::new(noise(56 * MB, 7));
    let open = Arc::new(AtomicUsize::new(0));
    let serve = || {
        let (body, open) = (body.clone(), open.clone());
        Server::start(move |asked, out| {
            if open.fetch_add(1, SeqCst) < PLACES {
                let how = Serve {
                    etag: Some("\"a\""),
                    rate: MB / 4,
                    ..Default::default()
                };
                send_file(asked, out, &body, how);
            } else {
                testkit::send_status(out, 503);
            }
            open.fetch_sub(1, SeqCst);
        })
    };
    let (main, other) = (serve(), serve());
    // The helper comes first, and takes its places before this device has all of its own.
    let d = Download::start(Request {
        url: main.url("/big.iso"),
        dir: folder("places"),
        connections: 12,
        ..Default::default()
    });
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    wait_for(&d, "the help", |s| s.helpers[0].connections > 0);
    let own = |s: &Status| s.segments.iter().filter(|s| s.active && s.helper.is_none()).count();
    let mut least = usize::MAX;
    while d.status().done < 40 * MB as u64 {
        // A connection that was refused tries again after a second.
        let most = (0..25).map(|_| {
            thread::sleep(Duration::from_millis(100));
            own(&d.status())
        });
        least = least.min(most.max().unwrap());
    }
    assert!(least >= 10, "{least}");
    finish(&d, &body);
}

/// A connection that is lost while it is checked
struct Lost(Device);

impl Helper for Lost {
    fn id(&self) -> &str {
        self.0.id()
    }

    fn name(&self) -> &str {
        self.0.name()
    }

    fn find(&self) -> Result<u64, Unhelped> {
        std::thread::sleep(Duration::from_secs(1));
        Err(Unhelped {
            why: "lost".into(),
            is_full: false,
        })
    }

    fn fetch(&self, from: u64, to: u64) -> Result<Box<dyn Read + Send>, Unhelped> {
        self.0.fetch(from, to)
    }
}

#[test]
fn a_lost_connection_does_not_count_against_the_next_one() {
    let body = Arc::new(noise(32 * MB, 4));
    let (main, other) = (server(&body, MB / 4), server(&body, MB / 4));
    let d = start(&main, "next");
    d.add_helper(Arc::new(Lost(Device::new("b", other.url("/big.iso")))));
    std::thread::sleep(Duration::from_millis(500));
    d.add_helper(Arc::new(Device::new("b", other.url("/big.iso"))));
    wait_for(&d, "the help", |s| {
        assert!(!matches!(s.helpers[0].standing, Standing::Bad(_)), "{:?}", s.helpers);
        s.helpers[0].done > 0
    });
    finish(&d, &body);
}
