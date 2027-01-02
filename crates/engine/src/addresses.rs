//! Races the IPv4 and IPv6 addresses of a server.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream};
use std::sync::{LazyLock, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::route::Way;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

const LEAD: Duration = Duration::from_millis(250);
const PATIENCE: Duration = Duration::from_secs(5);
const REMEMBERED: Duration = Duration::from_secs(300);

#[derive(Debug, Default)]
pub(crate) struct Addresses(pub DefaultResolver, pub Way);

impl Resolver for Addresses {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        if let Some(way) = &self.1 {
            let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
            let is_secure = uri.scheme_str() == Some("https");
            let port = uri.port_u16().unwrap_or(if is_secure { 443 } else { 80 });
            let all = way.resolve(host, port).map_err(|_| ureq::Error::HostNotFound)?;
            let mut found = self.0.empty();
            all.into_iter().take(16).for_each(|a| found.push(a));
            return if found.is_empty() {
                Err(ureq::Error::HostNotFound)
            } else {
                Ok(found)
            };
        }
        let mut found = self.0.resolve(uri, config, timeout)?;
        let first = found[0];
        let Some(&other) = found.iter().find(|a| a.is_ipv4() != first.is_ipv4()) else {
            return Ok(found);
        };
        let server = uri.authority().map(|a| a.as_str().to_string()).unwrap_or_default();
        if let Some(ipv4) = known(&server).or_else(|| learn(server, first, other)) {
            found.sort_by_key(|a| a.is_ipv4() != ipv4);
        }
        Ok(found)
    }
}

static WINNERS: LazyLock<Mutex<HashMap<String, (bool, Instant)>>> = LazyLock::new(Mutex::default);

fn known(server: &str) -> Option<bool> {
    let winners = WINNERS.lock().unwrap();
    winners
        .get(server)
        .filter(|(_, at)| at.elapsed() < REMEMBERED)
        .map(|w| w.0)
}

fn learn(server: String, first: SocketAddr, other: SocketAddr) -> Option<bool> {
    let ipv4 = race(first, other)?.is_ipv4();
    let mut winners = WINNERS.lock().unwrap();
    winners.retain(|_, (_, at)| at.elapsed() < REMEMBERED);
    winners.insert(server, (ipv4, Instant::now()));
    Some(ipv4)
}

fn race(first: SocketAddr, other: SocketAddr) -> Option<SocketAddr> {
    let (tell, results) = mpsc::channel();
    let run = |address: SocketAddr| {
        let tell = tell.clone();
        thread::spawn(move || {
            let connected = TcpStream::connect_timeout(&address, PATIENCE).is_ok();
            let _ = tell.send(connected.then_some(address));
        });
    };
    run(first);
    if let Ok(Some(winner)) = results.recv_timeout(LEAD) {
        return Some(winner);
    }
    run(other);
    drop(tell);
    results.into_iter().flatten().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_dead_address_costs_little() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let alive = listener.local_addr().unwrap();
        // Discard prefix (RFC 6666)
        let dead: SocketAddr = "[100::1]:9".parse().unwrap();
        let began = Instant::now();
        assert_eq!(race(dead, alive), Some(alive));
        assert_eq!(race(alive, dead), Some(alive));
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
    }

    #[test]
    fn neither_answers() {
        let port = |address: &str| TcpListener::bind(address).unwrap().local_addr().unwrap();
        assert_eq!(race(port("127.0.0.1:0"), port("127.0.0.1:0")), None);
    }
}
