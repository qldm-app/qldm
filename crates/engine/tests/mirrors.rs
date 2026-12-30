//! Files on several servers and on FTP servers.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use qldm_engine::{Download, Mirror, Phase, Request, Standing};
use testkit::{Serve, Server, noise, send_file, send_status};

const MB: usize = 1 << 20;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("qldm-mirrors-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Serves one file with a limited speed for each connection.
fn slow(body: &Arc<Vec<u8>>, etag: &'static str) -> Server {
    with_rate(body, etag, 2 * MB)
}

fn with_rate(body: &Arc<Vec<u8>>, etag: &'static str, rate: usize) -> Server {
    let body = body.clone();
    Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            &body,
            Serve {
                etag: Some(etag),
                rate,
                ..Default::default()
            },
        )
    })
}

fn wait_for(d: &Download, what: &str, ok: impl Fn(&[Mirror]) -> bool) {
    let began = Instant::now();
    while !ok(&d.status().mirrors) {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}: {:?}", d.status());
        thread::sleep(Duration::from_millis(10));
    }
}

fn finish(d: &Download, body: &[u8]) {
    let end = d.wait();
    let Phase::Done(file) = &end.phase else {
        panic!("{end:?}")
    };
    assert!(std::fs::read(file).unwrap() == body, "the file is wrong");
}

#[test]
fn a_download_uses_the_same_file_on_two_servers() {
    let body = Arc::new(noise(24 * MB, 1));
    let (main, other) = (slow(&body, "\"a\""), slow(&body, "\"b\""));
    let d = Download::start(Request {
        url: main.url("/big.iso"),
        dir: folder("two"),
        mirrors: vec![other.url("/copy.iso")],
        ..Default::default()
    });
    wait_for(&d, "connections to both", |m| m[0].connections > 0);
    let servers = |s: &Server| s.asked();
    assert!(servers(&main) > 3 && servers(&other) > 3);
    finish(&d, &body);
    assert_eq!(d.status().mirrors[0].standing, Standing::Good);
}

#[test]
fn wrong_mirrors_are_not_used() {
    let body = Arc::new(noise(24 * MB, 2));
    let mut changed = body.as_ref().clone();
    changed[12 * MB] ^= 1;
    let main = slow(&body, "\"a\"");
    let (different, short) = (
        slow(&Arc::new(changed), "\"b\""),
        slow(&Arc::new(noise(MB, 2)), "\"c\""),
    );
    let gone = Server::start(|_, out| send_status(out, 404));
    let d = Download::start(Request {
        url: main.url("/big.iso"),
        dir: folder("wrong"),
        mirrors: vec![different.url("/1"), short.url("/2"), gone.url("/3")],
        ..Default::default()
    });
    wait_for(&d, "all to be rejected", |m| {
        m.iter().all(|m| matches!(m.standing, Standing::Bad(_)))
    });
    finish(&d, &body);
}

#[test]
fn a_mirror_takes_over_when_the_server_fails() {
    let body = Arc::new(noise(24 * MB, 3));
    let is_down = Arc::new(AtomicBool::new(false));
    let main = Server::start({
        let (body, is_down) = (body.clone(), is_down.clone());
        move |asked, out| match is_down.load(Ordering::SeqCst) {
            true => send_status(out, 404),
            false => send_file(
                asked,
                out,
                &body,
                Serve {
                    rate: 2 * MB,
                    ..Default::default()
                },
            ),
        }
    });
    let other = slow(&body, "\"b\"");
    let dir = folder("takes-over");
    let request = Request {
        url: main.url("/big.iso"),
        dir: dir.clone(),
        mirrors: vec![other.url("/copy.iso")],
        ..Default::default()
    };
    let d = Download::start(request.clone());
    wait_for(&d, "the mirror", |m| m[0].standing == Standing::Good);
    is_down.store(true, Ordering::SeqCst);
    finish(&d, &body);

    let d = Download::start(Request {
        name: Some("again.iso".into()),
        ..request
    });
    finish(&d, &body);
}

