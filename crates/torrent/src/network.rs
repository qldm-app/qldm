//! The network adapter and the SOCKS5 proxy for torrent connections.

use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use sockets::{BindDevice, ConnectOpts, tcp_connect};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_socks::tcp::Socks5Stream;

const CONNECT: Duration = Duration::from_secs(10);
const CHECK: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    /// Name of the connection in the Windows settings, or of the interface on Linux and macOS. No other adapter is used, even if this one is not connected.
    pub adapter: Option<String>,
    /// Connects only through a VPN: through `adapter`, or the one that `vpn()` finds.
    pub vpn: bool,
    pub proxy: Option<Proxy>,
}

impl Network {
    /// Whether the selected adapter or the VPN is connected.
    pub fn is_connected(&self) -> bool {
        self.find().is_ok()
    }

    fn find(&self) -> io::Result<Option<Adapter>> {
        match &self.adapter {
            Some(name) => {
                let adapter = adapters().into_iter().find(|a| a.name == *name);
                adapter.ok_or_else(|| not_connected(name)).map(Some)
            }
            None if self.vpn => {
                let none = || io::Error::new(io::ErrorKind::NotConnected, "no VPN is connected");
                vpn().ok_or_else(none).map(Some)
            }
            None => Ok(None),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Proxy {
    /// Host and port
    pub address: String,
    pub user: String,
    pub password: String,
}

impl Proxy {
    fn has_login(&self) -> bool {
        !self.user.is_empty() && !self.password.is_empty()
    }
}

impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Proxy({})", self.address)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub address: IpAddr,
}

/// The connected adapters, except for the loopback interface.
pub fn adapters() -> Vec<Adapter> {
    let all = system::adapters().unwrap_or_default();
    all.into_iter().filter_map(|f| f.adapter()).collect()
}

/// The adapter of the VPN that this computer uses for the internet. A VPN that only leads to a private network does not count.
pub fn vpn() -> Option<Adapter> {
    vpn_among(system::adapters().ok()?, own_address()?)
}

fn vpn_among(all: Vec<Found>, own: IpAddr) -> Option<Adapter> {
    let used = all.into_iter().find(|f| f.addresses.contains(&own))?;
    used.adapter().filter(|_| used.is_vpn)
}

/// The address that connections to the internet start from. Connecting a UDP socket only selects the route and sends nothing.
fn own_address() -> Option<IpAddr> {
    let from = |own: &str, to: &str| {
        let socket = UdpSocket::bind(own).ok()?;
        socket.connect(to).ok()?;
        Some(socket.local_addr().ok()?.ip())
    };
    from("0.0.0.0:0", "1.1.1.1:443").or_else(|| from("[::]:0", "[2606:4700:4700::1111]:443"))
}

struct Found {
    name: String,
    addresses: Vec<IpAddr>,
    is_vpn: bool,
}

impl Found {
    fn adapter(&self) -> Option<Adapter> {
        // IPv4 is preferred because IPv6 addresses change regularly.
        let address = self.addresses.iter().find(|a| a.is_ipv4()).or(self.addresses.first())?;
        Some(Adapter {
            name: self.name.clone(),
            address: *address,
        })
    }
}

/// Whether the name or description of an adapter is that of a VPN. Dial-up connections (PPP) can also be an internet provider, so their kind says nothing.
#[cfg(not(target_os = "android"))]
fn sounds_like_vpn(name: &str) -> bool {
    let name = name.to_lowercase();
    let known = [
        "vpn",
        "wireguard",
        "wintun",
        "tap-",
        "anyconnect",
        "pangp",
        "nordlynx",
        "warp",
    ];
    known.iter().any(|k| name.contains(k))
}

pub fn not_connected(adapter: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotConnected,
        format!("the network adapter \"{adapter}\" is not connected"),
    )
}

/// What a connection leads to. Names are resolved by the proxy, if there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum To {
    Address(SocketAddr),
    Name(String, u16),
}

/// The settings of a running session.
#[derive(Clone, Debug, Default)]
pub(crate) struct Route {
    pub device: Option<BindDevice>,
    pub adapter: Option<Adapter>,
    pub proxy: Option<Proxy>,
}

impl Route {
    pub fn new(network: &Network) -> io::Result<Route> {
        let mut route = Route {
            proxy: network.proxy.clone(),
            ..Default::default()
        };
        if let Some(adapter) = network.find()? {
            let device = BindDevice::new_from_name(&adapter.name);
            route.device = Some(device.map_err(|_| not_connected(&adapter.name))?);
            route.adapter = Some(adapter);
        }
        Ok(route)
    }

