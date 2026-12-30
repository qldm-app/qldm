//! Files on FTP servers (RFC 959, 2428 and 3659), in passive mode.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use url::Url;

use crate::Request;
use crate::net::{Body, Fail, Identity, Probe};
use crate::server::{self, Server};

const CONNECT: Duration = Duration::from_secs(15);
const PATIENCE: Duration = Duration::from_secs(30);
/// The most a server may answer to one command
const LONGEST: u64 = 64 * 1024;

pub(crate) fn is_ftp(url: &str) -> bool {
    url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("ftp://"))
}

struct Session {
    control: BufReader<TcpStream>,
    address: SocketAddr,
    path: String,
}

fn again(e: std::io::Error) -> Fail {
    Fail::Again(e.to_string())
}

/// The code of a reply and the text of its last line
type Said = (u16, String);

fn failure((code, text): Said) -> Fail {
    let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
    match code {
        421 => Fail::Busy(code, None),
        // Some servers report too many connections as a rejected sign-in.
        530 if text.to_lowercase().contains("many") => Fail::Busy(code, None),
        400..=499 => Fail::Again(format!("the FTP server answered: {code} {text}")),
        _ => Fail::Invalid(format!("the FTP server answered: {code} {text}")),
    }
}

/// Text for a command. A line break would start another command.
fn part_of_command(text: &str) -> Result<String, Fail> {
    let bytes = decoded(text);
    if bytes.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
        return Err(Fail::Invalid("invalid address (line break)".into()));
    }
    String::from_utf8(bytes).map_err(|_| Fail::Invalid("invalid address (not UTF-8)".into()))
}

fn decoded(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
        match (first, hex(after.first()), hex(after.get(1))) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                rest = &after[2..];
            }
            _ => {
                out.push(*first);
                rest = after;
            }
        }
    }
    out
}

/// User name and password of a `Basic` authorization
fn basic(authorization: &str) -> Option<(String, String)> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let coded = authorization.strip_prefix("Basic ")?.trim_end_matches('=');
    let (mut bytes, mut bits, mut held) = (Vec::new(), 0u32, 0);
    for b in coded.bytes() {
        bits = bits << 6 | DIGITS.iter().position(|d| *d == b)? as u32;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    let (user, password) = text.split_once(':')?;
    let is_safe = !text.contains(['\r', '\n', '\0']);
    is_safe.then(|| (user.to_owned(), password.to_owned()))
}

impl Session {
    fn open(url: &str, req: &Request) -> Result<Session, Fail> {
        if crate::proxy_address().is_some_and(|a| !a.is_empty()) {
            return Err(Fail::Invalid("FTP downloads cannot use the proxy".into()));
        }
        let url = Url::parse(url).map_err(|e| Fail::Invalid(format!("invalid address ({e})")))?;
        let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
        let path = part_of_command(url.path().strip_prefix('/').unwrap_or_default())?;
        if path.is_empty() || path.ends_with('/') {
            return Err(Fail::Invalid("the address is a folder, not a file".into()));
        }
        let (user, password) = match (url.username(), req.authorization.as_deref().and_then(basic)) {
            ("", Some(given)) => given,
            ("", None) => ("anonymous".into(), "anonymous@".into()),
            (user, _) => (
                part_of_command(user)?,
                part_of_command(url.password().unwrap_or_default())?,
            ),
        };

        let addresses = (host.as_str(), url.port().unwrap_or(21))
            .to_socket_addrs()
            .map_err(again)?;
        let mut failed = Fail::Again("the server has no address".into());
        let mut open = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, CONNECT) {
                Ok(stream) => {
                    open = Some((stream, address));
                    break;
                }
                Err(e) => failed = again(e),
            }
        }
        let Some((stream, address)) = open else {
            return Err(failed);
        };
        server::reached(address.ip());
        patient(&stream)?;
        let mut session = Session {
            control: BufReader::new(stream),
            address,
            path,
        };
        while session.reply()?.0 == 120 {}
        let mut said = session.ask(&format!("USER {user}"))?;
        if said.0 == 331 {
            said = session.ask(&format!("PASS {password}"))?;
        }
        if said.0 != 230 && said.0 != 202 {
            return Err(failure(said));
        }
        session.must("TYPE I")?;
        Ok(session)
    }

    fn reply(&mut self) -> Result<Said, Fail> {
        let mut read = 0;
        let mut line = |control: &mut BufReader<TcpStream>| -> Result<String, Fail> {
            let mut bytes = Vec::new();
            let n = control
                .take(LONGEST - read)
                .read_until(b'\n', &mut bytes)
                .map_err(again)?;
            read += n as u64;
            if !bytes.ends_with(b"\n") {
                return Err(Fail::Again("the FTP server closed the connection".into()));
            }
            Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
        };
        let first = line(&mut self.control)?;
        let code = first.get(..3).and_then(|c| c.parse::<u16>().ok());
        let Some(code) = code.filter(|c| (100..600).contains(c)) else {
            return Err(Fail::Invalid("the server does not use FTP".into()));
        };
        let mut last = first;
        // An answer of several lines ends with the code and a space.
        if last.as_bytes().get(3) == Some(&b'-') {
            let end = format!("{code} ");
            while !last.starts_with(&end) {
                last = line(&mut self.control)?;
            }
        }
        Ok((code, last.get(4..).unwrap_or_default().to_owned()))
    }

    fn ask(&mut self, command: &str) -> Result<Said, Fail> {
        let line = format!("{command}\r\n");
        self.control.get_mut().write_all(line.as_bytes()).map_err(again)?;
        self.reply()
    }

    fn must(&mut self, command: &str) -> Result<String, Fail> {
        match self.ask(command)? {
            (200..=399, text) => Ok(text),
            said => Err(failure(said)),
        }
    }

    fn size(&mut self) -> Result<Option<u64>, Fail> {
        let command = format!("SIZE {}", self.path);
        let (code, text) = self.ask(&command)?;
        Ok(text.trim().parse().ok().filter(|_| code == 213))
    }

    fn changed(&mut self) -> Result<Option<String>, Fail> {
        let command = format!("MDTM {}", self.path);
        let (code, text) = self.ask(&command)?;
        let time = text.trim();
        let is_time = code == 213 && time.len() >= 14 && time.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        Ok(is_time.then(|| time.to_owned()))
    }

    /// Opens the data connection to the server itself. The address in its answer is not used,
    /// because it could point to another computer.
    fn passive(&mut self) -> Result<TcpStream, Fail> {
        let port = match self.ask("EPSV")? {
            (229, text) => extended_port(&text),
            _ => {
                let text = self.must("PASV")?;
                passive_port(&text)
            }
        };
        let port = port.ok_or_else(|| Fail::Invalid("the FTP server does not support passive mode".into()))?;
        let address = SocketAddr::new(self.address.ip(), port);
        let data = TcpStream::connect_timeout(&address, CONNECT).map_err(again)?;
        patient(&data)?;
        Ok(data)
    }

    fn take(mut self, from: u64, len: u64) -> Result<Body, Fail> {
        let data = self.passive()?;
        if from > 0 {
            match self.ask(&format!("REST {from}"))? {
                (350, _) => {}
                said => return Err(failure(said)),
            }
        }
        let command = format!("RETR {}", self.path);
        match self.ask(&command)? {
            (125 | 150, _) => {}
            said => return Err(failure(said)),
        }
        Ok(Box::new(Data {
            data: data.take(len),
            _session: self,
        }))
    }
}

