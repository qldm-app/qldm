//! HTTP requests and responses.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::addresses::Addresses;
use crate::route::Way;
use crate::server::{self, Server};
use crate::{Request, Source, Unfound};

pub(crate) fn read_size(room: usize, global: &crate::Limit, job: &crate::Limit) -> usize {
    [global.rate(), job.rate()]
        .into_iter()
        .filter(|&r| r != 0)
        .fold(room, |n, rate| n.min((rate as usize / 20).max(1)))
}

pub(crate) fn agent() -> ureq::Agent {
    agent_over(None)
}

/// `way` is another network than the default one.
pub(crate) fn agent_over(way: Way) -> ureq::Agent {
    let config = crate::proxy::configured(ureq::Agent::config_builder())
        .http_status_as_error(false)
        .user_agent(concat!("QLDM/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .max_idle_connections(32)
        .max_idle_connections_per_host(32)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
                .build(),
        )
        .build();
    let addresses = Addresses(Default::default(), way.clone());
    ureq::Agent::with_parts(config, server::connector(way), addresses)
}

/// Identifies the version of a file by size, ETag and modification date.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

impl Identity {
    fn of(resp: &Response, total: Option<u64>) -> Identity {
        Identity {
            total,
            etag: header(resp, "etag"),
            last_modified: header(resp, "last-modified"),
        }
    }

    pub fn differs(&self, other: &Identity) -> bool {
        fn unequal<T: PartialEq>(a: Option<T>, b: Option<T>) -> Option<bool> {
            Some(a? != b?)
        }
        let tag = |i: &Identity| i.etag.as_ref().map(|e| e.trim_start_matches("W/").to_string());
        unequal(self.total, other.total) == Some(true)
            || unequal(tag(self), tag(other))
                .or_else(|| unequal(self.last_modified.as_ref(), other.last_modified.as_ref()))
                == Some(true)
    }

    pub fn is_named(&self) -> bool {
        self.etag.is_some() || self.last_modified.is_some()
    }

    /// `If-Range` accepts only strong, quoted entity tags and HTTP dates (RFC 9110, section 13.1.5).
    fn if_range(&self) -> Option<&str> {
        let strong = |e: &&str| e.len() >= 2 && e.starts_with('"') && e.ends_with('"');
        self.etag.as_deref().filter(strong).or(self.last_modified.as_deref())
    }
}

pub(crate) type Body = Box<dyn std::io::Read + Send>;
type Response = ureq::http::Response<ureq::Body>;

pub(crate) struct Probe {
    pub url: String,
    pub ranges: bool,
    pub name: Option<String>,
    pub identity: Identity,
    pub content_type: Option<String>,
    pub server: Server,
    pub body: Option<Body>,
    /// Other addresses of the file that the server names (RFC 6249)
    pub duplicates: Vec<String>,
}

#[derive(Debug)]
pub(crate) enum Fail {
    Refused(u16),
    Invalid(String),
    Changed,
    Busy(u16, Option<Duration>),
    Again(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Refused(code) => write!(f, "the server rejected the download (HTTP {code})"),
            Fail::Busy(code, _) => write!(f, "the server is busy (HTTP {code})"),
            Fail::Changed => f.write_str("the file changed on the server"),
            Fail::Invalid(e) | Fail::Again(e) => f.write_str(e),
        }
    }
}

const MAX_REDIRECTS: usize = 10;

fn web_address(url: &str) -> Result<Url, Fail> {
    match Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => Ok(u),
        Ok(u) => Err(Fail::Invalid(format!("invalid address ({}:)", u.scheme()))),
        Err(e) => Err(Fail::Invalid(format!("invalid address ({e})"))),
    }
}

/// Cookies and credentials are only sent to the original site after a redirect.
fn may_have_cookies(home: &Url, to: &Url) -> bool {
    home.origin() == to.origin()
        || (home.scheme() == "http"
            && to.scheme() == "https"
            && home.port().is_none()
            && to.port().is_none()
            && home.host() == to.host())
}

