use crate::Error;
use std::{ffi::CString, num::NonZeroU32, str::FromStr};

#[derive(Debug, Clone)]
pub struct BindDevice {
    #[allow(unused)]
    index: NonZeroU32,
    #[allow(unused)]
    name: CString,
}

impl BindDevice {
    #[cfg(not(windows))]
    pub fn new_from_name(name: &str) -> crate::Result<Self> {
        let name = CString::new(name).map_err(|_| Error::BindDeviceInvalid)?;

        let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
        let index =
            NonZeroU32::new(index).ok_or_else(|| Error::BindDeviceInvalidError(std::io::Error::last_os_error()))?;
        Ok(Self { index, name })
    }

    /// `name` is the name of the connection as shown in the Windows settings.
    #[cfg(windows)]
    pub fn new_from_name(name: &str) -> crate::Result<Self> {
        let index = windows::index(name).map_err(Error::BindDeviceInvalidError)?;
        let index = NonZeroU32::new(index).ok_or(Error::BindDeviceInvalid)?;
        let name = CString::new(name).map_err(|_| Error::BindDeviceInvalid)?;
        Ok(Self { index, name })
    }

    pub fn index(&self) -> NonZeroU32 {
        self.index
    }

    pub fn name(&self) -> &str {
        // We constructed from a string so this can't fail
        unsafe { std::str::from_utf8_unchecked(self.name.to_bytes()) }
    }

    #[cfg(target_os = "macos")]
    pub fn bind_sref(&self, sref: &socket2::Socket, is_v6: bool) -> crate::Result<()> {
        if is_v6 {
            sref.bind_device_by_index_v6(Some(self.index))
                .map_err(Error::BindDeviceSetDeviceError)
        } else {
            sref.bind_device_by_index_v4(Some(self.index))
                .map_err(Error::BindDeviceSetDeviceError)
        }
    }

    /// Apps may not choose an interface, but the network that it belongs to.
    #[cfg(target_os = "android")]
    pub fn bind_sref(&self, sref: &socket2::Socket, _is_v6: bool) -> crate::Result<()> {
        android::bind(sref, self.name()).map_err(Error::BindDeviceSetDeviceError)
    }

    #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
    pub fn bind_sref(&self, sref: &socket2::Socket, _is_v6: bool) -> crate::Result<()> {
        let name = self.name.as_bytes_with_nul();
        sref.bind_device(Some(name)).map_err(Error::BindDeviceSetDeviceError)
    }

    /// Windows then sends only through this adapter, and never falls back to another one.
    #[cfg(windows)]
    pub fn bind_sref(&self, sref: &socket2::Socket, is_v6: bool) -> crate::Result<()> {
        windows::bind(sref, self.index.get(), is_v6).map_err(Error::BindDeviceSetDeviceError)
    }
}

#[cfg(target_os = "android")]
pub mod android {
    use std::ffi::{CString, c_char, c_int};
    use std::io;
    use std::net::{SocketAddr, TcpStream};
    use std::os::fd::AsRawFd;
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    pub struct Network {
        /// Name of the interface
        pub name: String,
        /// From `Network.getNetworkHandle()` in Java
        pub handle: u64,
        pub is_vpn: bool,
        /// Internet over mobile data
        pub is_mobile: bool,
    }

    static ALL: Mutex<Vec<Network>> = Mutex::new(Vec::new());
    static CHANGED: Condvar = Condvar::new();

    #[link(name = "android")]
    unsafe extern "C" {
        fn android_setsocknetwork(network: u64, socket: c_int) -> c_int;
        fn android_getaddrinfofornetwork(
            network: u64,
            host: *const c_char,
            service: *const c_char,
            hints: *const libc::addrinfo,
            found: *mut *mut libc::addrinfo,
        ) -> c_int;
    }

    /// Sets the connected networks, which only the Java interface of the system lists.
    pub fn set_networks(all: Vec<Network>) {
        *ALL.lock().unwrap() = all;
        CHANGED.notify_all();
    }

