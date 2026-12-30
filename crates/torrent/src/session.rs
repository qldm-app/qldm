//! The librqbit session shared by all torrents. Runs only while it is needed.

use std::collections::HashSet;
use std::io;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig, ListenerMode,
    ListenerOptions, Session, SessionOptions, SessionPersistenceConfig,
};
use qldm_engine::write_whole;
use tokio::runtime::Runtime;

use crate::meta::{Info, LARGEST, Magnet};
use crate::network::{Network, Route};
use crate::veil::Gate;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub listen: Option<SocketAddr>,
    pub ask_router: bool,
    pub veil: bool,
    pub network: Network,
    pub search: bool,
    pub peers: Vec<SocketAddr>,
    pub linger: Duration,
}

const LEAVE: Duration = Duration::from_secs(15);
const PEERS: &str = "QLDM_TORRENT_PEERS";

impl Options {
    pub fn usual(port: Option<u16>, veil: bool, network: Network) -> Options {
        if let Ok(peers) = std::env::var(PEERS) {
            return Options {
                listen: Some(([127, 0, 0, 1], 0).into()),
                veil,
                network,
                search: false,
                peers: peers.split(',').filter_map(|p| p.trim().parse().ok()).collect(),
                ..Default::default()
            };
        }
        Options {
            listen: port.map(|port| ([0, 0, 0, 0], port).into()),
            ask_router: port.is_some(),
            veil,
            network,
            ..Default::default()
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            listen: None,
            ask_router: false,
            veil: true,
            network: Network::default(),
            search: true,
            peers: Vec::new(),
            linger: Duration::from_secs(60),
        }
    }
}

pub struct Torrents {
    folder: PathBuf,
    state: Mutex<State>,
    left: Condvar,
}

struct State {
    options: Options,
    limits: (u32, u32),
    running: Option<Arc<Running>>,
    users: usize,
    left: u64,
    busy: HashSet<String>,
}

pub(crate) struct Running {
    pub runtime: Runtime,
    pub session: Arc<Session>,
    pub peers: Vec<SocketAddr>,
    pub route: Arc<Route>,
    /// The network settings or the address of the adapter have changed, so a new session is needed.
    changed: Arc<AtomicBool>,
}

/// Keeps the session running for one torrent.
pub(crate) struct Use {
    torrents: Arc<Torrents>,
    running: Option<Arc<Running>>,
    hash: String,
}

impl Torrents {
    pub fn new(folder: &Path, options: Options) -> Arc<Torrents> {
        Arc::new(Torrents {
            folder: folder.to_path_buf(),
            state: Mutex::new(State {
                options,
                limits: (0, 0),
                running: None,
                users: 0,
                left: 0,
                busy: HashSet::new(),
            }),
            left: Condvar::new(),
        })
    }

    pub fn set_options(&self, options: Options) {
        let mut state = self.state.lock().unwrap();
        if let Some(running) = state
            .running
            .as_ref()
            .filter(|_| state.options.network != options.network)
        {
            running.changed.store(true, SeqCst);
        }
        state.options = options;
        if state.users == 0 && state.running.as_ref().is_some_and(|r| r.has_changed()) {
            let running = state.running.take().and_then(Arc::into_inner);
            drop(state);
            std::thread::spawn(move || running.map(Running::stop));
        }
    }

    /// Whether the adapter or VPN that torrents are limited to is connected.
    pub fn is_connected(&self) -> bool {
        let network = self.state.lock().unwrap().options.network.clone();
        network.is_connected()
    }

    pub fn set_limits(&self, down: u32, up: u32) {
        let mut state = self.state.lock().unwrap();
        state.limits = (down, up);
        if let Some(running) = &state.running {
            running.set_limits(state.limits);
        }
    }

    pub fn address(&self) -> Option<SocketAddr> {
        self.state.lock().unwrap().running.as_ref()?.session.listen_addr()
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().unwrap().running.is_some()
    }

    fn kept(&self, hash: &str, what: &str) -> PathBuf {
        self.folder.join(format!("{hash}.{what}"))
    }

    pub(crate) fn note(&self, hash: &str) -> PathBuf {
        self.kept(hash, "pieces")
    }

    pub(crate) fn name(&self, hash: &str) -> PathBuf {
        self.kept(hash, "name")
    }

    pub(crate) fn rest(&self, hash: &str) -> PathBuf {
        self.kept(hash, "rest")
    }

    pub(crate) fn bytes(&self, hash: &str) -> io::Result<Vec<u8>> {
        std::fs::read(self.kept(hash, "torrent"))
    }

    pub fn known(&self, hash: &str) -> Option<Info> {
        let info = Info::read(&self.bytes(hash).ok()?).ok()?;
        (info.hash == hash).then_some(info)
    }

    pub fn remember(&self, bytes: &[u8]) -> io::Result<Info> {
        let info = Info::read(bytes)?;
        std::fs::create_dir_all(&self.folder)?;
        write_whole(&self.kept(&info.hash, "torrent"), bytes)?;
        Ok(info)
    }

