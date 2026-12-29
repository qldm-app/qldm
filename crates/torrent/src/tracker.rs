//! Seeder and leecher counts of trackers, read with scrape requests (BEP 15 and BEP 48).

use std::collections::HashSet;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bencode::{BencodeValue, ByteBuf};
use qldm_engine::{Source, fetch_small};
use url::Url;

use crate::network::Route;

const PATIENCE: Duration = Duration::from_secs(4);
const TRIES: usize = 2;
const LONGEST: usize = 64 << 10;
const MOST: usize = 40;
const AGAIN: Duration = Duration::from_secs(300);
/// Start of every UDP tracker connection
const PROTOCOL: u64 = 0x0417_2710_1980;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub seeders: u32,
    pub leechers: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracker {
    /// Without the path, which can contain a personal key.
    pub name: String,
    /// `None` until the first answer.
    pub answer: Option<Result<Count, String>>,
}

type Answers = Arc<Mutex<Vec<Tracker>>>;

/// The trackers of one torrent with their last answers.
#[derive(Default)]
pub(crate) struct Trackers {
    known: Option<(Vec<Url>, Answers)>,
    asked: Option<Instant>,
}

impl Trackers {
    /// The last answers. If there is a `route` and they are old, new ones are requested in the background.
    pub fn answers(
        &mut self,
        find: impl FnOnce() -> Vec<String>,
        hash: &str,
        route: Option<Arc<Route>>,
    ) -> Vec<Tracker> {
        let (urls, answers) = self.known.get_or_insert_with(|| {
            let urls = valid(find());
            let all = urls.iter().map(|u| Tracker {
                name: name(u),
                answer: None,
            });
            let all = Arc::new(Mutex::new(all.collect()));
            (urls, all)
        });
        if let Some(route) = route
            && self.asked.is_none_or(|at| at.elapsed() > AGAIN)
            && let Some(hash) = bytes(hash)
        {
            self.asked = Some(Instant::now());
            for (i, url) in urls.iter().cloned().enumerate() {
                let (answers, route) = (answers.clone(), route.clone());
                std::thread::spawn(move || {
                    let answer = scrape(&url, &hash, &route);
                    answers.lock().unwrap()[i].answer = Some(answer);
                });
            }
        }
        answers.lock().unwrap().clone()
    }
}

fn valid(all: Vec<String>) -> Vec<Url> {
    let mut seen = HashSet::new();
    all.iter()
        .filter_map(|t| Url::parse(t.trim()).ok())
        .filter(|u| matches!(u.scheme(), "udp" | "http" | "https") && u.host().is_some())
        .filter(|u| seen.insert(u.clone()))
        .take(MOST)
        .collect()
}

fn name(url: &Url) -> String {
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    format!("{}://{}{port}", url.scheme(), url.host_str().unwrap_or_default())
}

fn bytes(hash: &str) -> Option<[u8; 20]> {
    let mut out = [0; 20];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hash.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Whatever cannot be sent through the adapter or proxy of the user is not requested.
fn scrape(url: &Url, hash: &[u8; 20], route: &Route) -> Result<Count, String> {
    let is_udp = url.scheme() == "udp";
    if route.proxy.is_some() || route.is_limited() && !is_udp {
        Err("not available with these network settings".into())
    } else if is_udp {
        udp(url, hash, route)
    } else {
        http(url, hash)
    }
}

fn http(url: &Url, hash: &[u8; 20]) -> Result<Count, String> {
    let to = scrape_address(url, hash).ok_or("does not provide statistics")?;
    let source = Source {
        url: to,
        ..Default::default()
    };
    match fetch_small(source, LONGEST) {
        Ok((_, answer)) => count_in(&answer, hash),
        Err(e) if e.may_pass => Err("no response".into()),
        Err(_) => Err("request rejected".into()),
    }
}

/// By convention, the address has `scrape` in place of `announce`.
fn scrape_address(url: &Url, hash: &[u8; 20]) -> Option<String> {
    let (folder, last) = url.path().rsplit_once('/')?;
    let rest = last.strip_prefix("announce")?;
    let mut to = url.clone();
    to.set_path(&format!("{folder}/scrape{rest}"));
    let hash: String = hash.iter().map(|b| format!("%{b:02x}")).collect();
    let query = url.query().map(|q| format!("{q}&")).unwrap_or_default();
    to.set_query(Some(&format!("{query}info_hash={hash}")));
    Some(to.into())
}

fn count_in(answer: &[u8], hash: &[u8; 20]) -> Result<Count, String> {
    let invalid = || "invalid response".to_owned();
    let Ok((BencodeValue::Dict(all), _)) = bencode::from_bytes_with_rest::<BencodeValue<ByteBuf>>(answer) else {
        return Err(invalid());
    };
    if let Some(BencodeValue::Bytes(why)) = all.get(&ByteBuf(b"failure reason")) {
        return Err(said(why.as_ref()));
    }
    let Some(BencodeValue::Dict(files)) = all.get(&ByteBuf(b"files")) else {
        return Err(invalid());
    };
    let Some(BencodeValue::Dict(file)) = files.get(&ByteBuf(hash)) else {
        return Err("torrent not listed".into());
    };
    let number = |key: &'static [u8]| match file.get(&ByteBuf(key)) {
        Some(BencodeValue::Integer(n)) => u32::try_from(*n).unwrap_or(0),
        _ => 0,
    };
    Ok(Count {
        seeders: number(b"complete"),
        leechers: number(b"incomplete"),
    })
}

