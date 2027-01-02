//! An encrypted connection between two devices that know the same secret.
//!
//! Both sides send a new X25519 key. The keys of the connection are derived from the shared result and the secret, one
//! for each direction (HKDF with SHA-256). Each message is a length and the data encrypted with ChaCha20-Poly1305,
//! numbered in order. Without the secret, a device in the middle can neither read nor change anything.

use std::io::{self, Read, Write};
use std::net::TcpStream;

use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
use aws_lc_rs::hkdf::{HKDF_SHA256, Salt};
use aws_lc_rs::rand::SystemRandom;

/// The longest message
pub const MOST: usize = 64 * 1024;
const PUBLIC: usize = 32;
const TAG: usize = 16;

pub struct Channel {
    stream: TcpStream,
    seal: (LessSafeKey, u64),
    open: (LessSafeKey, u64),
    buffer: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    /// The device that opened the connection
    Caller,
    Host,
}

fn failed(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn nonce(key: &mut (LessSafeKey, u64)) -> io::Result<Nonce> {
    let number = key.1;
    key.1 = number.checked_add(1).ok_or_else(|| failed("too many messages"))?;
    let mut bytes = [0; 12];
    bytes[4..].copy_from_slice(&number.to_be_bytes());
    Ok(Nonce::assume_unique_for_key(bytes))
}

impl Channel {
    pub fn new(mut stream: TcpStream, secret: &str, side: Side) -> io::Result<Channel> {
        let random = |_| failed("no random numbers");
        let own = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).map_err(random)?;
        let mine = own.compute_public_key().map_err(random)?;
        stream.write_all(mine.as_ref())?;
        let mut theirs = [0; PUBLIC];
        stream.read_exact(&mut theirs)?;
        let (caller, host) = match side {
            Side::Caller => (mine.as_ref(), &theirs[..]),
            Side::Host => (&theirs[..], mine.as_ref()),
        };
        let peer = UnparsedPublicKey::new(&X25519, theirs);
        let keys = agree_ephemeral(own, peer, failed("invalid key"), |shared| {
            let base = Salt::new(HKDF_SHA256, secret.as_bytes()).extract(shared);
            let key = |from: &[u8]| {
                let about = [b"qldm-help-1 ", from, caller, host];
                let all = base.expand(&about, &CHACHA20_POLY1305);
                all.map(|k| LessSafeKey::new(UnboundKey::from(k)))
                    .map_err(|_| failed("no key"))
            };
            Ok((key(b"caller")?, key(b"host  ")?))
        })?;
        let (seal, open) = match side {
            Side::Caller => keys,
            Side::Host => (keys.1, keys.0),
        };
        Ok(Channel {
            stream,
            seal: (seal, 0),
            open: (open, 0),
            buffer: Vec::new(),
        })
    }

    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// Sends one message: a mark for its kind, and the data.
    pub fn send(&mut self, mark: u8, data: &[u8]) -> io::Result<()> {
        let length = data.len() + 1 + TAG;
        if length > MOST + 1 + TAG {
            return Err(failed("the message is too long"));
        }
        let out = &mut self.buffer;
        out.clear();
        out.extend((length as u32).to_be_bytes());
        out.push(mark);
        out.extend(data);
        let nonce = nonce(&mut self.seal)?;
        let tag = self
            .seal
            .0
            .seal_in_place_separate_tag(nonce, Aad::empty(), &mut out[4..])
            .map_err(|_| failed("the message cannot be encrypted"))?;
        out.extend(tag.as_ref());
        self.stream.write_all(out)
    }

    /// Receives one message. The data stays valid until the next one.
    pub fn receive(&mut self) -> io::Result<(u8, &[u8])> {
        let mut length = [0; 4];
        self.stream.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length) as usize;
        if !(1 + TAG..=MOST + 1 + TAG).contains(&length) {
            return Err(failed("the message has a wrong length"));
        }
        self.buffer.resize(length, 0);
        self.stream.read_exact(&mut self.buffer)?;
        let nonce = nonce(&mut self.open)?;
        let plain = self
            .open
            .0
            .open_in_place(nonce, Aad::empty(), &mut self.buffer)
            .map_err(|_| failed("the message is not from the other device"))?;
        Ok((plain[0], &plain[1..]))
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, TcpListener};
    use std::thread;

    use super::*;

    fn pair(ours: &'static str, theirs: &'static str) -> (Channel, thread::JoinHandle<Channel>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let caller = thread::spawn(move || {
            let stream = TcpStream::connect(address).unwrap();
            Channel::new(stream, theirs, Side::Caller).unwrap()
        });
        let host = Channel::new(listener.accept().unwrap().0, ours, Side::Host).unwrap();
        (host, caller)
    }

    #[test]
    fn messages_arrive_in_both_directions() {
        let (mut host, caller) = pair("secret", "secret");
        let mut caller = caller.join().unwrap();
        let long = vec![7; MOST];
        for data in [&b"order"[..], &long, b""] {
            caller.send(1, data).unwrap();
            assert_eq!(host.receive().unwrap(), (1, data));
            host.send(2, data).unwrap();
            assert_eq!(caller.receive().unwrap(), (2, data));
        }
        assert!(caller.send(1, &vec![0; MOST + 1]).is_err());
    }

    #[test]
    fn another_secret_is_useless() {
        let (mut host, caller) = pair("secret", "guessed");
        caller.join().unwrap().send(1, b"order").unwrap();
        assert!(host.receive().is_err());
    }

    #[test]
    fn repeated_and_changed_messages_are_rejected() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        // A device in the middle that passes on the first message twice
        let middle = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let between = middle.local_addr().unwrap();
        thread::spawn(move || {
            let (mut from, mut to) = (middle.accept().unwrap().0, TcpStream::connect(address).unwrap());
            let mut key = [0; PUBLIC];
            from.read_exact(&mut key).unwrap();
            to.write_all(&key).unwrap();
            to.read_exact(&mut key).unwrap();
            from.write_all(&key).unwrap();
            let mut message = [0; 4 + 1 + 5 + TAG];
            from.read_exact(&mut message).unwrap();
            to.write_all(&message).unwrap();
            to.write_all(&message).unwrap();
        });
        let caller = thread::spawn(move || {
            let mut c = Channel::new(TcpStream::connect(between).unwrap(), "s", Side::Caller).unwrap();
            c.send(1, b"order").unwrap();
            c
        });
        let mut host = Channel::new(listener.accept().unwrap().0, "s", Side::Host).unwrap();
        assert_eq!(host.receive().unwrap(), (1, &b"order"[..]));
        assert!(host.receive().is_err());
        drop(caller.join());
    }
}