#[test]
fn mirrors_can_be_added_and_named_by_the_server() {
    let body = Arc::new(noise(24 * MB, 4));
    let other = slow(&body, "\"b\"");
    let link = format!("<{}>; rel=duplicate", other.url("/copy.iso"));
    let main = Server::start({
        let body = body.clone();
        move |asked, out| {
            let headers = format!("Link: {link}\r\n");
            let serve = Serve {
                rate: 2 * MB,
                headers: &headers,
                ..Default::default()
            };
            send_file(asked, out, &body, serve)
        }
    });
    let plain = slow(&body, "\"a\"");
    let d = Download::start(Request {
        url: main.url("/big.iso"),
        dir: folder("named"),
        ..Default::default()
    });
    wait_for(&d, "the mirror the server names", |m| {
        m.first().is_some_and(|m| m.standing == Standing::Good)
    });
    finish(&d, &body);

    let d = Download::start(Request {
        url: plain.url("/big.iso"),
        dir: folder("added"),
        ..Default::default()
    });
    d.set_mirrors(&[other.url("/copy.iso")]);
    wait_for(&d, "the added mirror", |m| {
        m.first().is_some_and(|m| m.standing == Standing::Good)
    });
    d.set_mirrors(&[]);
    assert!(d.status().mirrors.is_empty());
    finish(&d, &body);
}

#[test]
fn connections_go_to_the_faster_server() {
    let body = Arc::new(noise(48 * MB, 6));
    let (main, other) = (with_rate(&body, "\"a\"", MB / 16), with_rate(&body, "\"b\"", MB));
    let d = Download::start(Request {
        url: main.url("/big.iso"),
        dir: folder("faster"),
        connections: 8,
        ..Default::default()
    });
    let began = Instant::now();
    while d.status().connections < 8 {
        assert!(began.elapsed() < Duration::from_secs(20), "{:?}", d.status());
        thread::sleep(Duration::from_millis(10));
    }
    d.set_mirrors(&[other.url("/copy.iso")]);
    wait_for(&d, "most connections to be moved", |m| m[0].connections == 6);
    finish(&d, &body);
}

struct Ftp {
    port: u16,
    commands: Arc<Mutex<Vec<String>>>,
    at_once: Arc<AtomicUsize>,
}

struct Rules {
    restarts: bool,
    extended: bool,
    most: usize,
}

