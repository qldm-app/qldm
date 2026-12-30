//! A small HTTP server: it sends files to players on this computer, and the control page to other devices.
//!
//! The server for players accepts connections from this computer only. The control page needs a key, which a device
//! receives for the PIN shown on this computer. The browser does not send it with requests of other web sites.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qldm_ipc::{Code, Device, Devices, NewDownload, Pin, Problem, State, Which, play, video};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::media::{Got, Media};
use crate::queue::Queue;
use crate::store::now;

const MOST_CLIENTS: usize = 64;
const LONGEST_HEAD: usize = 16 * 1024;
const LONGEST_BODY: usize = 256 * 1024;
/// The control page lists only this many completed downloads.
const MOST_DONE: usize = 100;
const MOST_OPEN: usize = 300;
/// How long a PIN is valid, in seconds
const PIN_TIME: i64 = 300;
/// After this number of wrong PINs from one address, or from all, the PIN cannot be guessed anymore.
const MOST_WRONG: (usize, usize) = (5, 20);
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

struct Pairing {
    pin: Pin,
    /// Where wrong PINs came from
    wrong: Vec<IpAddr>,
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
    pairing: Mutex<Option<Pairing>>,
    connected: Mutex<Vec<Connected>>,
    clients: Arc<AtomicUsize>,
}

#[derive(Clone, Copy, PartialEq)]
enum For {
    Player,
    Remote,
}

impl Web {
    pub fn new(devices: Vec<(Device, String)>) -> io::Result<Web> {
        let web = Web {
            token: new_key()?,
            player: Mutex::default(),
            remote: Mutex::default(),
            pairing: Mutex::default(),
            connected: Mutex::default(),
            clients: Arc::default(),
        };
        for (device, key) in devices {
            web.add_device(device, key)?;
        }
        Ok(web)
    }

    /// Creates a PIN, which replaces the previous one.
    pub fn new_pin(&self) -> io::Result<()> {
        let pin = Pin {
            pin: six_digits()?,
            until: now() + PIN_TIME,
        };
        *self.pairing.lock().unwrap() = Some(Pairing { pin, wrong: Vec::new() });
        Ok(())
    }

    /// Whether this is the current PIN, which is used up then.
    pub fn takes_pin(&self, pin: &str, from: IpAddr) -> bool {
        let mut pairing = self.pairing.lock().unwrap();
        let Some(now) = pairing.as_mut().filter(|p| p.pin.until > now()) else {
            return false;
        };
        if now.wrong.iter().filter(|ip| **ip == from).count() >= MOST_WRONG.0 {
            return false;
        }
        let is_right = is_same(pin, &now.pin.pin);
        now.wrong.push(from);
        if is_right || now.wrong.len() >= MOST_WRONG.1 {
            *pairing = None;
        }
        is_right
    }