fn get(
    agent: &ureq::Agent,
    url: &str,
    req: &Request,
    range: Option<(u64, Option<u64>)>,
    if_range: Option<&str>,
) -> Result<(String, Response), Fail> {
    let home = web_address(&req.url)?;
    let mut at = web_address(url)?;
    let range = range.map(|(from, to)| format!("bytes={from}-{}", to.map(|t| t.to_string()).unwrap_or_default()));
    for _ in 0..=MAX_REDIRECTS {
        let mut r = agent.get(at.as_str()).header("Accept-Encoding", "identity");
        if let Some(range) = &range {
            r = r.header("Range", range);
        }
        for (name, value) in &req.headers {
            if may_be_set(name) {
                r = r.header(name, value);
            }
        }
        if let Some(v) = if_range {
            r = r.header("If-Range", v);
        }
        if let Some(v) = &req.referer
            && !(v.starts_with("https:") && at.scheme() == "http")
        {
            r = r.header("Referer", v);
        }
        if let Some(v) = &req.cookie
            && may_have_cookies(&home, &at)
        {
            r = r.header("Cookie", v);
        }
        if let Some(v) = &req.authorization
            && may_have_cookies(&home, &at)
        {
            r = r.header("Authorization", v);
        }
        if let Some(v) = &req.user_agent {
            r = r.header("User-Agent", v);
        }
        let resp = r.call().map_err(|e| Fail::Again(e.to_string()))?;
        let by_proxy = agent.config().proxy().is_some_and(|p| {
            let uri = at.as_str().parse::<ureq::http::Uri>();
            !uri.is_ok_and(|uri| p.is_no_proxy(&uri))
        });
        if by_proxy {
            server::hidden();
        }
        if !matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok((at.to_string(), resp));
        }
        let Some(location) = header(&resp, "location") else {
            return Err(Fail::Again("redirect without an address".into()));
        };
        let next = at
            .join(&location)
            .map_err(|e| Fail::Again(format!("redirect to an invalid address ({e})")))?;
        at = web_address(next.as_str())?;
    }
    Err(Fail::Again("too many redirects".into()))
}

/// Headers controlled by the engine cannot be overridden.
fn may_be_set(name: &str) -> bool {
    const OURS: [&str; 11] = [
        "accept-encoding",
        "authorization",
        "connection",
        "content-length",
        "cookie",
        "host",
        "if-range",
        "range",
        "referer",
        "transfer-encoding",
        "user-agent",
    ];
    !OURS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

fn header(resp: &Response, name: &str) -> Option<String> {
    let bytes = resp.headers().get(name)?.as_bytes();
    Some(match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    })
}

fn content_range(v: &str) -> Option<(u64, u64, Option<u64>)> {
    let (range, total) = v.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (from, to) = range.split_once('-')?;
    Some((
        from.trim().parse().ok()?,
        to.trim().parse().ok()?,
        total.trim().parse().ok(),
    ))
}

/// Upper limit for `Retry-After`.
const LONGEST_WAIT: Duration = Duration::from_secs(10 * 60);

fn failure(resp: &Response) -> Option<Fail> {
    match resp.status().as_u16() {
        200..=299 => None,
        status @ (429 | 503) => {
            let wait = header(resp, "retry-after")
                .and_then(|v| v.trim().parse().ok())
                .map(Duration::from_secs);
            Some(Fail::Busy(status, wait.map(|w| w.min(LONGEST_WAIT))))
        }
        status @ (408 | 425) => Some(Fail::Again(format!("HTTP {status}"))),
        status @ 400..=499 => Some(Fail::Refused(status)),
        status => Some(Fail::Again(format!("HTTP {status}"))),
    }
}