fn ftp(body: Arc<Vec<u8>>, rules: Rules) -> Ftp {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Ftp {
        port: listener.local_addr().unwrap().port(),
        commands: Arc::default(),
        at_once: Arc::default(),
    };
    let (commands, at_once, rules) = (server.commands.clone(), server.at_once.clone(), Arc::new(rules));
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (body, commands, at_once, rules) = (body.clone(), commands.clone(), at_once.clone(), rules.clone());
            thread::spawn(move || {
                let n = at_once.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = speak(conn, &body, &commands, &rules, n);
                at_once.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    server
}

fn speak(
    mut conn: TcpStream,
    body: &[u8],
    commands: &Mutex<Vec<String>>,
    rules: &Rules,
    n: usize,
) -> std::io::Result<()> {
    if n > rules.most {
        return conn.write_all(b"421 Too many connections\r\n");
    }
    conn.write_all(b"220-Welcome\r\n221 is not the end\r\n220 Ready\r\n")?;
    let mut lines = BufReader::new(conn.try_clone()?).lines();
    let (mut from, mut data) = (0, None::<TcpListener>);
    while let Some(Ok(line)) = lines.next() {
        commands.lock().unwrap().push(line.clone());
        let (command, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let is_ours = rest == "pub/big file.iso";
        let answer = match command {
            "USER" => "331 Password".into(),
            "PASS" if rest == "s3cret" || rest == "anonymous@" => "230 Welcome".into(),
            "PASS" => "530 Login incorrect".into(),
            "TYPE" => "200 OK".into(),
            "SIZE" if is_ours => format!("213 {}", body.len()),
            "MDTM" if is_ours => "213 20261230120000".into(),
            "REST" if rules.restarts => {
                from = rest.parse().unwrap_or(0);
                "350 OK".into()
            }
            "EPSV" | "PASV" if command == "PASV" || rules.extended => {
                let listener = TcpListener::bind("127.0.0.1:0")?;
                let port = listener.local_addr()?.port();
                data = Some(listener);
                match command {
                    "EPSV" => format!("229 Entering Extended Passive Mode (|||{port}|)"),
                    // The address is another computer on purpose.
                    _ => format!("227 Entering Passive Mode (192,0,2,1,{},{})", port >> 8, port & 255),
                }
            }
            "RETR" if is_ours => {
                conn.write_all(b"150 Sending\r\n")?;
                if let Some(listener) = data.take() {
                    let (mut to, _) = listener.accept()?;
                    for part in body[from..].chunks(32 * 1024) {
                        to.write_all(part)?;
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                "226 Sent".into()
            }
            _ => "550 No such file".to_owned(),
        };
        conn.write_all(format!("{answer}\r\n").as_bytes())?;
    }
    Ok(())
}

#[test]
fn a_file_from_an_ftp_server() {
    let body = Arc::new(noise(16 * MB, 5));
    let server = ftp(
        body.clone(),
        Rules {
            restarts: true,
            extended: true,
            most: 4,
        },
    );
    let d = Download::start(Request {
        url: format!("ftp://me:s3cret@127.0.0.1:{}/pub/big%20file.iso", server.port),
        dir: folder("ftp"),
        ..Default::default()
    });
    let began = Instant::now();
    while d.status().done < MB as u64 {
        assert!(began.elapsed() < Duration::from_secs(20), "{:?}", d.status());
        thread::sleep(Duration::from_millis(5));
    }
    d.pause();
    let paused = d.wait();
    assert!(paused.resumable && paused.done < body.len() as u64, "{paused:?}");
    assert_eq!(paused.name.as_deref(), Some("big file.iso"));
    d.resume();
    finish(&d, &body);
    let commands = server.commands.lock().unwrap();
    assert!(commands.iter().any(|c| c.starts_with("REST ") && c != "REST 1"));
}

#[test]
fn an_ftp_server_without_restart_and_extended_mode() {
    let body = Arc::new(noise(3 * MB, 6));
    let rules = Rules {
        restarts: false,
        extended: false,
        most: 9,
    };
    let server = ftp(body.clone(), rules);
    let request = |file: &str| Request {
        url: format!("ftp://127.0.0.1:{}/pub/{file}", server.port),
        dir: folder("ftp-plain"),
        ..Default::default()
    };
    let d = Download::start(request("big%20file.iso"));
    finish(&d, &body);
    assert!(!d.status().resumable);
    let d = Download::start(request("missing.iso"));
    let Phase::Failed(why) = d.wait().phase else { panic!() };
    assert!(why.contains("550 No such file"), "{why}");
    let d = Download::start(Request {
        authorization: Some("Basic bWU6d3Jvbmc=".into()),
        ..request("big%20file.iso")
    });
    let Phase::Failed(why) = d.wait().phase else { panic!() };
    assert!(why.contains("530 Login incorrect"), "{why}");
}

#[test]
fn a_player_reads_while_the_file_is_downloaded() {
    let body = Arc::new(noise(64 * MB, 7));
    let server = slow(&body, "\"a\"");
    let d = Download::start(Request {
        url: server.url("/film.mp4"),
        dir: folder("play"),
        connections: 8,
        ..Default::default()
    });
    let read = |d: &Download, from: usize, len: usize| {
        let began = Instant::now();
        while d.available(from as u64) < len as u64 {
            assert!(began.elapsed() < Duration::from_secs(20), "{:?}", d.status());
            d.want(from as u64);
            thread::sleep(Duration::from_millis(10));
        }
        let done = d.status().done;
        let mut file = std::fs::File::open(d.file().unwrap()).unwrap();
        let mut bytes = vec![0; len];
        use std::io::{Read, Seek, SeekFrom};
        file.seek(SeekFrom::Start(from as u64)).unwrap();
        file.read_exact(&mut bytes).unwrap();
        assert!(bytes == body[from..from + len], "wrong data at {from}");
        done
    };
    let done = read(&d, 0, 12 * MB);
    assert!(done < 40 * MB as u64, "the start came late: {done}");
    read(&d, 50 * MB, 6 * MB);
    finish(&d, &body);
    assert_eq!(d.available(63 * MB as u64), MB as u64);
}