    pub fn devices(&self) -> Devices {
        let pairing = self.pairing.lock().unwrap();
        let pin = pairing.as_ref().map(|p| p.pin.clone()).filter(|p| p.until > now());
        let connected = self.connected.lock().unwrap();
        Devices {
            pin,
            connected: connected.iter().map(|c| c.device.clone()).collect(),
        }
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
            *player = Some(self.listen(queue, For::Player, Ipv4Addr::LOCALHOST, 0)?);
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
        *self.pairing.lock().unwrap() = None;
        if let Some(port) = port {
            let is_used =
                |e: &io::Error| matches!(e.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied);
            // Tests use only this computer, for which Windows asks no permission.
            let address = std::env::var("QLDM_REMOTE_ADDRESS").ok().and_then(|a| a.parse().ok());
            let address = address.unwrap_or(Ipv4Addr::UNSPECIFIED);
            // The previous server may not have closed the port yet.
            for wait in [100, 400, 0] {
                *remote = match self.listen(queue, For::Remote, address, port) {
                    Ok(server) => return *remote = (Some(server), None),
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

    fn listen(&self, queue: &Arc<Queue>, whom: For, address: Ipv4Addr, port: u16) -> io::Result<Server> {
        let listener = TcpListener::bind((address, port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let (queue, clients, stopped) = (Arc::downgrade(queue), self.clients.clone(), stop.clone());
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
    body: Vec<u8>,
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

#[derive(Deserialize)]
struct Typed {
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
        self.client.set_read_timeout(Some(Duration::from_secs(15)))?;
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
            match self.client.read(&mut buffer)? {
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
            match self.client.read(&mut buffer)? {
                0 => return Ok(None),
                n => asked.body.extend(&buffer[..n]),
            }
        }
        Ok(Some(asked))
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
            413 => "Content Too Large",
            416 => "Range Not Satisfiable",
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
        if let Some(what) = path.strip_prefix("/api/") {
            if what == "connect" && asked.method == "POST" {
                return self.connect(&asked);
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

    /// Gives a key to a device that sent the PIN.
    fn connect(&mut self, asked: &Asked) -> io::Result<()> {
        let from = self.client.peer_addr()?.ip();
        let typed = serde_json::from_slice(&asked.body).map_or(String::new(), |t: Typed| t.pin);
        match self.queue.connect(&typed, from, &device_name(&asked.user_agent))? {
            Some(key) => self.json(200, &json!({ "key": key })),
            None => self.json(403, &json!({ "error": "wrong PIN" })),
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
                "at": d.finished_at, "step": d.step,
                "play": can_play.then(|| play_path(token, d.id, None, &name)),
                "get": is_file.then(|| play_path(token, d.id, None, &name) + "/save"),
            })
        };
        let items: Vec<Value> = open.take(MOST_OPEN).chain(done.take(MOST_DONE)).map(shown).collect();
        json!({ "items": items, "speed": status.speed, "limit": self.queue.settings().rate_limit })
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
    fn a_pin_works_once_and_cannot_be_guessed() {
        let web = Web::new(Vec::new()).unwrap();
        let ip = |n| IpAddr::from([192, 168, 1, n]);
        let pin = || {
            web.new_pin().unwrap();
            web.devices().pin.unwrap().pin
        };
        assert!(!web.takes_pin("", ip(1)) && web.devices().pin.is_none());
        let first = pin();
        assert!(first.len() == 6 && first.bytes().all(|b| b.is_ascii_digit()));
        assert!(!web.takes_pin("", ip(1)) && web.takes_pin(&first, ip(1)));
        assert!(!web.takes_pin(&first, ip(1)), "it was used");

        let second = pin();
        assert!(!web.takes_pin("wrong", ip(1)));
        let third = pin();
        assert!(second == third || !web.takes_pin(&second, ip(1)), "it was replaced");

        let pin = pin();
        (0..MOST_WRONG.0).for_each(|_| assert!(!web.takes_pin("wrong", ip(1))));
        assert!(!web.takes_pin(&pin, ip(1)), "too many attempts from one address");
        assert!(web.takes_pin(&pin, ip(2)), "others can still use it");

        web.new_pin().unwrap();
        for n in 0..MOST_WRONG.1 {
            assert!(web.devices().pin.is_some());
            web.takes_pin("wrong", ip(n as u8));
        }
        assert!(web.devices().pin.is_none(), "too many attempts from all");

        web.new_pin().unwrap();
        let pin = {
            let mut pairing = web.pairing.lock().unwrap();
            let pin = &mut pairing.as_mut().unwrap().pin;
            pin.until = now();
            pin.pin.clone()
        };
        assert!(
            web.devices().pin.is_none() && !web.takes_pin(&pin, ip(1)),
            "it is too old"
        );
    }

    #[test]
    fn names_of_devices() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Mobile/15E148 Safari/604.1";
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0";
        let android = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36";
        assert_eq!(device_name(iphone), "iPhone, Safari");
        assert_eq!(device_name(edge), "Windows, Edge");
        assert_eq!(device_name(android), "Android, Chrome");
        assert_eq!(device_name("<b>"), "");
    }

    #[test]
    fn keys_are_long_and_different() {
        let (a, b) = (new_key().unwrap(), new_key().unwrap());
        assert!(a.len() == 22 && a != b && is_same(&a, &a.clone()) && !is_same(&a, &b) && !is_same("", ""));
    }
}