/// The addresses in `Link: <https://…>; rel=duplicate; pri=1`, the best ones first.
fn duplicates(resp: &Response, url: &str) -> Vec<String> {
    let links = resp.headers().get_all("link").iter().filter_map(|v| v.to_str().ok());
    let mut all: Vec<(u32, String)> = links.flat_map(|l| duplicates_in(l, url)).collect();
    all.sort_by_key(|(priority, _)| *priority);
    all.into_iter().map(|(_, url)| url).take(MOST_DUPLICATES).collect()
}

const MOST_DUPLICATES: usize = 8;

fn duplicates_in(links: &str, url: &str) -> Vec<(u32, String)> {
    let base = Url::parse(url).ok();
    let one = |link: &str| {
        let (address, about) = link.split_once('>')?;
        let value = |name: &str| {
            let mut all = about.split([';', ',']).filter_map(|p| p.trim().split_once('='));
            let found = all.find(|(n, _)| n.trim().eq_ignore_ascii_case(name))?;
            Some(found.1.trim().trim_matches('"').to_ascii_lowercase())
        };
        let address = base.as_ref()?.join(address.trim()).ok()?;
        let is_web = matches!(address.scheme(), "http" | "https");
        let priority = value("pri").and_then(|p| p.parse().ok()).unwrap_or(999_999);
        (is_web && value("rel").as_deref() == Some("duplicate")).then(|| (priority, address.to_string()))
    };
    links.split('<').skip(1).filter_map(one).collect()
}

pub(crate) fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// Requests the first byte to find out the size, the name and whether ranges are supported.
pub(crate) fn probe(agent: &ureq::Agent, url: &str, req: &Request) -> Result<Probe, Fail> {
    if crate::ftp::is_ftp(url) {
        return crate::ftp::probe(url, req);
    }
    let to = (req.most_at_once > 0).then(|| req.most_at_once - 1);
    let (url, resp) = get(agent, url, req, Some((0, to)), None)?;
    let status = resp.status().as_u16();
    if let Some(f) = failure(&resp) {
        return Err(f);
    }
    let name = header(&resp, "content-disposition")
        .and_then(|d| crate::names::from_disposition(&d))
        .or_else(|| crate::names::from_url(&url));
    let content_type = header(&resp, "content-type");
    let duplicates = duplicates(&resp, &url);
    let server = Server {
        host: host_of(&url),
        encrypted: url.starts_with("https:"),
        address: server::asked(),
        software: header(&resp, "server"),
    };
    if status == 206 {
        let Some((from, _, Some(total))) = header(&resp, "content-range").as_deref().and_then(content_range) else {
            return Err(Fail::Again("the server sent a partial response without a range".into()));
        };
        let identity = Identity::of(&resp, Some(total));
        let body = (from == 0).then(|| -> Body { Box::new(resp.into_body().into_reader()) });
        return Ok(Probe {
            url,
            ranges: true,
            name,
            identity,
            content_type,
            server,
            body,
            duplicates,
        });
    }
    let total = header(&resp, "content-length").and_then(|v| v.trim().parse().ok());
    let identity = Identity::of(&resp, total);
    Ok(Probe {
        url,
        ranges: false,
        name,
        identity,
        content_type,
        server,
        body: Some(Box::new(resp.into_body().into_reader())),
        duplicates,
    })
}

pub(crate) fn fetch(
    agent: &ureq::Agent,
    url: &str,
    req: &Request,
    from: u64,
    to: u64,
    expected: &Identity,
) -> Result<Body, Fail> {
    if crate::ftp::is_ftp(url) {
        return crate::ftp::fetch(url, req, from, to, expected);
    }
    let (_, resp) = get(
        agent,
        url,
        req,
        Some((from, Some(to.saturating_sub(1)))),
        expected.if_range(),
    )?;
    match resp.status().as_u16() {
        206 => {}
        200 | 416 => return Err(Fail::Changed),
        status => {
            return Err(failure(&resp)
                .unwrap_or_else(|| Fail::Again(format!("the server did not accept the range (HTTP {status})"))));
        }
    }
    let Some((start, _, total)) = header(&resp, "content-range").as_deref().and_then(content_range) else {
        return Err(Fail::Again("the server response has no range".into()));
    };
    if expected.differs(&Identity::of(&resp, total)) {
        return Err(Fail::Changed);
    }
    if start != from {
        return Err(Fail::Again("the server sent a different range".into()));
    }
    Ok(Box::new(resp.into_body().into_reader()))
}