    /// The handle of the mobile network. The system needs some seconds to connect it while there is Wi-Fi.
    fn mobile(within: Duration) -> io::Result<u64> {
        let handle = |all: &[Network]| all.iter().find(|n| n.is_mobile).map(|n| n.handle);
        let all = ALL.lock().unwrap();
        let (all, _) = CHANGED
            .wait_timeout_while(all, within, |all| handle(all).is_none())
            .unwrap();
        handle(&all).ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "there is no mobile data connection"))
    }

    /// Looks up a host name with the DNS servers of the mobile network.
    pub fn resolve_over_mobile(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let network = mobile(Duration::from_secs(15))?;
        let host = CString::new(host)?;
        // SAFETY: zero is valid for all fields.
        let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
        hints.ai_socktype = libc::SOCK_STREAM;
        let mut first = std::ptr::null_mut();
        // SAFETY: the texts and the hints live during the call.
        let code =
            unsafe { android_getaddrinfofornetwork(network, host.as_ptr(), std::ptr::null(), &hints, &mut first) };
        if code != 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the server was not found over mobile data",
            ));
        }
        let mut found = Vec::new();
        let mut next = first;
        // SAFETY: the list is valid until it is freed below, and each address has the given length.
        while let Some(one) = unsafe { next.as_ref() } {
            let copied = unsafe {
                socket2::SockAddr::try_init(|storage, length| {
                    std::ptr::copy_nonoverlapping(one.ai_addr.cast::<u8>(), storage.cast(), one.ai_addrlen as usize);
                    *length = one.ai_addrlen;
                    Ok(())
                })
            };
            if let Some(mut address) = copied.ok().and_then(|((), a)| a.as_socket()) {
                address.set_port(port);
                found.push(address);
            }
            next = one.ai_next;
        }
        // SAFETY: the list comes from the call above and is not used anymore.
        unsafe { libc::freeaddrinfo(first) };
        Ok(found)
    }

    pub fn connect_over_mobile(to: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
        let socket = socket2::Socket::new(socket2::Domain::for_address(to), socket2::Type::STREAM, None)?;
        bind_to(&socket, mobile(Duration::ZERO)?)?;
        socket.connect_timeout(&to.into(), timeout)?;
        Ok(socket.into())
    }

    pub fn is_vpn(name: &str) -> bool {
        ALL.lock().unwrap().iter().any(|n| n.is_vpn && n.name == name)
    }

    /// The socket then only uses this network, and fails when it is disconnected.
    pub(super) fn bind(socket: &socket2::Socket, name: &str) -> io::Result<()> {
        let handle = ALL.lock().unwrap().iter().find(|n| n.name == name).map(|n| n.handle);
        bind_to(socket, handle.ok_or(io::ErrorKind::NotConnected)?)
    }

    fn bind_to(socket: &socket2::Socket, handle: u64) -> io::Result<()> {
        // SAFETY: the socket is open during the call.
        match unsafe { android_setsocknetwork(handle, socket.as_raw_fd()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::NetworkManagement::IpHelper::{ConvertInterfaceAliasToLuid, ConvertInterfaceLuidToIndex};
    use windows_sys::Win32::Networking::WinSock::{
        IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, IPV6_V6ONLY, getsockopt, setsockopt,
    };

    pub fn index(name: &str) -> io::Result<u32> {
        if name.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut luid = unsafe { std::mem::zeroed() };
        let mut index = 0;
        for code in [
            unsafe { ConvertInterfaceAliasToLuid(name.as_ptr(), &mut luid) },
            unsafe { ConvertInterfaceLuidToIndex(&luid, &mut index) },
        ] {
            if code != 0 {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
        }
        Ok(index)
    }

    pub fn bind(socket: &socket2::Socket, index: u32, is_v6: bool) -> io::Result<()> {
        let set = |level: i32, option: i32, value: u32| {
            let handle = socket.as_raw_socket() as usize;
            match unsafe { setsockopt(handle, level, option, (&raw const value).cast(), 4) } {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        };
        // The index is expected in network byte order for IPv4 only.
        let v4 = || set(IPPROTO_IP, IP_UNICAST_IF, index.to_be());
        if !is_v6 {
            return v4();
        }
        set(IPPROTO_IPV6, IPV6_UNICAST_IF, index)?;
        match is_only_v6(socket)? {
            true => Ok(()),
            false => v4(),
        }
    }

    fn is_only_v6(socket: &socket2::Socket) -> io::Result<bool> {
        let (mut value, mut size) = (0u32, 4);
        let handle = socket.as_raw_socket() as usize;
        match unsafe { getsockopt(handle, IPPROTO_IPV6, IPV6_V6ONLY, (&raw mut value).cast(), &mut size) } {
            0 => Ok(value != 0),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl FromStr for BindDevice {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new_from_name(s)
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

    use super::*;

    /// The address of this computer in its network, and an adapter that does not lead there.
    fn network() -> Option<(IpAddr, BindDevice)> {
        let probe = UdpSocket::bind("0.0.0.0:0").unwrap();
        // Connecting a UDP socket sends nothing.
        probe.connect("192.0.2.1:9").ok()?;
        let own = probe.local_addr().unwrap().ip();
        let all = <network_interface::NetworkInterface as network_interface::NetworkInterfaceConfig>::show().unwrap();
        let other = |i: &network_interface::NetworkInterface| {
            i.addr.iter().any(|a| matches!(a.ip(), IpAddr::V4(ip) if ip != own))
                && i.addr.iter().all(|a| a.ip() != own && !a.ip().is_loopback())
        };
        let device = all
            .into_iter()
            .filter(other)
            .find_map(|i| BindDevice::new_from_name(&i.name).ok())?;
        Some((own, device))
    }

    #[test]
    fn an_unknown_adapter_is_an_error() {
        assert!(BindDevice::new_from_name("no such adapter").is_err());
        assert!(BindDevice::new_from_name("").is_err());
    }

    /// The system chooses the adapter when a socket connects, and with it the address of the socket.
    #[cfg(unix)]
    #[test]
    fn nothing_leaves_through_another_adapter() {
        use socket2::{Domain, Socket, Type};
        let Some((own, device)) = network() else {
            println!("skipped: needs a network and a second adapter");
            return;
        };
        println!("{own}, other adapter: {}", device.name());
        // An address of the documentation range, only reachable through the default route.
        let far: SocketAddr = (Ipv4Addr::new(192, 0, 2, 1), 9).into();
        for kind in [Type::STREAM, Type::DGRAM] {
            let connect = |device: Option<&BindDevice>| {
                let socket = Socket::new(Domain::IPV4, kind, None).unwrap();
                socket.set_nonblocking(true).unwrap();
                if let Some(device) = device {
                    device.bind_sref(&socket, false).unwrap();
                }
                match socket.connect(&far.into()) {
                    Err(e) if e.raw_os_error() != Some(libc::EINPROGRESS) => Err(e),
                    _ => Ok(socket.local_addr().unwrap().as_socket().unwrap().ip()),
                }
            };
            assert_eq!(connect(None).unwrap(), own, "the default route");
            let bound = connect(Some(&device));
            println!("{kind:?}: {bound:?}");
            assert_ne!(bound.ok(), Some(own), "it uses the default route");
        }
    }

    /// Windows reports an error, while other systems try to reach the address through the adapter.
    #[cfg(windows)]
    #[tokio::test]
    async fn nothing_leaves_through_another_adapter() {
        use crate::{BindOpts, ConnectOpts, tcp_connect};
        use std::time::Duration;
        let Some((own, device)) = network() else {
            println!("skipped: needs a network and a second adapter");
            return;
        };
        println!("{own}, other adapter: {}", device.name());
        // An address of the documentation range, only reachable through the default route.
        let far: SocketAddr = (Ipv4Addr::new(192, 0, 2, 1), 9).into();
        let options = ConnectOpts {
            source_port: None,
            bind_device: Some(&device),
        };
        let end = tokio::time::timeout(Duration::from_secs(2), tcp_connect(far, options)).await;
        println!("TCP: {end:?}");
        assert!(matches!(end, Ok(Err(_))), "it tried the default route");
        for any in ["0.0.0.0:0", "[::]:0"] {
            let options = |device| BindOpts {
                device,
                ..Default::default()
            };
            let any: SocketAddr = any.parse().unwrap();
            let free = crate::UdpSocket::bind_udp(any, options(None)).unwrap();
            free.send_to(b"x", far).await.expect("possible without an adapter");
            let bound = crate::UdpSocket::bind_udp(any, options(Some(&device))).unwrap();
            let end = bound.send_to(b"x", far).await;
            println!("UDP {any}: {end:?}");
            assert!(end.is_err(), "it was sent through the default route");
        }
    }
}
