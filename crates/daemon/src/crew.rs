//! Cooperative downloads between devices in the same network.
//!
//! The device with the download invites others. A helper opens several connections to it: one on which it learns what to
//! load, and others that wait for orders. An order is a range of the file. The helper requests it from the server and
//! passes the data on while it arrives, without saving it.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use qldm_engine::{Helper, Relay, Route, Source, Unhelped};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::channel::{Channel, MOST, Side};
use crate::partners::{Partners, Tie};

/// The path of the request that becomes an encrypted connection
pub const PATH: &str = "/help/";
/// Most of the devices that help with one download
const MOST_HELPERS: usize = 8;
/// The connections of a helper: first, waiting for the next order, and in total
const FIRST: usize = 8;
const SPARE: usize = 2;
const MOST_LINES: usize = 20;
/// The device with the download sends something this often on each connection that waits. A connection without it is
/// dead, for example after an interruption of the Wi-Fi, and is replaced.
const BEAT: Duration = Duration::from_secs(3);
const SILENCE: Duration = Duration::from_secs(8);
/// How long a helper may be silent
pub const PATIENCE: Duration = Duration::from_secs(10);
/// How long a helper tries to reach the other device again
const TRIES_FOR: Duration = Duration::from_secs(300);

/// The kinds of messages
pub const TEXT: u8 = 0;
pub const DATA: u8 = 1;
const END: u8 = 2;
const FAILED: u8 = 3;

/// The first message of a helper on each connection
#[derive(Default, Serialize, Deserialize)]
pub struct Hello {
    /// A random text that identifies the device in this download
    pub device: String,
    pub name: String,
    /// Whether this connection waits for orders
    pub waits: bool,
    /// The keys of the devices that it knows
    pub known: Vec<String>,
    /// The permanent ID of the device, see `Partners::own`
    pub from: String,
}

/// What a helper loads
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub name: String,
    pub url: String,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    /// The help of this device is not wanted anymore.
    pub is_over: bool,
}

/// The size of the file, or why the helper cannot load it
#[derive(Serialize, Deserialize)]
enum Found {
    Size(u64),
    Not(String),
}

#[derive(Serialize, Deserialize)]
struct Order {
    from: u64,
    to: u64,
}

#[derive(Serialize, Deserialize)]
struct Failure {
    why: String,
    is_full: bool,
}

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

pub fn tell(channel: &mut Channel, what: &impl Serialize) -> io::Result<()> {
    channel.send(TEXT, &serde_json::to_vec(what)?)
}

fn hear<T: DeserializeOwned>(channel: &mut Channel) -> io::Result<T> {
    match channel.receive()? {
        (TEXT, text) => Ok(serde_json::from_slice(text)?),
        _ => Err(wrong("unexpected message")),
    }
}

/// A download for which other devices are invited
struct Invitation {
    secret: String,
    task: Task,
    helpers: Vec<Arc<Far>>,
    /// The random texts of the devices that the user has removed
    dismissed: Vec<String>,
    hire: Arc<dyn Fn(Arc<dyn Helper>) + Send + Sync>,
}

#[derive(Clone)]
pub struct Crew {
    /// The invitations of this device, by their public names
    open: Arc<Mutex<HashMap<String, Invitation>>>,
    pub partners: Arc<Partners>,
}

/// An invitation that ends when it is dropped. The helpers learn it from their closed connections.
pub struct Open {
    crew: Crew,
    id: String,
    secret: String,
}

impl Open {
    /// The end of the link for other devices
    pub fn invitation(&self) -> String {
        format!("{PATH}{}#{}", self.id, self.secret)
    }

    /// Ends the help of one device. It can come back with a new invitation.
    pub fn dismiss(&self, peer: &str) {
        let mut all = self.crew.open.lock().unwrap();
        let Some(invitation) = all.get_mut(&self.id) else {
            return;
        };
        for helper in invitation.helpers.iter().filter(|h| h.peer == peer) {
            invitation.dismissed.push(helper.device.clone());
            helper.close();
        }
    }

    /// The known devices that are helping at the moment
    pub fn active(&self) -> Vec<i64> {
        let all = self.crew.open.lock().unwrap();
        let helpers = all.get(&self.id).into_iter().flat_map(|i| &i.helpers);
        let active = helpers.filter(|h| h.main.lock().unwrap().is_some());
        active.filter_map(|h| self.crew.partners.with_peer(&h.peer)).collect()
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let ended = self.crew.open.lock().unwrap().remove(&self.id);
        self.crew.partners.withdraw(&self.invitation());
        for helper in ended.into_iter().flat_map(|i| i.helpers) {
            helper.close();
        }
    }
}