    pub fn forget(&self, hash: &str) {
        for what in ["torrent", "pieces", "name"] {
            let _ = std::fs::remove_file(self.kept(hash, what));
        }
        let _ = std::fs::remove_dir_all(self.rest(hash));
    }

    pub fn forget_others(&self, hashes: &HashSet<String>) {
        for entry in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((hash, _)) = name.split_once('.')
                && hash.len() == 40
                && !hashes.contains(hash)
            {
                self.forget(hash);
            }
        }
    }

    pub fn look(self: &Arc<Self>, link: &str, stopped: &dyn Fn() -> bool) -> Result<Option<Info>, String> {
        let magnet = Magnet::read(link)?;
        if let Some(info) = self.known(&magnet.hash) {
            return Ok(Some(info));
        }
        let bytes = loop {
            let user = self.enter(None).map_err(|e| e.to_string())?;
            match self.metadata(&user, link, &magnet, stopped)? {
                Some(bytes) => break bytes,
                None if stopped() => return Ok(None),
                None => {}
            }
        };
        if bytes.len() > LARGEST {
            return Err("This torrent is too large.".into());
        }
        let info = self.remember(&bytes).map_err(|e| e.to_string())?;
        if info.hash != magnet.hash {
            self.forget(&info.hash);
            return Err("The torrent metadata does not match the link.".into());
        }
        Ok(Some(info))
    }

    /// The metadata of a magnet link, or `None` if the search was stopped or the network has changed.
    fn metadata(
        &self,
        user: &Use,
        link: &str,
        magnet: &Magnet,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let running = user.running();
        let link = match running.route.proxy {
            Some(_) => magnet.without_udp(),
            None => link.trim().to_owned(),
        };
        let options = AddTorrentOptions {
            list_only: true,
            initial_peers: Some(running.peers.clone()),
            ..Default::default()
        };
        let look = running.session.add_torrent(AddTorrent::from_url(link), Some(options));
        match running.wait(look, &|| stopped() || running.has_changed()) {
            None => Ok(None),
            Some(Err(e)) => Err(format!("Could not fetch the torrent metadata: {e:#}")),
            Some(Ok(AddTorrentResponse::ListOnly(l))) => Ok(Some(l.torrent_bytes.to_vec())),
            Some(Ok(_)) => self.bytes(&magnet.hash).map(Some).map_err(|e| e.to_string()),
        }
    }

    /// The network of the running session.
    pub(crate) fn route(&self) -> Option<Arc<Route>> {
        let state = self.state.lock().unwrap();
        let running = state.running.as_ref().filter(|r| !r.has_changed())?;
        Some(running.route.clone())
    }

    pub(crate) fn enter(self: &Arc<Self>, hash: Option<&str>) -> io::Result<Use> {
        let mut state = self.state.lock().unwrap();
        if hash.is_some_and(|h| state.busy.contains(h)) {
            return Err(io::Error::other("this torrent is already being downloaded"));
        }
        let has_changed = |s: &State| s.running.as_ref().is_some_and(|r| r.has_changed());
        if has_changed(&state) {
            // All torrents leave the old session, then the first one starts a new one.
            let wait = self
                .left
                .wait_timeout_while(state, LEAVE, |s| has_changed(s) && s.users > 0);
            state = wait.unwrap().0;
            if has_changed(&state) {
                if state.users > 0 {
                    return Err(io::Error::other("the network has changed"));
                }
                if let Some(running) = state.running.take().and_then(Arc::into_inner) {
                    running.stop();
                }
            }
        }
        if state.running.is_none() {
            let running = Running::start(&self.folder, &state.options)?;
            running.set_limits(state.limits);
            state.running = Some(Arc::new(running));
        }
        let hash = hash.unwrap_or_default().to_string();
        state.busy.insert(hash.clone());
        state.users += 1;
        Ok(Use {
            torrents: self.clone(),
            running: state.running.clone(),
            hash,
        })
    }

    fn end(&self, after: Option<u64>) {
        let mut state = self.state.lock().unwrap();
        if state.users > 0 || after.is_some_and(|n| n != state.left) {
            return;
        }
        if let Some(running) = state.running.take().and_then(Arc::into_inner) {
            running.stop();
        }
    }

    pub fn stop(&self) {
        self.end(None);
    }
}

impl Use {
    pub fn running(&self) -> &Running {
        self.running.as_ref().expect("there until it is dropped")
    }
}

impl Drop for Use {
    fn drop(&mut self) {
        self.running = None;
        let mut state = self.torrents.state.lock().unwrap();
        state.users -= 1;
        state.busy.remove(&self.hash);
        self.torrents.left.notify_all();
        if state.users == 0 {
            state.left += 1;
            let has_changed = state.running.as_ref().is_some_and(|r| r.has_changed());
            let linger = if has_changed {
                Duration::ZERO
            } else {
                state.options.linger
            };
            let (left, torrents) = (state.left, self.torrents.clone());
            drop(state);
            std::thread::spawn(move || {
                std::thread::sleep(linger);
                torrents.end(Some(left));
            });
        }
    }
}

