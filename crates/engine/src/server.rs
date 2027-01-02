//! Opens the connections and remembers which server a request went to.

use std::cell::Cell;
use std::io::{Error as IoError, ErrorKind};
use std::net::IpAddr;
use std::time::Duration;

use crate::route::{Stream, Way};
use ureq::unversioned::resolver::ResolvedSocketAddrs;
use ureq::unversioned::transport::{
    Buffers, ConnectProxyConnector, ConnectionDetails, Connector, Either, NextTimeout, RustlsConnector, SocksConnector,
    TcpConnector, Transport,
};

/// The server that sends the file, after all redirects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub encrypted: bool,
    pub address: Option<IpAddr>,
    pub software: Option<String>,
}

thread_local! {
    static ASKED: Cell<Option<IpAddr>> = const { Cell::new(None) };
}

/// The address the last request of this thread was sent to. Also known for reused connections.
pub(crate) fn asked() -> Option<IpAddr> {
    ASKED.get()
}

pub(crate) fn reached(address: IpAddr) {
    ASKED.set(Some(address));
}

/// The request went through a proxy, so that the address of the server is not known.
pub(crate) fn hidden() {
    ASKED.set(None);
}

pub(crate) fn connector(way: Way) -> impl Connector<Out = impl Transport> {
    ().chain(SocksConnector::default())
        .chain(ConnectProxyConnector::default())
        .chain(Direct(TcpConnector::default(), way))
        .chain(RustlsConnector::default())
}

/// Connects to the first address that answers.
#[derive(Debug)]
struct Direct(TcpConnector, Way);

impl<In: Transport> Connector<In> for Direct {
    type Out = Either<In, Known>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<In>) -> Result<Option<Self::Out>, ureq::Error> {
        if chained.is_some() {
            return Ok(chained.map(Either::A));
        }
        let mut failure = ureq::Error::Io(IoError::from(ErrorKind::ConnectionRefused));
        let began = std::time::Instant::now();
        for (i, address) in details.addrs.iter().enumerate() {
            let mut timeout = details.timeout;
            timeout.after = share(*timeout.after, began.elapsed(), i + 1 == details.addrs.len()).into();
            let one = ConnectionDetails {
                uri: details.uri,
                addrs: only(details, *address),
                config: details.config,
                request_level: details.request_level,
                resolver: details.resolver,
                now: (details.current_time)(),
                timeout,
                current_time: details.current_time.clone(),
                run_connector: details.run_connector.clone(),
                register_shutdown: details.register_shutdown.clone(),
            };
            let transport: Result<Option<Box<dyn Transport>>, _> = match &self.1 {
                Some(way) => Stream::open(&**way, *address, &one, *timeout.after)
                    .map(|s| Some(Box::new(s) as Box<dyn Transport>))
                    .map_err(ureq::Error::Io),
                None => Connector::<()>::connect(&self.0, &one, None).map(|t| match t {
                    Some(Either::B(t)) => Some(Box::new(t) as Box<dyn Transport>),
                    _ => None,
                }),
            };
            match transport {
                Ok(Some(inner)) => {
                    let address = address.ip();
                    return Ok(Some(Either::B(Known { inner, address })));
                }
                Ok(None) => {}
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }
}

/// Half of the remaining time for every address but the last.
fn share(all: Duration, gone: Duration, is_last: bool) -> Duration {
    let left = all.saturating_sub(gone).max(Duration::from_millis(10));
    if is_last { left } else { left / 2 }
}

fn only(details: &ConnectionDetails, address: std::net::SocketAddr) -> ResolvedSocketAddrs {
    let mut one = details.resolver.empty();
    one.push(address);
    one
}

#[derive(Debug)]
struct Known {
    inner: Box<dyn Transport>,
    address: IpAddr,
}

impl Transport for Known {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        ASKED.set(Some(self.address));
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.inner.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_shared_between_the_addresses() {
        let s = Duration::from_secs;
        assert_eq!(share(s(15), s(0), true), s(15));
        assert_eq!(share(s(16), s(0), false), s(8));
        assert_eq!(share(s(16), s(8), false), s(4));
        assert_eq!(share(s(5), s(9), true), Duration::from_millis(10));
    }
}