    /// Connects to the proxy to report a wrong address or password.
    pub async fn check(&self) -> io::Result<()> {
        let Some(proxy) = &self.proxy else { return Ok(()) };
        let error = |why: &str| io::Error::other(format!("the proxy {} {why}", proxy.address));
        let has_login = proxy.has_login();
        let check = async {
            let mut stream = self.connect_to(proxy.address.as_str()).await?;
            let method = if has_login { 2 } else { 0 };
            stream.write_all(&[5, 1, method]).await?;
            let mut answer = [0; 2];
            stream.read_exact(&mut answer).await?;
            if answer[0] != 5 {
                return Ok(Err("is not a SOCKS5 proxy"));
            }
            if answer[1] != method {
                return Ok(Err(match has_login {
                    true => "does not accept a user name and password",
                    false => "requires a user name and password",
                }));
            }
            if has_login {
                let mut login = vec![1];
                for part in [&proxy.user, &proxy.password] {
                    login.push(part.len() as u8);
                    login.extend(part.as_bytes());
                }
                stream.write_all(&login).await?;
                stream.read_exact(&mut answer).await?;
                if answer[1] != 0 {
                    return Ok(Err("rejected the user name or password"));
                }
            }
            io::Result::Ok(Ok(()))
        };
        match timeout(CHECK, check).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(why))) => Err(error(why)),
            Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => Err(error("is not a SOCKS5 proxy")),
            _ => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                format!("the proxy {} cannot be reached", proxy.address),
            )),
        }
    }

    pub fn is_limited(&self) -> bool {
        self.device.is_some() || self.proxy.is_some()
    }

    /// Whether the adapter still has the same address.
    pub fn is_there(&self) -> bool {
        let Some(adapter) = &self.adapter else { return true };
        let index = |d: &BindDevice| d.index();
        adapters().contains(adapter)
            && BindDevice::new_from_name(&adapter.name).ok().as_ref().map(index) == self.device.as_ref().map(index)
    }

    /// A UDP socket for the family of `to`, or `None` if there is a proxy.
    pub fn udp(&self, to: SocketAddr) -> io::Result<Option<UdpSocket>> {
        if self.proxy.is_some() {
            return Ok(None);
        }
        let any = match to {
            SocketAddr::V4(_) => IpAddr::from([0; 4]),
            SocketAddr::V6(_) => IpAddr::from([0u8; 16]),
        };
        let socket = socket2::Socket::new(socket2::Domain::for_address(to), socket2::Type::DGRAM, None)?;
        if let Some(device) = &self.device {
            device.bind_sref(&socket, to.is_ipv6()).map_err(io::Error::other)?;
        }
        socket.bind(&SocketAddr::new(any, 0).into())?;
        Ok(Some(socket.into()))
    }

    pub async fn reach(&self, to: &To) -> io::Result<TcpStream> {
        let there = timeout(CONNECT, async {
            let Some(proxy) = &self.proxy else {
                return match to {
                    To::Address(address) => self.connect(*address).await,
                    To::Name(name, port) => self.connect_to((name.as_str(), *port)).await,
                };
            };
            let stream = self.connect_to(proxy.address.as_str()).await?;
            let target = match to {
                To::Address(address) => tokio_socks::TargetAddr::Ip(*address),
                To::Name(name, port) => tokio_socks::TargetAddr::Domain(name.as_str().into(), *port),
            };
            let there = match proxy.has_login() {
                false => Socks5Stream::connect_with_socket(stream, target).await,
                true => {
                    let (user, password) = (&proxy.user, &proxy.password);
                    Socks5Stream::connect_with_password_and_socket(stream, target, user, password).await
                }
            };
            there.map(Socks5Stream::into_inner).map_err(io::Error::other)
        });
        let there = there.await??;
        there.set_nodelay(true)?;
        Ok(there)
    }

    async fn connect_to(&self, name: impl tokio::net::ToSocketAddrs) -> io::Result<TcpStream> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "host not found");
        for address in tokio::net::lookup_host(name).await? {
            match timeout(CONNECT / 2, self.connect(address)).await {
                Ok(Ok(there)) => return Ok(there),
                Ok(Err(e)) => last = e,
                Err(_) => last = io::ErrorKind::TimedOut.into(),
            }
        }
        Err(last)
    }

    async fn connect(&self, address: SocketAddr) -> io::Result<TcpStream> {
        let options = ConnectOpts {
            source_port: None,
            bind_device: self.device.as_ref(),
        };
        tcp_connect(address, options).await.map_err(|e| match e {
            sockets::Error::Connect(e) => e,
            e => io::Error::other(e),
        })
    }
}