pub(crate) fn whole(
    agent: &ureq::Agent,
    url: &str,
    req: &Request,
    range: Option<(u64, u64)>,
) -> Result<(String, Option<u64>, ureq::BodyReader<'static>), Fail> {
    let (url, resp) = get(
        agent,
        url,
        req,
        range.map(|(from, len)| (from, Some(from + len - 1))),
        None,
    )?;
    if let Some(f) = failure(&resp) {
        return Err(f);
    }
    if let Some((from, len)) = range {
        let given = header(&resp, "content-range").as_deref().and_then(content_range);
        if resp.status().as_u16() != 206 || given.is_none_or(|(a, b, _)| (a, b) != (from, from + len - 1)) {
            return Err(Fail::Invalid("the server does not support partial downloads".into()));
        }
    }
    let len = header(&resp, "content-length").and_then(|v| v.trim().parse().ok());
    Ok((url, len, resp.into_body().into_reader()))
}

pub struct Glance {
    pub url: String,
    pub content_type: Option<String>,
    pub name: Option<String>,
    pub total: Option<u64>,
    pub start: Vec<u8>,
}

pub fn glance(source: Source, most: usize) -> Result<Glance, Unfound> {
    use std::io::Read;
    let req = Request::default().at(source);
    let not = |why: String, may_pass| Unfound { why, may_pass };
    let fail = |f: Fail| not(f.to_string(), matches!(f, Fail::Again(_) | Fail::Busy(..)));
    let found = probe(&agent(), &req.url, &req).map_err(fail)?;
    let mut start = Vec::new();
    if let Some(mut body) = found.body {
        let mut read = |n: usize| {
            let read = body.by_ref().take(n as u64).read_to_end(&mut start);
            read.map_err(|e| not(e.to_string(), true)).map(|_| start.contains(&0))
        };
        if !read(64 << 10)? {
            read(most.saturating_sub(64 << 10))?;
        }
    }
    Ok(Glance {
        url: found.url,
        content_type: found.content_type,
        name: found.name,
        total: found.identity.total,
        start,
    })
}

pub fn sizes(sources: Vec<Source>) -> Vec<Option<u64>> {
    let agent = &agent();
    let one = |source: Source| {
        let req = Request::default().at(source);
        let (_, resp) = get(agent, &req.url, &req, Some((0, Some(0))), None).ok()?;
        match resp.status().as_u16() {
            206 => header(&resp, "content-range").as_deref().and_then(content_range)?.2,
            200 => header(&resp, "content-length")?.trim().parse().ok(),
            _ => None,
        }
    };
    std::thread::scope(|scope| {
        let all: Vec<_> = sources.into_iter().map(|s| scope.spawn(move || one(s))).collect();
        all.into_iter().map(|t| t.join().ok().flatten()).collect()
    })
}

pub fn refuses(source: Source, len: u64) -> bool {
    let req = Request::default().at(source);
    let answer = get(&agent(), &req.url, &req, Some((0, Some(len.max(1) - 1))), None);
    match answer {
        Ok((_, resp)) => resp.status().as_u16() == 403,
        Err(f) => matches!(f, Fail::Refused(403)),
    }
}

/// Some bytes of a file and its size. `None` if the server does not support ranges.
pub fn fetch_range(source: Source, at: u64, most: u64) -> Option<(Vec<u8>, u64)> {
    use std::io::Read;
    let req = Request::default().at(source);
    let (_, resp) = get(
        &agent(),
        &req.url,
        &req,
        Some((at, Some(at.saturating_add(most.max(1) - 1)))),
        None,
    )
    .ok()?;
    if resp.status().as_u16() != 206 {
        return None;
    }
    let total = header(&resp, "content-range").as_deref().and_then(content_range)?.2?;
    let mut bytes = Vec::new();
    let mut body = resp.into_body().into_reader().take(most);
    body.read_to_end(&mut bytes).ok()?;
    Some((bytes, total))
}

