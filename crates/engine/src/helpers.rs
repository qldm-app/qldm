//! Cooperative downloads: other devices load parts of a file over their own connections.

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::net::{self, Fail, Identity};
use crate::pace::{MOST_CONNECTIONS, Part};
use crate::{Request, Route, Source};

/// Another device that loads parts of the file and passes them on
pub trait Helper: Send + Sync {
    /// Identifies the device within a download.
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    /// Finds the file, and returns its size.
    fn find(&self) -> Result<u64, Unhelped>;
    /// The bytes from `from` up to `to`, without `to` itself. Dropping the reader cancels the transfer.
    fn fetch(&self, from: u64, to: u64) -> Result<Box<dyn Read + Send>, Unhelped>;
}

#[derive(Clone, Debug)]
pub struct Unhelped {
    pub why: String,
    /// The device can use no more connections, but the others continue.
    pub is_full: bool,
}

impl From<Fail> for Unhelped {
    fn from(fail: Fail) -> Unhelped {
        Unhelped {
            is_full: matches!(fail, Fail::Busy(..)),
            why: fail.to_string(),
        }
    }
}

/// A file of which this device loads parts for another one
pub struct Relay {
    agent: ureq::Agent,
    request: Request,
    /// The address after redirects, which can expire
    found: Mutex<(String, Identity)>,
    size: u64,
}

impl Relay {
    /// `way` is another network than the default one.
    pub fn open(source: Source, way: Option<Arc<dyn Route>>) -> Result<Relay, Unhelped> {
        let is_over_other = way.is_some();
        let (agent, request) = (net::agent_over(way), Request::default().at(source));
        if is_over_other && agent.config().proxy().is_some() {
            let why = "mobile data cannot be used together with a proxy";
            return Err(Fail::Invalid(why.into()).into());
        }
        let found = find(&agent, &request)?;
        Ok(Relay {
            size: found.1.total.unwrap_or(0),
            agent,
            request,
            found: Mutex::new(found),
        })
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn fetch(&self, from: u64, to: u64) -> Result<Box<dyn Read + Send>, Unhelped> {
        let (url, known) = self.found.lock().unwrap().clone();
        let fetch = |url: &str, known: &Identity| net::fetch(&self.agent, url, &self.request, from, to, known);
        match fetch(&url, &known) {
            Err(Fail::Refused(_)) if url != self.request.url => {
                let (url, now) = find(&self.agent, &self.request)?;
                if now.differs(&known) {
                    return Err(Fail::Changed.into());
                }
                let body = fetch(&url, &now)?;
                *self.found.lock().unwrap() = (url, now);
                Ok(body)
            }
            // The file was found before, so the server does not accept more connections.
            Err(why @ Fail::Refused(403)) => Err(Unhelped {
                why: why.to_string(),
                is_full: true,
            }),
            answer => Ok(answer?),
        }
    }
}

fn find(agent: &ureq::Agent, request: &Request) -> Result<(String, Identity), Unhelped> {
    let found = net::probe(agent, &request.url, request)?;
    if !found.ranges {
        return Err(Fail::Invalid("the server does not support partial downloads".into()).into());
    }
    Ok((found.url, found.identity))
}

/// A device that helps with a download
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Help {
    pub id: String,
    pub name: String,
    /// Whether it was removed. It stays in the list, because the parts refer to its position.
    pub is_gone: bool,
    /// Whether the download is as fast without it, as in a network where all devices share one connection
    pub no_gain: bool,
    pub standing: crate::Standing,
    pub connections: usize,
    /// The bytes received from it
    pub done: u64,
    pub speed: u64,
    /// Why one of its connections failed the last time
    pub trouble: Option<String>,
}

/// A helper while the download runs
pub(crate) struct Mate {
    pub helper: Arc<dyn Helper>,
    pub standing: crate::Standing,
    pub workers: usize,
    /// The connections that were possible when one was refused
    pub full: Option<(usize, Instant)>,
    /// The connections with which it does not slow down this device
    pub share: usize,
    pub no_gain: bool,
    pub done: u64,
    /// Consecutive attempts without data
    pub failed: u32,
    /// When it is tried again, and the time until the attempt after that. `None` if that would be useless.
    pub again: Option<(Instant, Duration)>,
    /// Why one of its connections failed the last time
    pub trouble: Option<String>,
}

impl Mate {
    pub fn new(helper: Arc<dyn Helper>) -> Mate {
        Mate {
            helper,
            standing: crate::Standing::New,
            workers: 0,
            full: None,
            share: MOST_CONNECTIONS,
            no_gain: false,
            done: 0,
            failed: 0,
            again: None,
            trouble: None,
        }
    }

    /// The connections it may use. After a refusal, one more is tried from time to time.
    pub fn most(&self) -> usize {
        const ONE_MORE_EVERY: Duration = Duration::from_secs(20);
        let full = self.full.map_or(MOST_CONNECTIONS, |(most, at)| {
            most + (at.elapsed().as_secs() / ONE_MORE_EVERY.as_secs()) as usize
        });
        full.min(self.share)
    }

    /// Its state for the user. A device that has been checked waits until the speed of this one is known.
    pub fn standing(&self) -> crate::Standing {
        let waits = self.standing == crate::Standing::Good && self.workers == 0 && self.done == 0;
        if waits {
            crate::Standing::Checking
        } else {
            self.standing.clone()
        }
    }

    /// Notes that it did not deliver. It gets other chances, at first after a short time.
    pub fn fail(&mut self, why: String) {
        const FIRST: Duration = Duration::from_secs(5);
        const LONGEST: Duration = Duration::from_secs(60);
        let wait = self.again.map_or(FIRST, |(_, next)| next);
        self.again = Some((Instant::now() + wait, (wait * 2).min(LONGEST)));
        self.trouble = Some(why.clone());
        self.standing = crate::Standing::Bad(why);
    }

    pub fn is_due(&self) -> bool {
        self.again.is_some_and(|(at, _)| at <= Instant::now())
    }

    pub fn part(&self) -> Part {
        Part {
            done: self.done,
            workers: self.workers,
            share: self.share,
        }
    }

    /// Ends one connection if it has more than it may use.
    pub fn leaves(&mut self) -> bool {
        let leaves = self.workers > self.most();
        self.workers -= usize::from(leaves);
        leaves
    }

    /// Gives up one connection, because the server accepts no more.
    pub fn has_one_less(&mut self) {
        self.full = Some((self.workers.min(self.most()).saturating_sub(1).max(1), Instant::now()));
    }

    /// Whether the device still helps, with this connection to it. It gets a new one when it returns.
    pub fn employs(&self, helper: &Arc<dyn Helper>) -> bool {
        self.standing == crate::Standing::Good && Arc::ptr_eq(&self.helper, helper)
    }
}