#[cfg(windows)]
mod system {
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        IF_TYPE_PROP_VIRTUAL, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::{
        IfOperStatusUp, TUNNEL_TYPE_6TO4, TUNNEL_TYPE_IPHTTPS, TUNNEL_TYPE_ISATAP, TUNNEL_TYPE_TEREDO,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

    use super::{Found, sounds_like_vpn};

    pub fn adapters() -> io::Result<Vec<Found>> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size = 16 * 1024u32;
        let buffer = loop {
            // u64 for the alignment of the structures
            let mut buffer = vec![0u64; size.div_ceil(8) as usize];
            let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            match unsafe { GetAdaptersAddresses(AF_UNSPEC.into(), flags, std::ptr::null(), first, &mut size) } {
                NO_ERROR => break buffer,
                ERROR_BUFFER_OVERFLOW => {}
                e => return Err(io::Error::from_raw_os_error(e as i32)),
            }
        };
        let mut all = Vec::new();
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // Safety: Windows filled the buffer with a list that ends with null.
        while let Some(adapter) = unsafe { next.as_ref() } {
            next = adapter.Next;
            if adapter.OperStatus != IfOperStatusUp || adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let (name, kind) = unsafe { (text(adapter.FriendlyName), text(adapter.Description)) };
            // Teredo and the like carry IPv6 through the normal connection.
            let is_vpn = !matches!(
                adapter.TunnelType,
                TUNNEL_TYPE_6TO4 | TUNNEL_TYPE_IPHTTPS | TUNNEL_TYPE_ISATAP | TUNNEL_TYPE_TEREDO
            ) && (matches!(adapter.IfType, IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL)
                || sounds_like_vpn(&name)
                || sounds_like_vpn(&kind));
            all.push(Found {
                name,
                addresses: unsafe { addresses(adapter) },
                is_vpn,
            });
        }
        Ok(all)
    }

    unsafe fn text(from: *const u16) -> String {
        if from.is_null() {
            return String::new();
        }
        let length = (0..).take_while(|i| unsafe { *from.add(*i) } != 0).count();
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(from, length) })
    }

    unsafe fn addresses(adapter: &IP_ADAPTER_ADDRESSES_LH) -> Vec<IpAddr> {
        let mut all = Vec::new();
        let mut next = adapter.FirstUnicastAddress;
        while let Some(entry) = unsafe { next.as_ref() } {
            next = entry.Next;
            let Some(raw) = (unsafe { entry.Address.lpSockaddr.as_ref() }) else {
                continue;
            };
            let address: IpAddr = match raw.sa_family {
                AF_INET => {
                    let a = unsafe { &*entry.Address.lpSockaddr.cast::<SOCKADDR_IN>() };
                    Ipv4Addr::from(u32::from_be(unsafe { a.sin_addr.S_un.S_addr })).into()
                }
                AF_INET6 => {
                    let a = unsafe { &*entry.Address.lpSockaddr.cast::<SOCKADDR_IN6>() };
                    Ipv6Addr::from(unsafe { a.sin6_addr.u.Byte }).into()
                }
                _ => continue,
            };
            let is_usable = match address {
                IpAddr::V4(a) => !a.is_link_local() && !a.is_unspecified(),
                IpAddr::V6(a) => !a.is_unicast_link_local(),
            };
            if is_usable {
                all.push(address);
            }
        }
        all
    }
}

#[cfg(unix)]
mod system {
    use std::ffi::CStr;
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    #[cfg(not(any(target_os = "macos", target_os = "android")))]
    use std::path::Path;

    use super::Found;
    #[cfg(not(target_os = "android"))]
    use super::sounds_like_vpn;
    #[cfg(target_os = "android")]
    use sockets::android::is_vpn as is_tunnel;