fn patient(stream: &TcpStream) -> Result<(), Fail> {
    let set = stream.set_read_timeout(Some(PATIENCE));
    set.and_then(|()| stream.set_write_timeout(Some(PATIENCE)))
        .map_err(again)
}

/// `Entering Extended Passive Mode (|||6446|)`
fn extended_port(text: &str) -> Option<u16> {
    let inside = text.split_once('(')?.1.split_once(')')?.0;
    let sign = inside.chars().next()?;
    inside.split(sign).nth(3)?.parse().ok()
}

/// `Entering Passive Mode (192,0,2,1,25,46)`
fn passive_port(text: &str) -> Option<u16> {
    let numbers = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty());
    let numbers: Vec<u8> = numbers.map(str::parse).collect::<Result<_, _>>().ok()?;
    let [.., high, low] = numbers[..] else { return None };
    (numbers.len() == 6).then(|| u16::from_be_bytes([high, low]))
}

struct Data {
    data: std::io::Take<TcpStream>,
    _session: Session,
}

impl Read for Data {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.data.read(buf)
    }
}

pub(crate) fn probe(url: &str, req: &Request) -> Result<Probe, Fail> {
    let mut session = Session::open(url, req)?;
    let total = session.size()?;
    let last_modified = session.changed()?;
    let ranges = total.is_some() && session.ask("REST 1")?.0 == 350;
    let server = Server {
        host: crate::net::host_of(url),
        encrypted: false,
        address: Some(session.address.ip()),
        software: None,
    };
    let body = match ranges {
        true => None,
        false => Some(session.take(0, u64::MAX)?),
    };
    Ok(Probe {
        url: url.to_owned(),
        ranges,
        name: crate::names::from_url(url),
        identity: Identity {
            total,
            etag: None,
            last_modified,
        },
        content_type: None,
        server,
        body,
        duplicates: Vec::new(),
    })
}

pub(crate) fn fetch(url: &str, req: &Request, from: u64, to: u64, expected: &Identity) -> Result<Body, Fail> {
    let mut session = Session::open(url, req)?;
    let now = Identity {
        total: session.size()?,
        etag: None,
        last_modified: session.changed()?,
    };
    if expected.differs(&now) {
        return Err(Fail::Changed);
    }
    session.take(from, to.saturating_sub(from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports() {
        assert_eq!(extended_port("Entering Extended Passive Mode (|||6446|)"), Some(6446));
        assert_eq!(extended_port("Entering"), None);
        assert_eq!(passive_port("Entering Passive Mode (192,0,2,1,25,46)."), Some(6446));
        assert_eq!(passive_port("=127,0,0,1,1,0"), Some(256));
        assert_eq!(passive_port("Entering Passive Mode (1,2,3,4,5)"), None);
        assert_eq!(passive_port("Entering Passive Mode (1,2,3,4,500,6)"), None);
    }

    #[test]
    fn commands_have_one_line() {
        assert_eq!(part_of_command("a%20b/%C3%BC.zip").unwrap(), "a b/ü.zip");
        assert_eq!(part_of_command("100%").unwrap(), "100%");
        for text in ["a%0d%0aDELE%20b", "a%0Ab", "a%00", "%ff"] {
            assert!(part_of_command(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_basic_authorization() {
        let read = |a: &str| basic(a).map(|(u, p)| format!("{u}|{p}"));
        assert_eq!(read("Basic bWU6czNjcmV0").as_deref(), Some("me|s3cret"));
        assert_eq!(read("Basic YTpiOmM=").as_deref(), Some("a|b:c"));
        assert_eq!(read("Bearer abc"), None);
        assert_eq!(read("Basic ?"), None);
        assert_eq!(read("Basic YToNCg=="), None);
    }
}
