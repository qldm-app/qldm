//! Finds known devices again after their address in the network has changed.
//!
//! A device asks the whole local network with one small UDP message. It contains random bytes and a proof that only the
//! device with the same secret recognizes, so that nobody else learns who asks for whom. The address in the answer only
//! counts if it proves the same secret. The connection that follows is encrypted as always.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::hmac;

const ASKS: &[u8; 8] = b"qldm-f1?";
const ANSWERS: &[u8; 8] = b"qldm-f1!";
const RANDOM: usize = 16;
const PROOF: usize = 16;
const LENGTH: usize = ASKS.len() + RANDOM + PROOF;
/// How long a device waits for answers, and how often it asks in this time
const WAIT: Duration = Duration::from_millis(1200);
const TIMES: u32 = 3;
/// Most of the messages that are examined in a second
const MOST_ASKED: u32 = 50;

type Message = [u8; LENGTH];

fn message(mark: &[u8; 8], random: &[u8], secret: &str) -> Message {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut all = [0; LENGTH];
    let proven = mark.len() + RANDOM;
    all[..mark.len()].copy_from_slice(mark);
    all[mark.len()..proven].copy_from_slice(random);
    let proof = hmac::sign(&key, &all[..proven]);
    all[proven..].copy_from_slice(&proof.as_ref()[..PROOF]);
    all
}

/// The random bytes of a message, if it begins with this mark
fn random_of<'a>(mark: &[u8; 8], message: &'a [u8]) -> Option<&'a [u8]> {
    let is_ours = message.len() == LENGTH && message.starts_with(mark);
    is_ours.then(|| &message[mark.len()..mark.len() + RANDOM])
}

fn is_same(a: &[u8], b: &[u8]) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(a, b).is_ok()
}

/// Tests use only this computer.
fn only() -> Option<Ipv4Addr> {
    std::env::var("QLDM_REMOTE_ADDRESS").ok()?.parse().ok()
}

/// Looks for the device with this secret, which accepts connections at one of the `ports`.
pub fn find(secret: &str, ports: &[u16], own: &[Ipv4Addr]) -> Option<SocketAddr> {
    let mut random = [0; RANDOM];
    aws_lc_rs::rand::fill(&mut random).ok()?;
    let (asked, expected) = (message(ASKS, &random, secret), message(ANSWERS, &random, secret));
    let (from, to) = match only() {
        Some(here) => (vec![here], here),
        None => (own.to_vec(), Ipv4Addr::BROADCAST),
    };
    // A message to everybody leaves through one adapter only, that of the address it comes from.
    let sockets: Vec<UdpSocket> = from
        .into_iter()
        .filter_map(|address| {
            let socket = UdpSocket::bind((address, 0)).ok()?;
            socket.set_broadcast(true).ok()?;
            socket.set_nonblocking(true).ok()?;
            Some(socket)
        })
        .collect();
    let began = Instant::now();
    let mut times = 0;
    while !sockets.is_empty() && began.elapsed() < WAIT {
        if began.elapsed() >= WAIT / TIMES * times {
            times += 1;
            for (socket, port) in sockets.iter().flat_map(|s| ports.iter().map(move |p| (s, *p))) {
                let _ = socket.send_to(&asked, (to, port));
            }
        }
        let mut answer = [0; LENGTH + 1];
        for socket in &sockets {
            while let Ok((n, sender)) = socket.recv_from(&mut answer) {
                if is_same(&answer[..n], &expected) {
                    return Some(sender);
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

/// Answers the devices that look for this one until `stop` is set. `secrets` are those of the known devices.
pub fn answer(address: Ipv4Addr, port: u16, stop: Arc<AtomicBool>, secrets: impl Fn() -> Vec<String> + Send + 'static) {
    thread::spawn(move || {
        let socket = loop {
            let bound = UdpSocket::bind((address, port));
            match bound.and_then(|s| s.set_read_timeout(Some(Duration::from_millis(500))).map(|()| s)) {
                Ok(socket) => break socket,
                // The previous one may still use the port, or another program does.
                Err(_) if !stop.load(SeqCst) => thread::sleep(Duration::from_secs(1)),
                Err(_) => return,
            }
        };
        let (mut since, mut count) = (Instant::now(), 0);
        let mut asked = [0; LENGTH + 1];
        while !stop.load(SeqCst) {
            let (n, sender) = match socket.recv_from(&mut asked) {
                Ok(got) => got,
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
                // Windows reports here that an earlier answer did not arrive.
                Err(_) => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
            };
            if since.elapsed() >= Duration::from_secs(1) {
                (since, count) = (Instant::now(), 0);
            }
            count += 1;
            let asked = &asked[..n];
            let Some(random) = random_of(ASKS, asked).filter(|_| count <= MOST_ASKED) else {
                continue;
            };
            let found = secrets()
                .into_iter()
                .find(|s| is_same(&message(ASKS, random, s), asked));
            if let Some(secret) = found {
                let _ = socket.send_to(&message(ANSWERS, random, &secret), sender);
            }
        }
    });
}

/// The IPv4 addresses of this device in local networks
pub fn own_addresses() -> Vec<Ipv4Addr> {
    let all = crate::queue::adapters();
    let usable = all.iter().filter_map(|a| a.address.parse().ok());
    usable.filter(|a: &Ipv4Addr| !a.is_loopback()).collect()
}

/// Whether a connection that started from this address still exists. Without any known address, nothing is certain.
pub fn is_own(address: IpAddr, own: &[Ipv4Addr]) -> bool {
    match address {
        IpAddr::V4(a) => a.is_loopback() || own.is_empty() || own.contains(&a),
        IpAddr::V6(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_device_with_the_secret_recognizes_a_message() {
        let asked = message(ASKS, &[7; RANDOM], "one");
        let random = random_of(ASKS, &asked).unwrap();
        assert!(is_same(&message(ASKS, random, "one"), &asked));
        assert!(!is_same(&message(ASKS, random, "two"), &asked));
        // The question is not its own answer.
        assert!(!is_same(&message(ANSWERS, random, "one"), &asked));
        assert_eq!(random_of(ANSWERS, &asked), None);
        assert_eq!(random_of(ASKS, &asked[1..]), None);
    }
}