    pub fn adapters() -> io::Result<Vec<Found>> {
        let mut first = std::ptr::null_mut();
        // SAFETY: on success, the list is valid until it is freed below.
        if unsafe { libc::getifaddrs(&mut first) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut all: Vec<Found> = Vec::new();
        let mut next = first;
        // SAFETY: the list ends with null, and each address has the type of its family.
        while let Some(entry) = unsafe { next.as_ref() } {
            next = entry.ifa_next;
            let flags = entry.ifa_flags as i32;
            if flags & libc::IFF_UP == 0 || flags & libc::IFF_RUNNING == 0 || flags & libc::IFF_LOOPBACK != 0 {
                continue;
            }
            let Some(address) = (unsafe { address(entry.ifa_addr) }) else {
                continue;
            };
            let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy().into_owned();
            match all.iter_mut().find(|a| a.name == name) {
                Some(known) => known.addresses.push(address),
                None => all.push(Found {
                    is_vpn: is_tunnel(&name),
                    addresses: vec![address],
                    name,
                }),
            }
        }
        // SAFETY: allocated by `getifaddrs` and not used any more.
        unsafe { libc::freeifaddrs(first) };
        Ok(all)
    }

    /// The system itself also makes such interfaces, but gives them no usable address.
    #[cfg(target_os = "macos")]
    fn is_tunnel(name: &str) -> bool {
        ["utun", "ipsec", "tun", "wg"]
            .iter()
            .any(|start| name.starts_with(start))
            || sounds_like_vpn(name)
    }

    /// WireGuard, and programs that carry the data themselves (TUN), such as OpenVPN
    #[cfg(not(any(target_os = "macos", target_os = "android")))]
    fn is_tunnel(name: &str) -> bool {
        let about = Path::new("/sys/class/net").join(name);
        let kind = std::fs::read_to_string(about.join("uevent")).unwrap_or_default();
        kind.contains("DEVTYPE=wireguard")
            || about.join("tun_flags").exists()
            || ["tun", "wg"].iter().any(|start| name.starts_with(start))
            || sounds_like_vpn(name)
    }

    unsafe fn address(raw: *const libc::sockaddr) -> Option<IpAddr> {
        // SAFETY: see the caller.
        unsafe {
            match i32::from(raw.as_ref()?.sa_family) {
                libc::AF_INET => {
                    let a = Ipv4Addr::from(u32::from_be((*raw.cast::<libc::sockaddr_in>()).sin_addr.s_addr));
                    (!a.is_link_local() && !a.is_unspecified()).then_some(a.into())
                }
                libc::AF_INET6 => {
                    let a = Ipv6Addr::from((*raw.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr);
                    (!a.is_unicast_link_local()).then_some(a.into())
                }
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_have_names_and_addresses() {
        let all = adapters();
        println!("{all:?}");
        assert!(all.iter().all(|a| !a.name.is_empty() && !a.address.is_loopback()));
        for adapter in all {
            let network = Network {
                adapter: Some(adapter.name.clone()),
                ..Default::default()
            };
            let route = Route::new(&network).unwrap();
            assert!(route.is_there() && route.is_limited());
        }
        let missing = Network {
            adapter: Some("no such adapter".into()),
            vpn: true,
            proxy: None,
        };
        let e = Route::new(&missing).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotConnected);
        assert!(!missing.is_connected() && Network::default().is_connected());
        assert!(Route::default().is_there() && !Route::default().is_limited());
    }

    #[test]
    fn only_a_vpn_that_leads_to_the_internet_counts() {
        let all = || {
            let found = |name: &str, addresses: &[&str], is_vpn| Found {
                name: name.into(),
                addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
                is_vpn,
            };
            vec![
                found("Wi-Fi", &["fd00::5", "192.168.1.5"], false),
                found("Company", &["100.64.0.9"], true),
                found("Proton", &["fd00::2", "10.2.0.2", "10.2.0.3"], true),
            ]
        };
        let used = |own: &str| vpn_among(all(), own.parse().unwrap()).map(|a| (a.name, a.address.to_string()));
        assert_eq!(used("10.2.0.3"), Some(("Proton".into(), "10.2.0.2".into())));
        assert_eq!((used("192.168.1.5"), used("172.16.0.1")), (None, None));

        assert!(["TAP-Windows Adapter V9", "ProtonVPN", "WireGuard Tunnel"].map(sounds_like_vpn) == [true; 3]);
        let normal = [
            "Intel(R) Wi-Fi 6 AX201",
            "Hyper-V Virtual Ethernet Adapter",
            "WAN Miniport (PPPOE)",
        ];
        assert!(normal.map(sounds_like_vpn) == [false; 3]);
    }

    #[test]
    fn without_a_vpn_there_is_no_route() {
        let network = Network {
            vpn: true,
            ..Default::default()
        };
        println!("own address {:?}, VPN {:?}", own_address(), vpn());
        match vpn() {
            Some(vpn) => assert_eq!(Route::new(&network).unwrap().adapter, Some(vpn)),
            None => assert_eq!(Route::new(&network).unwrap_err().to_string(), "no VPN is connected"),
        }
    }

    #[test]
    fn the_password_is_not_logged() {
        let proxy = Proxy {
            address: "p:1080".into(),
            user: "u".into(),
            password: "s3cret".into(),
        };
        assert_eq!(format!("{proxy:?}"), "Proxy(p:1080)");
    }
}
