//! Connection to the daemon.

use std::sync::Arc;

use futures_channel::mpsc::{UnboundedReceiver, unbounded};
use qldm_ipc::{Reply, Request};
use qldm_system::follow::{self, Daemon, Interest};

use crate::store::{self, Eyes, News, Seen};

const PROGRAM: &str = concat!("qldm-window ", env!("CARGO_PKG_VERSION"));

struct Real(Daemon);

impl store::Daemon for Real {
    fn call(&self, request: Request) -> Result<Reply, String> {
        let answer = match request {
            Request::LookUp(ref page) => {
                let by_user = page.entries.is_empty();
                self.0.call_apart(request, by_user)
            }
            Request::Pieces { .. } | Request::History { .. } => self.0.call_if_running(request),
            _ => self.0.call(request),
        };
        answer.map_err(|e| e.to_string())
    }
}

pub fn daemon(seen: Arc<Seen>) -> (Arc<dyn store::Daemon>, UnboundedReceiver<News>) {
    let (send, news) = unbounded();
    let daemon = Arc::new(Real(Daemon::new(PROGRAM)));
    let followed = daemon.clone();
    std::thread::spawn(move || {
        let interest = || {
            let (progress, wait_ms, pause_ms) = match seen.get() {
                Eyes::Open => (true, 5000, 250),
                Eyes::Away => (true, 5000, 1000),
                Eyes::None => (false, 500, 50),
            };
            Interest {
                progress,
                wait_ms,
                pause_ms,
            }
        };
        followed.0.follow(interest, |n| {
            let n = match n {
                follow::News::Changes(c) => News::Changes(c),
                follow::News::Stopped => News::Stopped,
                follow::News::Trouble(why) => News::Trouble(why),
            };
            send.unbounded_send(n).is_ok()
        });
    });
    (daemon, news)
}