pub fn fetch_small(source: Source, most: usize) -> Result<(String, Vec<u8>), Unfound> {
    use std::io::Read;
    let req = Request::default().at(source);
    let not = |why: String, may_pass| Unfound { why, may_pass };
    let fail = |f: Fail| not(f.to_string(), matches!(f, Fail::Again(_) | Fail::Busy(..)));
    let (url, _, body) = whole(&agent(), &req.url, &req, None).map_err(fail)?;
    let mut bytes = Vec::new();
    body.take(most as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| not(e.to_string(), true))?;
    if bytes.len() > most {
        return Err(not("the response is too long".into(), false));
    }
    Ok((url, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_content_range() {
        assert_eq!(content_range("bytes 0-0/12345"), Some((0, 0, Some(12345))));
        assert_eq!(content_range("bytes 5-99/*"), Some((5, 99, None)));
        assert_eq!(content_range("bytes */12345"), None);
    }

    #[test]
    fn addresses_of_the_same_file() {
        let header = "<https://a.example/f.iso>; rel=duplicate; pri=2; geo=de, </g.iso>; pri=1; rel=\"duplicate\", \
                      <https://b.example/f.meta4>; rel=describedby, <ftp://c.example/f>; rel=duplicate";
        assert_eq!(
            duplicates_in(header, "https://main.example/x/f.iso"),
            [
                (2, "https://a.example/f.iso".to_owned()),
                (1, "https://main.example/g.iso".to_owned())
            ]
        );
        assert!(duplicates_in("nonsense>, <; rel=duplicate", "https://a.example").is_empty());
    }

    #[test]
    fn versions_are_told_apart_by_what_both_sides_state() {
        let id = |total, etag: Option<&str>, date: Option<&str>| Identity {
            total,
            etag: etag.map(Into::into),
            last_modified: date.map(Into::into),
        };
        assert!(id(Some(1), None, None).differs(&id(Some(2), None, None)));
        assert!(id(Some(1), Some("\"a\""), None).differs(&id(Some(1), Some("\"b\""), None)));
        assert!(
            !id(Some(1), Some("\"a\""), Some("x")).differs(&id(Some(1), Some("W/\"a\""), Some("y"))),
            "the tag decides"
        );
        assert!(id(None, None, Some("x")).differs(&id(None, None, Some("y"))));
        assert!(
            !id(Some(1), Some("\"a\""), None).differs(&id(None, None, Some("y"))),
            "nothing in common"
        );
    }

    #[test]
    fn if_range_takes_only_what_the_rfc_allows() {
        let id = |etag: &str| Identity {
            etag: Some(etag.into()),
            last_modified: Some("date".into()),
            total: None,
        };
        assert_eq!(id("\"a\"").if_range(), Some("\"a\""));
        assert_eq!(id("W/\"a\"").if_range(), Some("date"));
        assert_eq!(id("1797744000438904d").if_range(), Some("date"));
    }

    #[test]
    fn cookies_stay_with_their_site() {
        let ok = |a: &str, b: &str| may_have_cookies(&Url::parse(a).unwrap(), &Url::parse(b).unwrap());
        assert!(ok("https://a.com/x", "https://a.com/y"));
        assert!(ok("http://a.com/x", "https://a.com/y"));
        assert!(!ok("https://a.com/x", "http://a.com/y"), "not in the clear");
        assert!(!ok("https://a.com/x", "https://b.com/x"));
        assert!(!ok("https://a.com/x", "https://a.com.b.com/x"));
        assert!(!ok("http://a.com:8080/x", "http://a.com:9090/x"));
    }
}
