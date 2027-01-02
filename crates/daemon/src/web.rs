//! A small HTTP server: it sends files to players on this computer, and the control page to other devices.
//!
//! The server for players accepts connections from this computer only. The control page needs a key. To receive it, a
//! device asks to connect and sends the PIN that is then shown on this computer. The browser does not send the key with
//! requests of other web sites.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qldm_ipc::{Code, Device, NewDownload, Problem, State, Visitor, Which, play, video};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::crew::{self, Crew};
use crate::media::{Got, Media};
use crate::partners::Partners;
use crate::queue::Queue;
use crate::search;
use crate::store::now;

const MOST_CLIENTS: usize = 64;
const LONGEST_HEAD: usize = 16 * 1024;
const LONGEST_BODY: usize = 256 * 1024;
/// How long a client may take to send its request
const PATIENCE: Duration = Duration::from_secs(15);
/// The control page lists only this many completed downloads.
const MOST_DONE: usize = 100;
const MOST_OPEN: usize = 300;
/// How long a PIN is valid, in seconds
const PIN_TIME: i64 = 300;
/// How long wrong PINs, requests and rejections count, in seconds
const MEMORY: i64 = 600;
/// The possible number of wrong PINs in this time, from one address and from all
const MOST_WRONG: (usize, usize) = (5, 20);
/// The possible number of requests in this time, from one address and from all
const MOST_ASKED: (usize, usize) = (10, 40);
/// How often the last use of a device is saved, in seconds
const SAVE_SEEN: i64 = 600;

const PAGE: &str = include_str!("web/index.html");
const SCRIPT: &str = include_str!("web/app.js");
const STYLE: &str = include_str!("web/app.css");
const TEXTS: &str = include_str!("web/texts.json");
const ICON: &[u8] = include_bytes!("../../desktop/assets/icon.png");

/// Characters without a special meaning in addresses
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// A random text that nobody can guess
pub fn new_key() -> io::Result<String> {
    let mut bytes = [0; 22];
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(bytes.iter().map(|b| char::from(LETTERS[usize::from(b % 64)])).collect())
}

/// A random number with six digits
fn six_digits() -> io::Result<String> {
    loop {
        let mut bytes = [0; 4];
        aws_lc_rs::rand::fill(&mut bytes).map_err(|_| io::Error::other("no random numbers"))?;
        let number = u32::from_le_bytes(bytes);
        // The rest above would make some numbers more likely.
        if number < u32::MAX / 1_000_000 * 1_000_000 {
            return Ok(format!("{:06}", number % 1_000_000));
        }
    }
}

/// Only the hashes of the keys are saved. The keys are random and long, so that a plain hash is sufficient.
pub fn hash(key: &str) -> String {
    let hash = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, key.as_bytes());
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The public name of the connection on which a device introduces itself. `hash` is that of its key.
pub fn meeting(hash_of_key: &str) -> String {
    hash(&format!("meeting {hash_of_key}"))
}