impl Crew {
    pub fn new(partners: Partners) -> Crew {
        Crew {
            open: Arc::default(),
            partners: Arc::new(partners),
        }
    }

    /// Invites devices. `hire` receives each one that comes.
    pub fn invite(&self, task: Task, hire: impl Fn(Arc<dyn Helper>) + Send + Sync + 'static) -> io::Result<Open> {
        let (id, secret) = (crate::web::new_key()?, crate::web::new_key()?);
        let invitation = Invitation {
            secret: secret.clone(),
            task,
            helpers: Vec::new(),
            dismissed: Vec::new(),
            hire: Arc::new(hire),
        };
        self.open.lock().unwrap().insert(id.clone(), invitation);
        let crew = self.clone();
        Ok(Open { crew, id, secret })
    }

    /// Whether the address of a request names an invitation, or the connection of a known device
    pub fn knows(&self, id: &str) -> bool {
        self.open.lock().unwrap().contains_key(id) || self.partners.knows(id)
    }

    /// Remembers a device that controls this one, so that it can be invited, and returns its name. Both know `secret`.
    /// `device` is its number among those that can control this one.
    pub fn meet(&self, stream: TcpStream, secret: &str, device: i64, name: Option<String>) -> io::Result<String> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut channel = Channel::new(stream, secret, Side::Host)?;
        let hello: Hello = hear(&mut channel)?;
        if hello.from == self.partners.own {
            return Err(io::Error::other("this is the address of this device"));
        }
        let name = name.unwrap_or(hello.name);
        let tie = self.partners.tie_with(&name, &hello.known, &hello.from)?;
        for bond in self.partners.show() {
            if self.partners.id(&tie.key) == Some(bond.id) {
                self.partners.change(bond.id, &name, Some(device))?;
            } else if bond.device == Some(device) {
                // It was added again.
                self.partners.forget(bond.id)?;
            }
        }
        tell(&mut channel, &tie)?;
        Ok(name)
    }

    /// Takes over the connection of a helper.
    pub fn welcome(&self, id: &str, stream: TcpStream) -> io::Result<()> {
        let invited = self.open.lock().unwrap().get(id).map(|i| i.secret.clone());
        let is_partner = invited.is_none();
        let secret = invited.or_else(|| self.partners.secret(id));
        let secret = secret.ok_or(io::ErrorKind::NotFound)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut channel = Channel::new(stream, &secret, Side::Host)?;
        let hello: Hello = hear(&mut channel)?;
        if hello.from == self.partners.own {
            return Err(io::Error::other("this is the address of this device"));
        }
        if is_partner {
            self.partners.take_line(id.into(), channel);
            return Ok(());
        }
        if hello.waits {
            let all = self.open.lock().unwrap();
            let helper = all
                .get(id)
                .and_then(|i| i.helpers.iter().find(|h| h.device == hello.device));
            return helper.ok_or(io::ErrorKind::NotFound)?.add(channel);
        }
        let task = self
            .open
            .lock()
            .unwrap()
            .get(id)
            .map(|i| match i.dismissed.contains(&hello.device) {
                true => Task {
                    is_over: true,
                    ..Task::default()
                },
                false => i.task.clone(),
            });
        let task = task.ok_or(io::ErrorKind::NotFound)?;
        tell(&mut channel, &task)?;
        if task.is_over {
            return Ok(());
        }
        // The helper asks the server first.
        channel.stream().set_read_timeout(Some(Duration::from_secs(60)))?;
        let size = match hear(&mut channel)? {
            Found::Size(size) => size,
            Found::Not(why) => return Err(io::Error::other(why)),
        };
        let tie = self.partners.tie_with(&hello.name, &hello.known, &hello.from)?;
        let helper = Arc::new_cyclic(|own| Far {
            own: own.clone(),
            device: hello.device,
            name: hello.name.chars().take(100).collect(),
            peer: hello.from,
            size,
            main: Mutex::new(Some(channel)),
            free: Mutex::default(),
            came: Condvar::new(),
            lines: AtomicUsize::new(0),
        });
        // Now it can open the connections that wait for orders.
        if let Some(main) = helper.main.lock().unwrap().as_mut() {
            tell(main, &tie)?;
        }
        let mut all = self.open.lock().unwrap();
        let invitation = all.get_mut(id).ok_or(io::ErrorKind::NotFound)?;
        let before = invitation.helpers.iter().position(|h| h.peer == helper.peer);
        match before {
            Some(i) => std::mem::replace(&mut invitation.helpers[i], helper.clone()).close(),
            None if invitation.helpers.len() < MOST_HELPERS => invitation.helpers.push(helper.clone()),
            None => return Err(io::Error::other("too many devices help already")),
        }
        // Still locked, so that of two connections of a device, the download gets the same one.
        (invitation.hire)(helper.clone());
        drop(all);
        let helper = Arc::downgrade(&helper);
        thread::spawn(move || {
            while let Some(far) = helper.upgrade() {
                if !far.beat() {
                    return far.close();
                }
                drop(far);
                thread::sleep(BEAT);
            }
        });
        Ok(())
    }
}