/// Workaround: after an invalid handshake, librqbit 9.1 stops processing pending connections until the next one arrives.
async fn nudge(to: SocketAddr) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        drop(tokio::net::TcpStream::connect(to).await);
    }
}

/// Notices when the adapter is disconnected or gets another address.
async fn watch(route: Arc<Route>, changed: Arc<AtomicBool>) {
    while route.is_there() {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    changed.store(true, SeqCst);
}

impl Running {
    fn start(folder: &Path, options: &Options) -> io::Result<Running> {
        let route = Arc::new(Route::new(&options.network)?);
        let own = Running::folder(folder);
        match std::fs::remove_dir_all(&own) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => std::fs::create_dir_all(&own)?,
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(16)
            .thread_name("torrents")
            .thread_keep_alive(Duration::from_secs(5))
            .enable_all()
            .build()?;
        runtime.block_on(route.check())?;
        let mut proxy_url = None;
        if options.veil || route.is_limited() {
            let (gate, address) = runtime.block_on(Gate::open(route.clone(), options.veil))?;
            runtime.spawn(gate.serve());
            proxy_url = Some(address);
        }
        let listen = match (&route.adapter, options.listen) {
            // Other peers cannot connect through the proxy, and must not connect without it.
            _ if route.proxy.is_some() => None,
            // A port for this computer only is not opened to the network.
            (Some(_), Some(local)) if local.ip().is_loopback() => None,
            (Some(adapter), Some(any)) => Some(SocketAddr::new(adapter.address, any.port())),
            (_, listen) => listen,
        };
        let start = |listen: Option<SocketAddr>| {
            let session = SessionOptions {
                bind_device_name: route.adapter.as_ref().map(|a| a.name.clone()),
                // DHT uses UDP, which SOCKS5 proxies rarely support.
                dht: (options.search && route.proxy.is_none()).then(|| DhtSessionConfig {
                    persistence: None,
                    ..Default::default()
                }),
                disable_trackers: !options.search,
                disable_local_service_discovery: true,
                fastresume: true,
                persistence: Some(SessionPersistenceConfig::Json {
                    folder: Some(own.clone()),
                }),
                listen: listen.map(|listen_addr| ListenerOptions {
                    mode: ListenerMode::TcpOnly,
                    listen_addr,
                    enable_upnp_port_forwarding: options.ask_router && !route.is_limited(),
                    ipv4_only: listen_addr.is_ipv4(),
                    ..Default::default()
                }),
                connect: Some(ConnectionOptions {
                    proxy_url: proxy_url.clone(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            runtime.block_on(Session::new_with_opts(own.clone(), session))
        };
        let session = match (start(listen), listen) {
            (Err(_), Some(mut any)) if any.port() != 0 => {
                any.set_port(0);
                start(Some(any))
            }
            (started, _) => started,
        };
        let session = session.map_err(|e| io::Error::other(format!("{e:#}")))?;
        if let Some(mut address) = session.listen_addr() {
            if address.ip().is_unspecified() {
                address.set_ip([127, 0, 0, 1].into());
            }
            runtime.spawn(nudge(address));
        }
        let changed = Arc::new(AtomicBool::new(false));
        if route.adapter.is_some() {
            runtime.spawn(watch(route.clone(), changed.clone()));
        }
        Ok(Running {
            session,
            runtime,
            peers: options.peers.clone(),
            route,
            changed,
        })
    }

    pub fn has_changed(&self) -> bool {
        self.changed.load(SeqCst)
    }

    fn folder(folder: &Path) -> PathBuf {
        folder.join("session")
    }

    pub fn list(folder: &Path, hash: &str) -> PathBuf {
        Running::folder(folder).join(format!("{hash}.bitv"))
    }

    fn set_limits(&self, (down, up): (u32, u32)) {
        self.session.ratelimits.set_download_bps(NonZeroU32::new(down));
        self.session.ratelimits.set_upload_bps(NonZeroU32::new(up));
    }

    pub fn wait<T>(&self, what: impl Future<Output = T>, stopped: &dyn Fn() -> bool) -> Option<T> {
        self.runtime.block_on(async {
            let mut what = std::pin::pin!(what);
            loop {
                match tokio::time::timeout(Duration::from_millis(100), &mut what).await {
                    Ok(end) => return Some(end),
                    Err(_) if stopped() => return None,
                    Err(_) => {}
                }
            }
        })
    }

    fn stop(self) {
        self.runtime.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(3), self.session.stop()).await;
        });
        drop(self.session);
        self.runtime.shutdown_timeout(Duration::from_secs(3));
    }
}

impl Torrents {
    pub(crate) fn list(&self, hash: &str) -> PathBuf {
        Running::list(&self.folder, hash)
    }
}
