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
    /// Name of the connection in the Windows settings, or of the interface on Linux. No other adapter is used, even if this one is not connected.
    pub adapter: Option<String>,
    pub proxy: Option<Proxy>,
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
    system::adapters().unwrap_or_default()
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
        if let Some(name) = &network.adapter {
            let adapter = adapters().into_iter().find(|a| a.name == *name);
            route.adapter = Some(adapter.ok_or_else(|| not_connected(name))?);
            route.device = Some(BindDevice::new_from_name(name).map_err(|_| not_connected(name))?);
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
        IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

    use super::Adapter;

    pub fn adapters() -> io::Result<Vec<Adapter>> {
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
            // IPv4 is preferred because IPv6 addresses change regularly.
            let addresses = unsafe { addresses(adapter) };
            let address = addresses.iter().find(|a| a.is_ipv4()).or(addresses.first());
            if let Some(address) = address {
                let name = adapter.FriendlyName;
                let length = (0..).take_while(|i| unsafe { *name.add(*i) } != 0).count();
                all.push(Adapter {
                    name: String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name, length) }),
                    address: *address,
                });
            }
        }
        Ok(all)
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

    use super::Adapter;

    pub fn adapters() -> io::Result<Vec<Adapter>> {
        let mut first = std::ptr::null_mut();
        // SAFETY: on success, the list is valid until it is freed below.
        if unsafe { libc::getifaddrs(&mut first) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut all: Vec<Adapter> = Vec::new();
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
            // IPv4 is preferred because IPv6 addresses change regularly.
            match all.iter_mut().find(|a| a.name == name) {
                Some(known) if known.address.is_ipv6() && address.is_ipv4() => known.address = address,
                Some(_) => {}
                None => all.push(Adapter { name, address }),
            }
        }
        // SAFETY: allocated by `getifaddrs` and not used any more.
        unsafe { libc::freeifaddrs(first) };
        Ok(all)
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
                proxy: None,
            };
            let route = Route::new(&network).unwrap();
            assert!(route.is_there() && route.is_limited());
        }
        let missing = Network {
            adapter: Some("no such adapter".into()),
            proxy: None,
        };
        let e = Route::new(&missing).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotConnected);
        assert!(Route::default().is_there() && !Route::default().is_limited());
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