/// A helper, seen from the device with the download
struct Far {
    own: Weak<Far>,
    /// The random text of its first message
    device: String,
    name: String,
    /// The permanent ID of the device
    peer: String,
    size: u64,
    /// Open as long as the help is wanted
    main: Mutex<Option<Channel>>,
    free: Mutex<Vec<Channel>>,
    came: Condvar,
    lines: AtomicUsize,
}

impl Far {
    fn add(&self, channel: Channel) -> io::Result<()> {
        if self.main.lock().unwrap().is_none() {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        self.lines.fetch_add(1, SeqCst);
        let mut free = self.free.lock().unwrap();
        // The oldest ones are dead if the other device needs so many new ones.
        let extra = (free.len() + 1).saturating_sub(MOST_LINES);
        free.drain(..extra);
        free.push(channel);
        drop(free);
        self.came.notify_one();
        Ok(())
    }

    /// Shows the device that its connections are alive. Returns false if the main one is not.
    fn beat(&self) -> bool {
        let alive = |channel: &mut Channel| channel.send(DATA, &[]).is_ok();
        if !self.main.lock().unwrap().as_mut().is_some_and(alive) {
            return false;
        }
        self.free.lock().unwrap().retain_mut(alive);
        true
    }

    fn close(&self) {
        *self.main.lock().unwrap() = None;
        self.free.lock().unwrap().clear();
        self.came.notify_all();
    }

    /// A connection that waits for an order
    fn take(&self) -> Option<Channel> {
        let until = Instant::now() + PATIENCE;
        let mut free = self.free.lock().unwrap();
        loop {
            if let Some(channel) = free.pop() {
                return Some(channel);
            }
            self.main.lock().unwrap().as_ref()?;
            let left = until.checked_duration_since(Instant::now())?;
            free = self.came.wait_timeout(free, left).unwrap().0;
        }
    }
}

fn lost(why: impl ToString) -> Unhelped {
    Unhelped {
        why: why.to_string(),
        is_full: false,
    }
}

impl Helper for Far {
    /// The same each time the device comes back
    fn id(&self) -> &str {
        &self.peer
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn find(&self) -> Result<u64, Unhelped> {
        Ok(self.size)
    }

    fn fetch(&self, from: u64, to: u64) -> Result<Box<dyn Read + Send>, Unhelped> {
        loop {
            let mut channel = self.take().ok_or_else(|| lost("the device does not answer"))?;
            let first = tell(&mut channel, &Order { from, to }).and_then(|()| {
                let (mark, data) = channel.receive()?;
                Ok((mark, data.to_vec()))
            });
            match first {
                // A connection that was closed while it waited. Another one may work.
                Err(e) if e.kind() != io::ErrorKind::WouldBlock && e.kind() != io::ErrorKind::TimedOut => {}
                Err(_) => return Err(lost("the device does not answer")),
                Ok((DATA, data)) => {
                    return Ok(Box::new(Stream {
                        from: self.own.clone(),
                        channel: Some(channel),
                        data,
                        at: 0,
                    }));
                }
                Ok((FAILED, data)) => {
                    let failure: Failure = serde_json::from_slice(&data).map_err(lost)?;
                    self.free.lock().unwrap().push(channel);
                    return Err(Unhelped {
                        why: failure.why,
                        is_full: failure.is_full,
                    });
                }
                Ok(_) => return Err(lost("unexpected message")),
            }
        }
    }
}

/// The data of an order. The connection is closed if it is not read to the end.
struct Stream {
    from: Weak<Far>,
    channel: Option<Channel>,
    data: Vec<u8>,
    at: usize,
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.data.len() {
            let Some(channel) = self.channel.as_mut() else {
                return Ok(0);
            };
            match channel.receive()? {
                (DATA, data) => {
                    self.data.clear();
                    self.data.extend(data);
                    self.at = 0;
                }
                (END, _) => {
                    if let (Some(far), Some(channel)) = (self.from.upgrade(), self.channel.take()) {
                        far.free.lock().unwrap().push(channel);
                        far.came.notify_one();
                    }
                    return Ok(0);
                }
                _ => return Err(wrong("the device could not load the whole part")),
            }
        }
        let n = buf.len().min(self.data.len() - self.at);
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Where a helper finds the download
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// Name or IP address with the port
    pub address: String,
    pub id: String,
    pub secret: String,
}

/// Whether the address is one of a local network or a VPN between devices. A web page can contain links to any other one.
/// Some networks give public addresses to all devices. There, those close to one of this device (`own`) count.
fn is_near(address: IpAddr, own: impl FnOnce() -> Vec<Ipv4Addr>) -> bool {
    match address {
        IpAddr::V4(a) => {
            let is_of_vpn = a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64;
            a.is_private() || a.is_loopback() || a.is_link_local() || is_of_vpn || {
                let is_same_network = |own: &Ipv4Addr| !own.is_private() && own.octets()[..2] == a.octets()[..2];
                own().iter().any(is_same_network)
            }
        }
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local(),
    }
}

impl Place {
    pub fn read(link: &str) -> Option<Place> {
        let (address, rest) = link.trim().strip_prefix("qldm://")?.split_once(PATH)?;
        let (id, secret) = rest.split_once('#')?;
        let is_plain =
            |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        let is_address = address
            .parse::<SocketAddr>()
            .is_ok_and(|a| is_near(a.ip(), crate::search::own_addresses));
        (is_address && is_plain(id) && is_plain(secret)).then(|| Place {
            address: address.into(),
            id: id.into(),
            secret: secret.into(),
        })
    }