/// System and browser of a device
fn device_name(user_agent: &str) -> String {
    let first = |all: &[(&str, &'static str)]| {
        let found = all.iter().find(|(part, _)| user_agent.contains(part));
        found.map(|(_, name)| *name)
    };
    let system = first(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Macintosh", "Mac"),
        ("CrOS", "ChromeOS"),
        ("Linux", "Linux"),
    ]);
    let browser = first(&[
        ("QLDM", "QLDM"),
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("SamsungBrowser/", "Samsung Internet"),
        ("Firefox/", "Firefox"),
        ("FxiOS/", "Firefox"),
        ("Chrome/", "Chrome"),
        ("CriOS/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    system.into_iter().chain(browser).collect::<Vec<_>>().join(", ")
}

/// Name of this device, which connected devices show
pub fn own_name() -> Option<String> {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok()?;
    #[cfg(unix)]
    let name = {
        let mut name = [0u8; 256];
        // SAFETY: both functions write at most the size of the buffer. Its last byte stays 0.
        unsafe {
            #[cfg(target_os = "android")]
            libc::__system_property_get(c"ro.product.model".as_ptr(), name.as_mut_ptr().cast());
            #[cfg(not(target_os = "android"))]
            libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1);
        }
        let name = name.split(|b| *b == 0).next()?;
        String::from_utf8_lossy(name).trim_end_matches(".local").to_owned()
    };
    (!name.is_empty()).then_some(name)
}

fn is_same(a: &str, b: &str) -> bool {
    !a.is_empty() && aws_lc_rs::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

/// A listening server, stopped when it is dropped.
struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        // Ends the waiting for a client.
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let _ = TcpStream::connect_timeout(&address, Duration::from_secs(1));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Did {
    Ask,
    Fail,
    /// The user rejected it.
    Leave,
}

struct Guest {
    shown: Visitor,
    from: IpAddr,
    /// Only the device that asked knows it. The PIN is useless for others.
    secret: String,
}

/// Decides which device may enter a PIN.
#[derive(Default)]
struct Door {
    guest: Option<Guest>,
    last_id: i64,
    did: Vec<(IpAddr, Did, i64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Attempt {
    Right,
    Wrong,
    /// There is no PIN for this device anymore.
    Over,
}

struct Connected {
    device: Device,
    /// Hash of its key
    key: String,
    /// Part of the addresses of files for this device. Valid until the daemon ends.
    token: String,
    saved_at: i64,
}

pub struct Web {
    /// Part of the addresses for players. Valid until the daemon ends.
    token: String,
    player: Mutex<Option<Server>>,
    remote: Mutex<(Option<Server>, Option<String>)>,
    door: Mutex<Door>,
    connected: Mutex<Vec<Connected>>,
    /// Other devices that help with downloads
    pub crew: Crew,
}

#[derive(Clone, Copy, PartialEq)]
enum For {
    Player,
    Remote,
}

impl Web {
    pub fn new(devices: Vec<(Device, String)>, partners: Partners) -> io::Result<Web> {
        let web = Web {
            token: new_key()?,
            player: Mutex::default(),
            remote: Mutex::default(),
            door: Mutex::default(),
            connected: Mutex::default(),
            crew: Crew::new(partners),
        };
        for (device, key) in devices {
            web.add_device(device, key)?;
        }
        Ok(web)
    }

    /// Creates a PIN for a device that wants to connect, and returns the secret of its request.
    pub fn ask(&self, from: IpAddr, name: &str) -> io::Result<Option<String>> {
        let (pin, secret, now) = (six_digits()?, new_key()?, now());
        let mut door = self.door.lock().unwrap();
        door.did.retain(|(_, _, at)| now - at < MEMORY);
        let is_too_much = |what: Did, most: (usize, usize)| {
            let all = || door.did.iter().filter(|d| d.1 == what);
            all().count() >= most.1 || all().filter(|d| d.0 == from).count() >= most.0
        };
        // Another device has to wait, so that it cannot replace the PIN that the user is entering.
        let is_busy = door
            .guest
            .as_ref()
            .is_some_and(|g| g.shown.until > now && g.from != from);
        if is_busy
            || is_too_much(Did::Ask, MOST_ASKED)
            || is_too_much(Did::Fail, MOST_WRONG)
            || is_too_much(Did::Leave, (1, usize::MAX))
        {
            return Ok(None);
        }
        door.did.push((from, Did::Ask, now));
        door.last_id = now.max(door.last_id + 1);
        let shown = Visitor {
            id: door.last_id,
            name: name.into(),
            address: from.to_string(),
            pin,
            until: now + PIN_TIME,
        };
        door.guest = Some(Guest {
            shown,
            from,
            secret: secret.clone(),
        });
        Ok(Some(secret))
    }

    /// Compares the PIN that the device with this secret sent. The right one is used up then.
    pub fn enter(&self, secret: &str, pin: &str) -> Attempt {
        let now = now();
        let mut door = self.door.lock().unwrap();
        let guest = door.guest.as_ref();
        let Some(guest) = guest.filter(|g| g.shown.until > now && is_same(secret, &g.secret)) else {
            return Attempt::Over;
        };
        let from = guest.from;
        if is_same(pin, &guest.shown.pin) {
            door.guest = None;
            return Attempt::Right;
        }
        door.did.push((from, Did::Fail, now));
        let wrong = door.did.iter().filter(|d| d.0 == from && d.1 == Did::Fail).count();
        if wrong < MOST_WRONG.0 {
            return Attempt::Wrong;
        }
        door.guest = None;
        Attempt::Over
    }

    /// Ends a request. The device cannot ask again for a while.
    pub fn reject(&self, id: i64) {
        let mut door = self.door.lock().unwrap();
        if let Some(guest) = door.guest.take_if(|g| g.shown.id == id) {
            door.did.push((guest.from, Did::Leave, now()));
        }
    }

    /// The device that wants to connect
    pub fn visitor(&self) -> Option<Visitor> {
        let door = self.door.lock().unwrap();
        let shown = door.guest.as_ref().map(|g| g.shown.clone());
        shown.filter(|v| v.until > now())
    }

    pub fn devices(&self) -> Vec<Device> {
        self.connected
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.device.clone())
            .collect()
    }

    pub fn add_device(&self, device: Device, key: String) -> io::Result<()> {
        let (token, saved_at) = (new_key()?, device.seen_at);
        self.connected.lock().unwrap().push(Connected {
            device,
            key,
            token,
            saved_at,
        });
        Ok(())
    }

    pub fn rename_device(&self, id: i64, name: &str) {
        let mut all = self.connected.lock().unwrap();
        if let Some(c) = all.iter_mut().find(|c| c.device.id == id) {
            c.device.name = name.into();
        }
    }

    pub fn forget_devices(&self, id: Option<i64>) {
        let mut all = self.connected.lock().unwrap();
        all.retain(|c| id.is_some_and(|id| c.device.id != id));
    }

    /// The token of the device with this key, and when it was used if this should be saved.
    pub fn device(&self, key: &str) -> Option<(String, Option<(i64, i64)>)> {
        let (hash, now) = (hash(key), now());
        let mut all = self.connected.lock().unwrap();
        let found = all.iter_mut().find(|c| is_same(&hash, &c.key))?;
        found.device.seen_at = now;
        let is_old = now - found.saved_at >= SAVE_SEEN;
        if is_old {
            found.saved_at = now;
        }
        Some((found.token.clone(), is_old.then_some((found.device.id, now))))
    }

    /// The hash of the key of the device that introduces itself with this name, and the name that the user gave it
    fn who_meets(&self, id: &str) -> Option<(String, i64, Option<String>)> {
        let all = self.connected.lock().unwrap();
        let found = all.iter().find(|c| is_same(id, &meeting(&c.key)))?;
        let name = Some(found.device.name.clone()).filter(|n| *n != device_name("Android QLDM"));
        Some((found.key.clone(), found.device.id, name))
    }

    /// Whether files can be read with this token.
    fn admits(&self, whom: For, token: &str) -> bool {
        match whom {
            For::Player => is_same(token, &self.token),
            For::Remote => self.connected.lock().unwrap().iter().any(|c| is_same(token, &c.token)),
        }
    }

    /// The address of a download for a player on this computer.
    pub fn address(&self, queue: &Arc<Queue>, id: i64, file: Option<usize>, name: &str) -> io::Result<String> {
        let mut player = self.player.lock().unwrap();
        if player.is_none() {
            *player = Some(Self::listen(queue, For::Player, Ipv4Addr::LOCALHOST, 0)?);
        }
        let port = player.as_ref().map_or(0, |p| p.port);
        Ok(format!(
            "http://127.0.0.1:{port}{}",
            play_path(&self.token, id, file, name)
        ))
    }

    /// Starts or stops the control page.
    pub fn set_remote(&self, queue: &Arc<Queue>, port: Option<u16>) {
        let mut remote = self.remote.lock().unwrap();
        if remote.0.as_ref().map(|r| r.port) == port {
            return;
        }
        *remote = (None, None);
        self.door.lock().unwrap().guest = None;
        if let Some(port) = port {
            let is_used =
                |e: &io::Error| matches!(e.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied);
            // Tests use only this computer, for which Windows asks no permission.
            let address = std::env::var("QLDM_REMOTE_ADDRESS").ok().and_then(|a| a.parse().ok());
            let address = address.unwrap_or(Ipv4Addr::UNSPECIFIED);
            // The previous server may not have closed the port yet.
            for wait in [100, 400, 0] {
                *remote = match Self::listen(queue, For::Remote, address, port) {
                    Ok(server) => {
                        // Known devices find this one without it if the address has not changed.
                        let (partners, stop) = (self.crew.partners.clone(), server.stop.clone());
                        search::answer(address, server.port, stop, move || partners.secrets());
                        return *remote = (Some(server), None);
                    }
                    Err(e) if is_used(&e) => (None, Some(format!("port {port} is used by another program"))),
                    Err(e) => (None, Some(e.to_string())),
                };
                std::thread::sleep(Duration::from_millis(wait));
            }
        }
    }

    pub fn remote_error(&self) -> Option<String> {
        self.remote.lock().unwrap().1.clone()
    }

    fn listen(queue: &Arc<Queue>, whom: For, address: Ipv4Addr, port: u16) -> io::Result<Server> {
        let listener = TcpListener::bind((address, port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        // Each server counts its own, so that other devices cannot keep the players of this computer out.
        let clients = Arc::new(AtomicUsize::new(0));
        let (queue, stopped) = (Arc::downgrade(queue), stop.clone());
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Some(queue) = queue.upgrade().filter(|_| !stopped.load(SeqCst)) else {
                    break;
                };
                let Ok(client) = client else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                if clients.fetch_add(1, SeqCst) >= MOST_CLIENTS {
                    clients.fetch_sub(1, SeqCst);
                    continue;
                }
                let clients = clients.clone();
                std::thread::spawn(move || {
                    let _ = Client { client, queue, whom }.serve();
                    clients.fetch_sub(1, SeqCst);
                });
            }
        });
        Ok(Server { port, stop })
    }
}

/// The path of a download for players.
fn play_path(token: &str, id: i64, file: Option<usize>, name: &str) -> String {
    let file = file.map(|f| format!("-{f}")).unwrap_or_default();
    format!("/play/{token}/{id}{file}/{}", crate::queue::escaped(name))
}

struct Asked {
    method: String,
    path: String,
    range: Option<String>,
    key: String,
    user_agent: String,
    host: String,
    /// The web site that sent the request, if the browser tells it
    origin: Option<String>,
    body: Vec<u8>,
}

impl Asked {
    /// Whether a page of another web site sent it.
    fn is_foreign(&self) -> bool {
        let origin = self.origin.as_ref();
        origin.is_some_and(|o| o.split_once("://").is_none_or(|(_, host)| host != self.host))
    }
}

/// The first and last byte of a `Range` header, for a file of a known size.
fn range_of(header: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = header.trim().strip_prefix("bytes=")?.split_once('-')?;
    let end = size.checked_sub(1)?;
    let range = match (first.trim(), last.trim()) {
        ("", count) => (size.saturating_sub(count.parse().ok()?), end),
        (first, "") => (first.parse().ok()?, end),
        (first, last) => (first.parse().ok()?, last.parse::<u64>().ok()?.min(end)),
    };
    (range.0 <= range.1).then_some(range)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Typed {
    request: String,
    pin: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Order {
    ids: Vec<i64>,
    all: bool,
    file: bool,
    url: String,
    limit: u32,
    video: Option<video::Wish>,
}

impl Order {
    fn which(&self) -> Which {
        match self.all {
            true => Which::All,
            false => Which::Ids(self.ids.clone()),
        }
    }
}

struct Client {
    client: TcpStream,
    queue: Arc<Queue>,
    whom: For,
}

impl Client {
    fn read(&mut self) -> io::Result<Option<Asked>> {
        let began = Instant::now();
        let mut got = Vec::new();
        let mut buffer = [0; 4096];
        let end = loop {
            if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break end + 4;
            }
            if got.len() > LONGEST_HEAD {
                self.say(431, "text/plain", b"")?;
                return Ok(None);
            }
            match self.read_until(began + PATIENCE, &mut buffer)? {
                0 => return Ok(None),
                n => got.extend(&buffer[..n]),
            }
        };
        let head = String::from_utf8_lossy(&got[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let mut asked = Asked {
            method: first.next().unwrap_or_default().into(),
            path: first
                .next()
                .unwrap_or_default()
                .split('?')
                .next()
                .unwrap_or_default()
                .into(),
            range: None,
            key: String::new(),
            user_agent: String::new(),
            host: String::new(),
            origin: None,
            body: got.split_off(end),
        };
        let mut length = 0;
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "range" => asked.range = Some(value.into()),
                "authorization" => asked.key = value.strip_prefix("Bearer ").unwrap_or_default().into(),
                "host" => asked.host = value.into(),
                "origin" => asked.origin = Some(value.into()),
                "user-agent" => asked.user_agent = value.into(),
                "content-length" => length = value.parse().unwrap_or(usize::MAX),
                _ => {}
            }
        }
        if length > LONGEST_BODY {
            self.say(413, "text/plain", b"")?;
            return Ok(None);
        }
        while asked.body.len() < length {
            match self.read_until(began + PATIENCE, &mut buffer)? {
                0 => return Ok(None),
                n => asked.body.extend(&buffer[..n]),
            }
        }
        Ok(Some(asked))
    }

    /// Clients that send a request slowly would otherwise keep others out.
    fn read_until(&mut self, end: Instant, buffer: &mut [u8]) -> io::Result<usize> {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.client.set_read_timeout(Some(left))?;
        self.client.read(buffer)
    }

    fn head(&mut self, status: u16, headers: &str) -> io::Result<()> {
        let words = match status {
            200 => "OK",
            206 => "Partial Content",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            410 => "Gone",
            413 => "Content Too Large",
            416 => "Range Not Satisfiable",
            429 => "Too Many Requests",
            431 => "Request Header Fields Too Large",
            _ => "Service Unavailable",
        };
        let head = format!(
            "HTTP/1.1 {status} {words}\r\nConnection: close\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n{headers}\r\n"
        );
        self.client.write_all(head.as_bytes())
    }

    fn say(&mut self, status: u16, media_type: &str, body: &[u8]) -> io::Result<()> {
        let rules = "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; form-action 'none'";
        let length = body.len();
        self.head(
            status,
            &format!("Content-Type: {media_type}\r\nContent-Length: {length}\r\nContent-Security-Policy: {rules}\r\n"),
        )?;
        self.client.write_all(body)?;
        self.close()
    }

    /// Closes after the client, because closing with unread data would reset the connection.
    fn close(&mut self) -> io::Result<()> {
        self.client.shutdown(Shutdown::Write)?;
        self.client.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut rest = [0; 1024];
        while self.client.read(&mut rest).is_ok_and(|n| n > 0) {}
        Ok(())
    }

    fn json(&mut self, status: u16, value: &Value) -> io::Result<()> {
        self.say(status, "application/json", value.to_string().as_bytes())
    }

    fn serve(mut self) -> io::Result<()> {
        self.client.set_nodelay(true)?;
        self.client.set_write_timeout(Some(Duration::from_secs(600)))?;
        let Some(asked) = self.read()? else { return Ok(()) };
        let is_get = asked.method == "GET" || asked.method == "HEAD";
        let path = asked.path.clone();
        if let Some(rest) = path.strip_prefix("/play/") {
            return match is_get {
                true => self.play(&asked, rest),
                false => self.say(405, "text/plain", b""),
            };
        }
        if self.whom == For::Player {
            return self.say(404, "text/plain", b"");
        }
        if let Some(id) = path.strip_prefix(crew::PATH).filter(|_| is_get) {
            return self.help(id);
        }
        if let Some(what) = path.strip_prefix("/api/") {
            if asked.is_foreign() {
                return self.json(403, &json!({ "error": "other web sites cannot use this" }));
            }
            match what {
                "ask" if asked.method == "POST" => return self.ask(&asked),
                "connect" if asked.method == "POST" => return self.connect(&asked),
                _ => {}
            }
            let Some(token) = self.queue.device(&asked.key) else {
                return self.json(401, &json!({ "error": "wrong key" }));
            };
            let answer = match (is_get, what) {
                (true, "list") => Ok(self.list(&token)),
                (false, _) if asked.method == "POST" => match serde_json::from_slice(&asked.body) {
                    Ok(order) => self.act(what, order),
                    Err(e) => Err(Problem::new(Code::Invalid, e.to_string())),
                },
                _ => Err(Problem::new(Code::NotFound, "unknown request")),
            };
            return match answer {
                Ok(value) => self.json(200, &value),
                Err(p) => {
                    let status = if p.code == Code::NotFound { 404 } else { 400 };
                    self.json(status, &json!({ "error": p.message }))
                }
            };
        }
        if !is_get {
            return self.say(405, "text/plain", b"");
        }
        match path.as_str() {
            "/" => self.say(200, "text/html; charset=utf-8", PAGE.as_bytes()),
            "/app.js" => self.say(200, "text/javascript; charset=utf-8", SCRIPT.as_bytes()),
            "/app.css" => self.say(200, "text/css; charset=utf-8", STYLE.as_bytes()),
            "/icon.png" => self.say(200, "image/png", ICON),
            "/app.webmanifest" => {
                let icon = json!({ "src": "/icon.png", "sizes": "256x256", "type": "image/png" });
                let about = json!({ "name": "QLDM", "display": "standalone", "start_url": "/", "icons": [icon] });
                self.say(200, "application/manifest+json", about.to_string().as_bytes())
            }
            _ => {
                let code = path.strip_prefix("/texts/").and_then(|p| p.strip_suffix(".json"));
                let mut all: Value = serde_json::from_str(TEXTS).unwrap_or_default();
                match code.and_then(|code| all.get_mut(code)).map(Value::take) {
                    Some(texts) => self.json(200, &texts),
                    None => self.say(404, "text/plain", b""),
                }
            }
        }
    }

    /// The connection of a device that helps with a download. From here on it is encrypted.
    fn help(mut self, id: &str) -> io::Result<()> {
        let crew = &self.queue.web().crew;
        let meets = self.queue.web().who_meets(id);
        if meets.is_none() && !crew.knows(id) {
            return self.say(404, "text/plain", b"");
        }
        let answer = "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: qldm-help\r\n\r\n";
        self.client.write_all(answer.as_bytes())?;
        match meets {
            Some((secret, device, name)) => {
                let name = crew.meet(self.client, &secret, device, name)?;
                let _ = self.queue.rename_device(device, &name);
                Ok(())
            }
            None => crew.welcome(id, self.client),
        }
    }

    /// Shows a PIN on this computer for the device that asks.
    fn ask(&mut self, asked: &Asked) -> io::Result<()> {
        let from = self.client.peer_addr()?.ip();
        match self.queue.ask_to_connect(from, &device_name(&asked.user_agent))? {
            Some(request) => self.json(200, &json!({ "request": request })),
            None => self.json(429, &json!({ "error": "not at the moment" })),
        }
    }

    /// Gives a key to a device that sent the PIN.
    fn connect(&mut self, asked: &Asked) -> io::Result<()> {
        let typed: Typed = serde_json::from_slice(&asked.body).unwrap_or_default();
        match self
            .queue
            .connect(&typed.request, &typed.pin, &device_name(&asked.user_agent))?
        {
            Ok(key) => self.json(200, &json!({ "key": key })),
            Err(Attempt::Wrong) => self.json(403, &json!({ "error": "wrong PIN" })),
            Err(_) => self.json(410, &json!({ "error": "the PIN is no longer valid" })),
        }
    }

    fn list(&self, token: &str) -> Value {
        let status = self.queue.status();
        let mut all = self.queue.everything();
        all.sort_by_key(|d| {
            let done = d.state == State::Done;
            let since = if done { -d.finished_at.unwrap_or(d.added_at) } else { 0 };
            (done, d.state != State::Running, since, -d.priority, d.position)
        });
        // The playlists with several downloads, which the page shows as one row
        let mut lists: HashMap<&str, (HashSet<u32>, usize, usize)> = HashMap::new();
        for d in &all {
            if let Some(list) = &d.list {
                let (numbers, count, completed) = lists.entry(&list.url).or_default();
                numbers.insert(list.number);
                *count += 1;
                *completed += usize::from(d.state == State::Done);
            }
        }
        let list_of = |d: &qldm_ipc::Download| {
            let list = d.list.as_ref()?;
            let (numbers, count, completed) = lists.get(list.url.as_str())?;
            (numbers.len() > 1).then(|| {
                json!({
                    "url": list.url, "title": list.title, "number": list.number, "season": list.season,
                    "count": count, "completed": completed,
                })
            })
        };
        let open = all.iter().filter(|d| d.state != State::Done);
        let done = all.iter().filter(|d| d.state == State::Done);
        let shown = |d: &qldm_ipc::Download| {
            let path = d.file.as_ref().and_then(|f| f.file_name());
            let name = path.map(|n| n.to_string_lossy().into_owned()).or(d.title.clone());
            let name = name.unwrap_or_else(|| crate::queue::name_in(&d.url));
            let is_folder = d.torrent.as_ref().is_some_and(|t| t.folder);
            let can_play = match d.state {
                State::Done => is_folder || play::media_type(&name).is_some(),
                State::Running => is_folder || (play::media_type(&name).is_some() && d.video.is_none()),
                _ => false,
            };
            let is_file = d.state == State::Done && !is_folder;
            json!({
                "id": d.id, "name": name, "state": d.state, "done": d.done, "total": d.total, "speed": d.speed,
                "error": d.error, "host": crate::queue::site_of(None, &d.url), "folder": is_folder,
                "at": d.finished_at, "step": d.step, "list": list_of(d),
                "play": can_play.then(|| play_path(token, d.id, None, &name)),
                "get": is_file.then(|| play_path(token, d.id, None, &name) + "/save"),
            })
        };
        let items: Vec<Value> = open.take(MOST_OPEN).chain(done.take(MOST_DONE)).map(shown).collect();
        json!({ "items": items, "speed": status.speed, "limit": self.queue.settings().rate_limit, "name": own_name() })
    }

    fn act(&self, what: &str, order: Order) -> Result<Value, Problem> {
        let queue = &self.queue;
        match what {
            "pause" => queue.pause(&order.which())?,
            "resume" => queue.resume(&order.which())?,
            "remove" => queue.remove(&order.ids, order.file)?,
            "limit" => {
                let change = [("rate_limit".to_owned(), Value::from(order.limit))];
                queue.change_settings(change.into_iter().collect())?;
            }
            "is-video" => return Ok(json!({ "video": video::is_page(&order.url) })),
            "look" => {
                let found = queue.look_up(video::Page {
                    url: order.url,
                    ..Default::default()
                })?;
                return Ok(json!(found));
            }
            "add" => {
                let new = NewDownload {
                    url: order.url,
                    video: order.video,
                    ..Default::default()
                };
                return Ok(json!({ "id": queue.add(new)?.id }));
            }
            _ => return Err(Problem::new(Code::NotFound, "unknown request")),
        }
        Ok(json!({}))
    }

    /// Whether the client has gone. Waits a moment if it has not.
    fn has_left(&mut self) -> bool {
        let pause = Duration::from_millis(40);
        let _ = self.client.set_read_timeout(Some(pause));
        match self.client.peek(&mut [0]) {
            Ok(0) => return true,
            Ok(_) => std::thread::sleep(pause),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return true,
        }
        false
    }

    /// Waits until the file is there, up to 30 seconds.
    fn open(&mut self, id: i64, file: Option<usize>) -> Result<Option<Media>, Problem> {
        let began = Instant::now();
        loop {
            match self.queue.media(id, file)? {
                None if began.elapsed() < Duration::from_secs(30) && !self.has_left() => {}
                media => return Ok(media),
            }
        }
    }

    /// Sends a file: `TOKEN/ID[-FILE]/NAME[/save]`
    fn play(&mut self, asked: &Asked, path: &str) -> io::Result<()> {
        let mut parts = path.split('/');
        let (token, which) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        let (id, file) = which
            .split_once('-')
            .map_or((which, None), |(id, file)| (id, Some(file)));
        let (Ok(id), Ok(file)) = (id.parse(), file.map(str::parse).transpose()) else {
            return self.say(404, "text/plain", b"");
        };
        if !self.queue.web().admits(self.whom, token) {
            return self.say(404, "text/plain", b"");
        }
        let to_save = parts.nth(1) == Some("save");
        let mut media = match self.open(id, file) {
            Ok(Some(media)) => media,
            Ok(None) => return self.say(503, "text/plain", b""),
            Err(p) => return self.say(404, "text/plain; charset=utf-8", p.message.as_bytes()),
        };
        let media_type = play::media_type(&media.name).filter(|_| !to_save);
        // Other files, such as web pages, must not be shown with the rights of the control page.
        let shown = match media_type {
            Some(media_type) => format!("Content-Type: {media_type}\r\n"),
            None => format!(
                "Content-Type: application/octet-stream\r\nContent-Security-Policy: sandbox\r\n\
                 Content-Disposition: attachment; filename*=UTF-8''{}\r\n",
                crate::queue::escaped(&media.name)
            ),
        };
        let range = asked
            .range
            .as_deref()
            .zip(media.size)
            .map(|(r, size)| (range_of(r, size), size));
        let (mut at, end) = match range {
            Some((None, size)) => {
                self.head(416, &format!("Content-Range: bytes */{size}\r\nContent-Length: 0\r\n"))?;
                return self.close();
            }
            Some((Some((first, last)), size)) => {
                let length = last + 1 - first;
                let range = format!("Content-Range: bytes {first}-{last}/{size}\r\nContent-Length: {length}\r\n");
                self.head(206, &format!("{shown}Accept-Ranges: bytes\r\n{range}"))?;
                (first, Some(last + 1))
            }
            None => {
                let length = media
                    .size
                    .map(|s| format!("Accept-Ranges: bytes\r\nContent-Length: {s}\r\n"));
                self.head(200, &format!("{shown}{}", length.unwrap_or_default()))?;
                (0, media.size)
            }
        };
        if asked.method == "HEAD" {
            return self.close();
        }
        let mut buffer = vec![0; 256 * 1024];
        let mut last = Instant::now();
        while end.is_none_or(|end| at < end) {
            if !self.queue.web().admits(self.whom, token) {
                return Ok(());
            }
            let most = end.map_or(buffer.len(), |end| (end - at).min(buffer.len() as u64) as usize);
            match media.read_at(at, &mut buffer[..most]) {
                Ok(Got::Data(n)) => {
                    self.client.write_all(&buffer[..n])?;
                    at += n as u64;
                    last = Instant::now();
                }
                Ok(Got::End) => break,
                Ok(Got::Nothing) if last.elapsed() > Duration::from_secs(300) || self.has_left() => return Ok(()),
                Ok(Got::Nothing) => {}
                // The file was moved or the torrent started again.
                Err(_) if last.elapsed() < Duration::from_secs(30) && !self.has_left() => {
                    if let Ok(Some(new)) = self.queue.media(id, file)
                        && new.size == media.size
                    {
                        media = new;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        self.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(range_of("bytes=0-", 10), Some((0, 9)));
        assert_eq!(range_of("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(range_of("bytes=2-400", 10), Some((2, 9)));
        assert_eq!(range_of("bytes=-3", 10), Some((7, 9)));
        assert_eq!(range_of("bytes=-30", 10), Some((0, 9)));
        for bad in [
            "bytes=10-",
            "bytes=4-2",
            "bytes=-",
            "bytes=a-b",
            "lines=0-1",
            "bytes=-0",
        ] {
            assert_eq!(range_of(bad, 10), None, "{bad}");
        }
        assert_eq!(range_of("bytes=0-", 0), None);
    }

    #[test]
    fn a_pin_is_for_the_device_that_asked() {
        let web = Web::new(Vec::new(), Partners::default()).unwrap();
        let ip = |n: usize| IpAddr::from([192, 168, 1, n as u8]);
        let ask = |n| web.ask(ip(n), "iPhone, Safari").unwrap();
        let pin = || web.visitor().unwrap().pin;
        assert!(web.visitor().is_none());
        assert_eq!(web.enter("", ""), Attempt::Over);

        let phone = ask(1).unwrap();
        let shown = web.visitor().unwrap();
        assert!(shown.pin.len() == 6 && shown.pin.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!((&*shown.name, &*shown.address), ("iPhone, Safari", "192.168.1.1"));
        assert!(ask(2).is_none(), "one after the other");
        assert_eq!(web.enter("", &pin()), Attempt::Over, "the PIN alone is useless");
        assert_eq!(web.enter(&phone, ""), Attempt::Wrong);
        assert_eq!(web.enter(&phone, &pin()), Attempt::Right);
        assert_eq!(web.enter(&phone, &shown.pin), Attempt::Over, "it was used");

        let old = ask(1).unwrap();
        let new = ask(1).unwrap();
        assert_eq!(web.enter(&old, &pin()), Attempt::Over, "it was replaced");
        assert_eq!(web.enter(&new, &pin()), Attempt::Right);

        let late = ask(2).unwrap();
        let known = pin();
        web.door.lock().unwrap().guest.as_mut().unwrap().shown.until = now();
        assert!(web.visitor().is_none());
        assert_eq!(web.enter(&late, &known), Attempt::Over, "it is too old");
    }

    #[test]
    fn a_pin_cannot_be_guessed() {
        let web = Web::new(Vec::new(), Partners::default()).unwrap();
        let ip = |n: usize| IpAddr::from([192, 168, 1, n as u8]);
        let ask = |n| web.ask(ip(n), "").unwrap();
        // A new PIN does not give new attempts.
        for n in 1..MOST_WRONG.0 {
            assert_eq!(web.enter(&ask(1).unwrap(), "x"), Attempt::Wrong, "{n}");
        }
        let last = ask(1).unwrap();
        assert_eq!(web.enter(&last, "x"), Attempt::Over);
        assert!(web.visitor().is_none() && ask(1).is_none());
        for n in 2..=MOST_WRONG.1 / MOST_WRONG.0 {
            let request = ask(n).unwrap();
            for _ in 0..MOST_WRONG.0 {
                web.enter(&request, "x");
            }
        }
        assert!(ask(99).is_none(), "too many attempts from all");
        web.door.lock().unwrap().did.iter_mut().for_each(|d| d.2 -= MEMORY);
        assert!(ask(1).is_some(), "after a while");
    }

    #[test]
    fn a_rejected_device_has_to_wait() {
        let web = Web::new(Vec::new(), Partners::default()).unwrap();
        let ip = |n: usize| IpAddr::from([192, 168, 1, n as u8]);
        let ask = |n| web.ask(ip(n), "").unwrap();
        let request = ask(1).unwrap();
        let shown = web.visitor().unwrap();
        web.reject(shown.id - 1);
        assert!(web.visitor().is_some(), "this was another one");
        web.reject(shown.id);
        assert_eq!(web.enter(&request, &shown.pin), Attempt::Over);
        assert!(ask(1).is_none() && ask(2).is_some());
        web.reject(web.visitor().unwrap().id);
        (0..MOST_ASKED.0).for_each(|_| assert!(ask(3).is_some()));
        assert!(ask(3).is_none(), "too many requests");
    }

    #[test]
    fn requests_of_other_web_sites() {
        let asked = |origin: Option<&str>| Asked {
            method: "POST".into(),
            path: "/api/ask".into(),
            range: None,
            key: String::new(),
            user_agent: String::new(),
            host: "192.168.1.20:8130".into(),
            origin: origin.map(Into::into),
            body: Vec::new(),
        };
        assert!(!asked(None).is_foreign() && !asked(Some("http://192.168.1.20:8130")).is_foreign());
        for other in ["https://example.org", "null", "http://192.168.1.20", ""] {
            assert!(asked(Some(other)).is_foreign(), "{other}");
        }
    }

    #[test]
    fn names_of_devices() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Mobile/15E148 Safari/604.1";
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0";
        let android = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36";
        assert_eq!(device_name(iphone), "iPhone, Safari");
        assert_eq!(device_name(edge), "Windows, Edge");
        assert_eq!(device_name(android), "Android, Chrome");
        assert_eq!(device_name("QLDM (Android)"), "Android, QLDM");
        assert_eq!(device_name("<b>"), "");
    }

    #[test]
    fn keys_are_long_and_different() {
        let (a, b) = (new_key().unwrap(), new_key().unwrap());
        assert!(a.len() == 22 && a != b && is_same(&a, &a.clone()) && !is_same(&a, &b) && !is_same("", ""));
    }
}