fn said(why: &[u8]) -> String {
    let why = String::from_utf8_lossy(why);
    let why: String = why.chars().filter(|c| !c.is_control()).take(120).collect();
    if why.trim().is_empty() {
        "request rejected".into()
    } else {
        why
    }
}

fn udp(url: &Url, hash: &[u8; 20], route: &Route) -> Result<Count, String> {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let port = url.port().ok_or("invalid address")?;
    let found: Vec<SocketAddr> = (host, port).to_socket_addrs().map_err(|_| "host not found")?.collect();
    // One address of each kind
    let (four, six) = (found.iter().find(|a| a.is_ipv4()), found.iter().find(|a| a.is_ipv6()));
    let mut answer = Err("no response".to_owned());
    for to in [four, six].into_iter().flatten() {
        answer = udp_at(*to, hash, route).unwrap_or_else(|_| Err("no response".into()));
        if answer.is_ok() {
            break;
        }
    }
    answer
}

fn udp_at(to: SocketAddr, hash: &[u8; 20], route: &Route) -> io::Result<Result<Count, String>> {
    let socket = route.udp(to)?.ok_or(io::ErrorKind::Unsupported)?;
    socket.connect(to)?;
    let connection = match call(&socket, &PROTOCOL.to_be_bytes(), 0, &[], 8)? {
        Ok(body) => body,
        Err(why) => return Ok(Err(why)),
    };
    let counts = call(&socket, &connection[..8], 2, hash, 12)?;
    let number = |b: &[u8], at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    Ok(counts.map(|b| Count {
        seeders: number(&b, 0),
        leechers: number(&b, 8),
    }))
}

/// Sends a request and returns the body of its answer, which has at least `least` bytes.
fn call(
    socket: &UdpSocket,
    connection: &[u8],
    action: u32,
    body: &[u8],
    least: usize,
) -> io::Result<Result<Vec<u8>, String>> {
    let mut number = [0; 4];
    getrandom::fill(&mut number).map_err(io::Error::other)?;
    let request = [connection, &action.to_be_bytes(), &number, body].concat();
    let mut answer = [0; 2048];
    for _ in 0..TRIES {
        socket.send(&request)?;
        let until = Instant::now() + PATIENCE;
        while let Some(left) = until.checked_duration_since(Instant::now()).filter(|l| !l.is_zero()) {
            socket.set_read_timeout(Some(left))?;
            let length = match socket.recv(&mut answer) {
                Ok(length) => length,
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => break,
                Err(e) => return Err(e),
            };
            if length < 8 || answer[4..8] != number {
                continue;
            }
            let body = &answer[8..length];
            if answer[..4] == action.to_be_bytes() && body.len() >= least {
                return Ok(Ok(body.to_vec()));
            }
            if answer[..4] == 3u32.to_be_bytes() {
                return Ok(Err(said(body)));
            }
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: [u8; 20] = *b"aaaaaaaaaa&=%\0\xffbbbbb";

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn personal_keys_are_not_shown() {
        let all = [
            "https://t.example.org/key123/announce?passkey=456",
            "udp://t.example.org:1337/announce",
            "wss://t.example.org",
            "udp://t.example.org:1337/announce",
            "nonsense",
        ];
        let names: Vec<_> = valid(all.map(Into::into).to_vec()).iter().map(name).collect();
        assert_eq!(names, ["https://t.example.org", "udp://t.example.org:1337"]);
    }

    #[test]
    fn scrape_addresses() {
        let of = |s: &str| scrape_address(&url(s), &HASH);
        let hash = "info_hash=%61%61%61%61%61%61%61%61%61%61%26%3d%25%00%ff%62%62%62%62%62";
        assert_eq!(
            of("http://t/a/announce.php?k=1"),
            Some(format!("http://t/a/scrape.php?k=1&{hash}"))
        );
        assert_eq!(of("http://t/announce"), Some(format!("http://t/scrape?{hash}")));
        assert_eq!((of("http://t/a"), of("http://t/")), (None, None));
    }

    #[test]
    fn answers_over_http() {
        let answer = |inner: &[u8]| [b"d5:filesd20:".as_slice(), &HASH, inner, b"ee"].concat();
        let good = answer(b"d8:completei12e10:downloadedi99e10:incompletei3ee");
        let count = Count {
            seeders: 12,
            leechers: 3,
        };
        assert_eq!(count_in(&good, &HASH), Ok(count));
        assert_eq!(count_in(&good, &[1; 20]), Err("torrent not listed".into()));
        let negative = answer(b"d8:completei-1eee".strip_suffix(b"e").unwrap());
        assert_eq!(count_in(&negative, &HASH).map(|c| c.seeders), Ok(0));
        assert_eq!(count_in(b"d14:failure reason4:gonee", &HASH), Err("gone".into()));
        for bad in [
            b"".as_slice(),
            b"<html>",
            b"de",
            b"i1e",
            &b"d".repeat(5000),
            &b"l".repeat(5000),
        ] {
            assert_eq!(count_in(bad, &HASH), Err("invalid response".into()));
        }
    }
}