    pub fn call(&self, hello: &Hello) -> io::Result<Channel> {
        let address = self.address.parse().map_err(io::Error::other)?;
        self.enter(TcpStream::connect_timeout(&address, Duration::from_secs(5))?, hello)
    }

    pub fn enter(&self, mut stream: TcpStream, hello: &Hello) -> io::Result<Channel> {
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let (address, id) = (&self.address, &self.id);
        let ask =
            format!("GET {PATH}{id} HTTP/1.1\r\nHost: {address}\r\nConnection: Upgrade\r\nUpgrade: qldm-help\r\n\r\n");
        stream.write_all(ask.as_bytes())?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            if head.len() > 2048 {
                return Err(wrong("the other device gave no valid answer"));
            }
            stream.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        if head.starts_with(b"HTTP/1.1 404") {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the download needs no help anymore",
            ));
        }
        if !head.starts_with(b"HTTP/1.1 101") {
            return Err(wrong("the other device does not accept help"));
        }
        let mut channel = Channel::new(stream, &self.secret, Side::Caller)?;
        tell(&mut channel, hello)?;
        Ok(channel)
    }
}

/// Introduces this device to one that it controls, which can then invite it. `key` is what it received for the PIN.
pub fn meet(partners: &Arc<Partners>, address: &str, key: &str) -> io::Result<i64> {
    let secret = crate::web::hash(key);
    let place = Place {
        address: address.into(),
        id: crate::web::meeting(&secret),
        secret,
    };
    let mut channel = place.call(&Hello {
        name: partners.name.clone(),
        known: partners.keys(),
        from: partners.own.clone(),
        ..Hello::default()
    })?;
    partners.remember(address, hear(&mut channel)?)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Helping {
    Connecting,
    /// Loads parts for the other device
    Active,
    /// The download is completed, or the invitation was withdrawn.
    Over,
    Failed(String),
}

/// The help of this device with a download of another one
pub struct Help {
    place: Place,
    /// The permanent ID of the other device, after the first connection
    peer: Mutex<String>,
    device: String,
    partners: Arc<Partners>,
    /// The mobile network, if the parts are loaded over it. The other device is still reached over the local one.
    way: Option<Arc<dyn Route>>,
    task: Mutex<Task>,
    state: Mutex<Helping>,
    relay: Mutex<Option<Arc<Relay>>>,
    sent: AtomicU64,
    lines: AtomicUsize,
    idle: AtomicUsize,
    stop: AtomicBool,
}

impl Help {
    pub fn start(place: Place, partners: Arc<Partners>, way: Option<Arc<dyn Route>>) -> io::Result<Arc<Help>> {
        let help = Arc::new(Help {
            place,
            peer: Mutex::default(),
            device: crate::web::new_key()?,
            partners,
            way,
            task: Mutex::default(),
            state: Mutex::new(Helping::Connecting),
            relay: Mutex::default(),
            sent: AtomicU64::new(0),
            lines: AtomicUsize::new(0),
            idle: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let own = help.clone();
        thread::spawn(move || {
            let end = own.run();
            own.stop.store(true, SeqCst);
            *own.state.lock().unwrap() = end;
        });
        Ok(help)
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    pub fn is_over_mobile(&self) -> bool {
        self.way.is_some()
    }

    pub fn is_over(&self) -> bool {
        matches!(self.state(), Helping::Over | Helping::Failed(_))
    }

    pub fn state(&self) -> Helping {
        self.state.lock().unwrap().clone()
    }

    pub fn task(&self) -> Task {
        self.task.lock().unwrap().clone()
    }

    /// The bytes that were passed on
    pub fn sent(&self) -> u64 {
        self.sent.load(SeqCst)
    }

    pub fn stop(&self) {
        self.stop.store(true, SeqCst);
    }

    fn hello(&self, waits: bool) -> Hello {
        Hello {
            device: self.device.clone(),
            name: self.partners.name.clone(),
            waits,
            known: if waits { Vec::new() } else { self.partners.keys() },
            from: self.partners.own.clone(),
        }
    }

    /// Helps until the download is completed, and connects again after an interruption.
    fn run(self: &Arc<Help>) -> Helping {
        let mut since = Instant::now();
        loop {
            match self.join() {
                Ok(mut main) => {
                    *self.state.lock().unwrap() = Helping::Active;
                    for _ in 0..FIRST {
                        self.open_line();
                    }
                    // The other device closes it when the help is over.
                    let _ = main.stream().set_read_timeout(Some(Duration::from_millis(500)));
                    let mut heard = Instant::now();
                    while !self.stop.load(SeqCst) && heard.elapsed() < SILENCE {
                        match main.stream().peek(&mut [0]) {
                            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                            Ok(n) if n > 0 && main.receive().is_ok() => heard = Instant::now(),
                            _ => break,
                        }
                    }
                    *self.state.lock().unwrap() = Helping::Connecting;
                    since = Instant::now();
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Helping::Over,
                Err(e) if e.kind() == io::ErrorKind::Other => return Helping::Failed(e.to_string()),
                // After a change of the network, another device can have the old address.
                Err(e) if e.kind() == io::ErrorKind::InvalidData && self.peer.lock().unwrap().is_empty() => {
                    return Helping::Failed(e.to_string());
                }
                Err(e) if since.elapsed() > TRIES_FOR => return Helping::Failed(e.to_string()),
                Err(_) => {}
            }
            if self.stop.load(SeqCst) {
                return Helping::Over;
            }
            thread::sleep(Duration::from_secs(1));
            if self.stop.load(SeqCst) {
                return Helping::Over;
            }
        }
    }

    /// The link has the address at which the other device was first. It can be in another network by now.
    fn call(&self, hello: &Hello) -> io::Result<Channel> {
        let peer = self.peer.lock().unwrap().clone();
        match self.partners.address_of(&peer) {
            Some(address) => Place {
                address,
                ..self.place.clone()
            }
            .call(hello),
            None => self.place.call(hello),
        }
    }

    fn join(&self) -> io::Result<Channel> {
        let mut channel = self.call(&self.hello(false))?;
        let task: Task = hear(&mut channel)?;
        if task.is_over {
            return Err(io::ErrorKind::NotFound.into());
        }
        let source = Source {
            url: task.url.clone(),
            referer: task.referer.clone(),
            user_agent: task.user_agent.clone(),
            headers: task.headers.clone(),
            ..Source::default()
        };
        *self.task.lock().unwrap() = task;
        // Only the web. Another device must not make this one read from elsewhere.
        if !source.url.starts_with("http://") && !source.url.starts_with("https://") {
            return Err(io::Error::other("the address is not supported"));
        }
        match Relay::open(source, self.way.clone()) {
            Ok(relay) => {
                tell(&mut channel, &Found::Size(relay.size()))?;
                *self.relay.lock().unwrap() = Some(Arc::new(relay));
            }
            Err(e) => {
                tell(&mut channel, &Found::Not(e.why.clone()))?;
                return Err(io::Error::other(e.why));
            }
        }
        let tie: Tie = hear(&mut channel)?;
        self.peer.lock().unwrap().clone_from(&tie.peer);
        let address = channel.stream().peer_addr()?.to_string();
        // The help does not depend on it.
        let _ = self.partners.remember(&address, tie);
        Ok(channel)
    }

    /// Opens a connection that waits for orders.
    fn open_line(self: &Arc<Help>) {
        if self.lines.fetch_add(1, SeqCst) >= MOST_LINES {
            self.lines.fetch_sub(1, SeqCst);
            return;
        }
        let own = self.clone();
        thread::spawn(move || {
            if let Ok(channel) = own.call(&own.hello(true)) {
                let _ = own.serve(channel);
            }
            own.lines.fetch_sub(1, SeqCst);
            if own.state() == Helping::Active && own.idle.load(SeqCst) < SPARE {
                own.open_line();
            }
        });
    }

    fn serve(self: &Arc<Help>, mut channel: Channel) -> io::Result<()> {
        loop {
            self.idle.fetch_add(1, SeqCst);
            let order = self.order(&mut channel);
            let idle = self.idle.fetch_sub(1, SeqCst) - 1;
            let order = order?;
            if idle < SPARE {
                self.open_line();
            }
            let relay = self.relay.lock().unwrap().clone().ok_or(io::ErrorKind::NotFound)?;
            if order.from >= order.to || order.to > relay.size() {
                return Err(wrong("the part is outside of the file"));
            }
            match relay.fetch(order.from, order.to) {
                Ok(body) => self.pass_on(&mut channel, body, order.to - order.from)?,
                Err(Unhelped { why, is_full }) => {
                    channel.send(FAILED, &serde_json::to_vec(&Failure { why, is_full })?)?;
                }
            }
        }
    }

    /// Waits for the next order.
    fn order(&self, channel: &mut Channel) -> io::Result<Order> {
        loop {
            self.wait(channel)?;
            channel.stream().set_read_timeout(Some(PATIENCE))?;
            match channel.receive()? {
                (TEXT, order) => return Ok(serde_json::from_slice(order)?),
                _ => continue,
            }
        }
    }

    fn wait(&self, channel: &Channel) -> io::Result<()> {
        let since = Instant::now();
        channel.stream().set_read_timeout(Some(Duration::from_millis(500)))?;
        loop {
            if self.stop.load(SeqCst) || since.elapsed() >= SILENCE {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            match channel.stream().peek(&mut [0]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => return Ok(()),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn pass_on(&self, channel: &mut Channel, mut body: Box<dyn Read + Send>, length: u64) -> io::Result<()> {
        let mut buf = vec![0; MOST];
        let mut left = length;
        while left > 0 {
            if self.stop.load(SeqCst) {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            let room = usize::try_from(left).unwrap_or(MOST).min(MOST);
            let n = body.read(&mut buf[..room])?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            channel.send(DATA, &buf[..n])?;
            left -= n as u64;
            self.sent.fetch_add(n as u64, SeqCst);
        }
        channel.send(END, &[])
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use qldm_engine::{Download, Phase, Request, Standing};
    use testkit::{Serve, Server, noise, send_file, send_status};

    use super::*;

    const MB: usize = 1 << 20;

    /// Accepts helpers like the web server does.
    fn door(crew: &Crew) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let crew = crew.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let crew = crew.clone();
                thread::spawn(move || {
                    let mut stream = stream;
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        let mut byte = [0];
                        stream.read_exact(&mut byte).unwrap();
                        head.push(byte[0]);
                    }
                    let head = String::from_utf8(head).unwrap();
                    let id = head.split(' ').nth(1).unwrap().strip_prefix(PATH).unwrap().to_owned();
                    if !crew.knows(&id) {
                        return send_status(&mut stream, 404);
                    }
                    stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n").unwrap();
                    let _ = crew.welcome(&id, stream);
                });
            }
        });
        port
    }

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

    struct Test {
        crew: Crew,
        open: Mutex<Option<Open>>,
        download: Download,
        place: Place,
        body: Arc<Vec<u8>>,
        _server: Server,
    }

    fn set_up(name: &str, size: usize) -> Test {
        let body = Arc::new(noise(size, 7));
        let server = server(&body, MB / 4);
        let crew = Crew::new(Partners::named("Laptop"));
        let download = Download::start(Request {
            url: server.url("/big.iso"),
            dir: testkit::test_folder("crew", name),
            ..Default::default()
        });
        let task = Task {
            name: "big.iso".into(),
            url: server.url("/big.iso"),
            ..Default::default()
        };
        let own = download.clone();
        let open = crew.invite(task, move |h| own.add_helper(h)).unwrap();
        let link = format!("qldm://127.0.0.1:{}{}", door(&crew), open.invitation());
        Test {
            crew,
            open: Mutex::new(Some(open)),
            download,
            place: Place::read(&link).unwrap(),
            body,
            _server: server,
        }
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let began = Instant::now();
        while !ok() {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    impl Test {
        fn finish(&self) -> qldm_engine::Status {
            let end = self.download.wait();
            let Phase::Done(file) = &end.phase else {
                panic!("{end:?}")
            };
            assert!(std::fs::read(file).unwrap() == *self.body, "the file is wrong");
            end
        }
    }

    #[test]
    fn two_devices_help_until_the_download_is_completed() {
        let t = set_up("two", 48 * MB);
        let helpers = ["Phone", "Tablet"]
            .map(|name| Help::start(t.place.clone(), Arc::new(Partners::named(name)), None).unwrap());
        let end = t.finish();
        assert_eq!(end.helpers.len(), 2);
        for h in &end.helpers {
            assert!(h.done > 4 * MB as u64, "{:?}", end.helpers);
            assert!(["Phone", "Tablet"].contains(&h.name.as_str()));
        }
        t.open.lock().unwrap().take();
        for h in helpers {
            until("the end of the help", || h.state() == Helping::Over);
            assert!(h.sent() > 4 * MB as u64);
            assert_eq!(h.task().name, "big.iso");
        }
    }

    #[test]
    fn a_wrong_secret_gives_no_access() {
        let t = set_up("secret", 16 * MB);
        let secret = "guessed".into();
        let help = Help::start(
            Place {
                secret,
                ..t.place.clone()
            },
            Arc::new(Partners::named("Stranger")),
            None,
        )
        .unwrap();
        assert!(t.finish().helpers.is_empty());
        assert_eq!(help.task().url, "");
        help.stop();
    }

    #[test]
    fn the_download_continues_when_a_device_stops_helping() {
        let t = set_up("stops", 32 * MB);
        let help = Help::start(t.place.clone(), Arc::new(Partners::named("Phone")), None).unwrap();
        until("the help", || help.sent() > MB as u64);
        help.stop();
        until("the end of the help", || help.state() == Helping::Over);
        let end = t.finish();
        assert!(matches!(end.helpers[0].standing, Standing::Bad(_)) || end.helpers[0].connections == 0);
    }

    #[test]
    fn an_ended_invitation_is_over() {
        let t = set_up("ended", 8 * MB);
        t.open.lock().unwrap().take();
        let help = Help::start(t.place.clone(), Arc::new(Partners::named("Phone")), None).unwrap();
        until("the answer", || help.state() == Helping::Over);
        t.finish();
    }

    #[test]
    fn public_addresses_only_count_in_the_own_network() {
        let near = |address: &str, own: &str| is_near(address.parse().unwrap(), || vec![own.parse().unwrap()]);
        assert!(near("203.0.113.9", "203.0.77.4"));
        assert!(!near("203.0.113.9", "192.168.1.5"));
        assert!(!near("203.1.113.9", "203.0.113.4"));
        assert!(near("192.168.1.9", "203.0.113.4"));
    }

    #[test]
    fn links_are_read_strictly() {
        let place = Place {
            address: "192.168.0.5:8130".into(),
            id: "a-B_1".into(),
            secret: "x9".into(),
        };
        assert_eq!(Place::read("qldm://192.168.0.5:8130/help/a-B_1#x9"), Some(place));
        for wrong in [
            "https://192.168.0.5:8130/help/a#b",
            "qldm://192.168.0.5:8130",
            "qldm://192.168.0.5/help/a#b",
            "qldm://192.168.0.5:8130/help/a",
            "qldm://192.168.0.5:8130/help/a b#c",
            "qldm://x@192.168.0.5:8130/help/a#c",
            "qldm://:8130/help/a#c",
            "qldm://example.org:8130/help/a#c",
            "qldm://93.184.216.34:8130/help/a#c",
        ] {
            assert_eq!(Place::read(wrong), None, "{wrong}");
        }
    }

    /// A network between two devices that can stop, or lose all connections.
    struct Net {
        port: u16,
        stops: Arc<AtomicBool>,
        cuts: Arc<AtomicUsize>,
        /// Connections from before it do not deliver anymore, but nobody is told.
        freezes: Arc<AtomicUsize>,
        /// New connections are closed without an answer.
        is_gone: Arc<AtomicBool>,
    }

    fn net(to: u16) -> Net {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stops, cuts) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (stop, cut) = (stops.clone(), cuts.clone());
        let freezes = Arc::new(AtomicUsize::new(0));
        let freeze = freezes.clone();
        let is_gone = Arc::new(AtomicBool::new(false));
        let gone = is_gone.clone();
        thread::spawn(move || {
            for mut near in listener.incoming().flatten() {
                if gone.load(SeqCst) {
                    // Read first, so that the connection is closed and not reset.
                    let _ = near.read(&mut [0; 1024]);
                    continue;
                }
                let far = TcpStream::connect((Ipv4Addr::LOCALHOST, to)).unwrap();
                for (mut from, mut into) in [(near.try_clone().unwrap(), far.try_clone().unwrap()), (far, near)] {
                    let (stop, cut, before) = (stop.clone(), cut.clone(), cut.load(SeqCst));
                    let (freeze, unfrozen) = (freeze.clone(), freeze.load(SeqCst));
                    from.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
                    thread::spawn(move || {
                        let mut bytes = vec![0; 16 * 1024];
                        loop {
                            while stop.load(SeqCst) && cut.load(SeqCst) == before {
                                thread::sleep(Duration::from_millis(5));
                            }
                            if freeze.load(SeqCst) != unfrozen {
                                thread::sleep(Duration::from_millis(100));
                                continue;
                            }
                            let got = from.read(&mut bytes);
                            let is_over = match &got {
                                Ok(n) => *n == 0 || into.write_all(&bytes[..*n]).is_err(),
                                Err(e) => !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut),
                            };
                            if is_over || cut.load(SeqCst) != before {
                                let _ = into.shutdown(std::net::Shutdown::Both);
                                let _ = from.shutdown(std::net::Shutdown::Both);
                                return;
                            }
                        }
                    });
                }
            }
        });
        Net {
            port,
            stops,
            cuts,
            freezes,
            is_gone,
        }
    }

    #[test]
    fn a_device_recovers_after_the_network_was_gone() {
        let t = set_up("network", 160 * MB);
        let port = t.place.address.rsplit_once(':').unwrap().1.parse().unwrap();
        let net = net(port);
        let place = Place {
            address: format!("127.0.0.1:{}", net.port),
            ..t.place.clone()
        };
        let _help = Help::start(place, Arc::new(Partners::named("Phone")), None).unwrap();
        let connections = || t.download.status().helpers.first().map_or(0, |h| h.connections);
        until("all connections", || connections() >= 14);
        net.stops.store(true, SeqCst);
        thread::sleep(Duration::from_secs(3));
        net.stops.store(false, SeqCst);
        until("the help after a break", || connections() >= 14);
        net.cuts.fetch_add(1, SeqCst);
        thread::sleep(Duration::from_millis(500));
        until("the help over new connections", || connections() >= 14);
        net.freezes.fetch_add(1, SeqCst);
        // Until the limits have passed, the old connections look like good ones.
        thread::sleep(PATIENCE + Duration::from_secs(1));
        let done = t.download.status().helpers[0].done;
        until("the help after silent ends", || {
            connections() >= 14 && t.download.status().helpers[0].done > done + 4 * MB as u64
        });
        let helpers = t.download.status().helpers;
        assert_eq!(helpers.len(), 1, "{helpers:?}");
        t.download.cancel();
    }

    #[test]
    fn a_running_help_follows_the_other_device_to_its_new_address() {
        let t = set_up("moves", 160 * MB);
        let port = t.place.address.rsplit_once(':').unwrap().1.parse().unwrap();
        let (before, after) = (net(port), net(port));
        let address = |net: &Net| format!("127.0.0.1:{}", net.port);
        let place = Place {
            address: address(&before),
            ..t.place.clone()
        };
        let phone = Arc::new(Partners::named("Phone"));
        let _help = Help::start(place, phone.clone(), None).unwrap();
        let connections = || t.download.status().helpers.first().map_or(0, |h| h.connections);
        until("the help", || connections() >= 8);
        let key = phone.keys().remove(0);
        let tie = Tie { key, ..Tie::default() };
        phone.remember(&address(&after), tie).unwrap();
        before.is_gone.store(true, SeqCst);
        before.freezes.fetch_add(1, SeqCst);
        thread::sleep(PATIENCE + Duration::from_secs(1));
        let done = t.download.status().helpers[0].done;
        until("the help at the new address", || {
            connections() >= 8 && t.download.status().helpers[0].done > done + 4 * MB as u64
        });
        assert_eq!((t.crew.partners.show().len(), phone.show().len()), (1, 1));
        t.download.cancel();
    }

    #[test]
    fn a_silent_device_is_not_shown_as_connected() {
        let t = set_up("silent", 8 * MB);
        let partners = &t.crew.partners;
        let tie = partners.tie_with("Phone", &[], "phone").unwrap();
        let place = Place {
            id: tie.key.clone(),
            secret: tie.secret,
            ..t.place.clone()
        };
        let hello = Hello {
            from: "phone".into(),
            ..Hello::default()
        };
        let _line = place.call(&hello).unwrap();
        let is_online = || partners.show()[0].online;
        until("the connection", is_online);
        let began = Instant::now();
        until("the end of the patience", || !is_online());
        assert!(began.elapsed() < Duration::from_secs(7), "{:?}", began.elapsed());

        // The same device without its memory stays one device, with the name that the user gave it.
        partners.change(partners.show()[0].id, "My phone", None).unwrap();
        let again = partners.tie_with("Phone", &["other".into()], "phone").unwrap();
        assert!(again.key != tie.key && !again.secret.is_empty());
        let all = partners.show();
        assert_eq!((all.len(), all[0].name.as_str()), (1, "My phone"));
        partners.tie_with("Phone", &[], "another phone").unwrap();
        assert_eq!(partners.show().len(), 2);
    }
}
