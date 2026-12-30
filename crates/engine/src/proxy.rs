//! The proxy for all connections of this program.

use std::sync::RwLock;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Proxy {
    /// The proxy of the system, if there is one
    #[default]
    System,
    None,
    /// Host and port
    Http(Access),
    Socks(Access),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Access {
    pub address: String,
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

static NOW: RwLock<Proxy> = RwLock::new(Proxy::System);

/// Applies to connections opened from now on.
pub fn set_proxy(proxy: Proxy) {
    *NOW.write().unwrap() = proxy;
}

/// As an address. Empty for a direct connection, `None` for the proxy of the system.
pub fn proxy_address() -> Option<String> {
    match &*NOW.read().unwrap() {
        Proxy::System => None,
        Proxy::None => Some(String::new()),
        Proxy::Http(a) => Some(address("http", a)),
        Proxy::Socks(a) => Some(address("socks5h", a)),
    }
}

fn address(scheme: &str, access: &Access) -> String {
    let mut url = url::Url::parse(&format!("{scheme}://{}", access.address))
        .unwrap_or_else(|_| url::Url::parse("http://127.0.0.1:9").expect("a fixed address"));
    if !access.user.is_empty() {
        let _ = url.set_username(&access.user);
        let _ = url.set_password(Some(&access.password).filter(|p| !p.is_empty()).map(|p| p.as_str()));
    }
    url.as_str().trim_end_matches('/').to_owned()
}

pub(crate) fn configured(
    config: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>,
) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    use ureq::ProxyProtocol::{Http, Socks5h};
    let own = |protocol, access: &Access| {
        let (host, port) = access.address.rsplit_once(':')?;
        let mut proxy = ureq::Proxy::builder(protocol).host(host).port(port.parse().ok()?);
        if !access.user.is_empty() {
            proxy = proxy.username(&access.user).password(&access.password);
        }
        proxy.build().ok()
    };
    match &*NOW.read().unwrap() {
        Proxy::System => config,
        Proxy::None => config.proxy(None),
        Proxy::Http(a) => config.proxy(own(Http, a)),
        Proxy::Socks(a) => config.proxy(own(Socks5h, a)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let mut access = Access {
            address: "10.0.0.1:1080".into(),
            ..Default::default()
        };
        assert_eq!(address("socks5h", &access), "socks5h://10.0.0.1:1080");
        (access.user, access.password) = ("a b".into(), "p@ss:/".into());
        assert_eq!(address("http", &access), "http://a%20b:p%40ss%3A%2F@10.0.0.1:1080");
        assert!(!format!("{access:?}").contains("p@ss"));
    }
}
