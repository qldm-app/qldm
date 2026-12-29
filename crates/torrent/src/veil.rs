//! Message Stream Encryption for librqbit, implemented as a local SOCKS proxy.
//! The proxy also applies the selected network adapter and the proxy of the user.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use num_bigint::BigUint;
use sha1w::ISha1;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use crate::network::{Route, To};

pub const GREETING: &[u8; 20] = b"\x13BitTorrent protocol";
pub const OPENING: usize = 68;
const PADDING: usize = 512;
const CIPHER: [u8; 4] = [0, 0, 0, 2];

const PATIENCE: Duration = Duration::from_secs(5);
const CONNECT: Duration = Duration::from_secs(10);

/// Diffie-Hellman prime of the MSE specification.
const PRIME: &[u8; 192] =
    b"FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DD\
EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A63A36210000000000090563";

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("Windows has random numbers");
    bytes
}

fn padding() -> Vec<u8> {
    let length = u16::from_le_bytes(random()) as usize % (PADDING + 1);
    random::<PADDING>()[..length].to_vec()
}

pub fn hash(parts: &[&[u8]]) -> [u8; 20] {
    let mut hash = sha1w::Sha1::new();
    parts.iter().for_each(|p| hash.update(p));
    hash.finish()
}

pub struct Secret(BigUint);

impl Secret {
    pub fn make() -> Secret {
        Secret(BigUint::from_bytes_be(&random::<20>()))
    }

    fn raise(&self, base: &BigUint) -> [u8; 96] {
        let prime = BigUint::parse_bytes(PRIME, 16).expect("it is a number");
        let digits = base.modpow(&self.0, &prime).to_bytes_be();
        let mut whole = [0; 96];
        whole[96 - digits.len()..].copy_from_slice(&digits);
        whole
    }

    pub fn public(&self) -> [u8; 96] {
        self.raise(&BigUint::from(2u8))
    }

    pub fn shared(&self, other: &[u8; 96]) -> [u8; 96] {
        self.raise(&BigUint::from_bytes_be(other))
    }
}

#[derive(Clone)]
pub struct Cipher {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Cipher {
    pub fn new(direction: &[u8; 4], shared: &[u8; 96], torrent: &[u8]) -> Cipher {
        let key = hash(&[direction, shared, torrent]);
        let mut state: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, j.into());
        }
        let mut cipher = Cipher { state, i: 0, j: 0 };
        cipher.apply(&mut [0; 1024]);
        cipher
    }

    pub fn apply(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            self.i = self.i.wrapping_add(1);
            let a = self.state[usize::from(self.i)];
            self.j = self.j.wrapping_add(a);
            let b = self.state[usize::from(self.j)];
            self.state[usize::from(self.i)] = b;
            self.state[usize::from(self.j)] = a;
            *byte ^= self.state[usize::from(a.wrapping_add(b))];
        }
    }
}

struct Veiled {
    out: Cipher,
    back: Cipher,
    heard: Vec<u8>,
}

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Encrypted handshake for an outgoing connection.
async fn call(stream: &mut TcpStream, opening: &[u8; OPENING]) -> io::Result<Veiled> {
    let torrent = &opening[28..48];
    let secret = Secret::make();
    let mut first = secret.public().to_vec();
    first.extend(padding());
    stream.write_all(&first).await?;
    let mut other = [0; 96];
    stream.read_exact(&mut other).await?;

    let shared = secret.shared(&other);
    let mut out = Cipher::new(b"keyA", &shared, torrent);
    let mut back = Cipher::new(b"keyB", &shared, torrent);
    let mut request = hash(&[b"req1", &shared]).to_vec();
    let (which, mask) = (hash(&[b"req2", torrent]), hash(&[b"req3", &shared]));
    request.extend(which.iter().zip(mask).map(|(a, b)| a ^ b));
    let mut hidden = [0; 8].to_vec();
    hidden.extend(CIPHER);
    hidden.extend([0, 0]);
    hidden.extend((OPENING as u16).to_be_bytes());
    hidden.extend(opening);
    out.apply(&mut hidden);
    request.extend(hidden);
    stream.write_all(&request).await?;

    let mut mark = [0; 8];
    back.apply(&mut mark);
    let mut heard = Vec::with_capacity(1024);
    let begin = loop {
        if let Some(at) = heard.windows(8).position(|w| w == mark) {
            break at + 8;
        }
        if heard.len() >= PADDING + 8 {
            return Err(wrong("no answer in cipher"));
        }
        more(stream, &mut heard).await?;
    };
    heard.drain(..begin);
    while heard.len() < 6 {
        more(stream, &mut heard).await?;
    }
    back.apply(&mut heard);
    let skip = 6 + usize::from(u16::from_be_bytes([heard[4], heard[5]]));
    if heard[..4] != CIPHER || skip > 6 + PADDING {
        return Err(wrong("another cipher than was offered"));
    }
    while heard.len() < skip {
        let known = heard.len();
        more(stream, &mut heard).await?;
        back.apply(&mut heard[known..]);
    }
    heard.drain(..skip);
    Ok(Veiled { out, back, heard })
}

async fn more(stream: &mut TcpStream, to: &mut Vec<u8>) -> io::Result<()> {
    let mut some = [0; 1024];
    match stream.read(&mut some).await? {
        0 => Err(io::ErrorKind::UnexpectedEof.into()),
        n => {
            to.extend(&some[..n]);
            Ok(())
        }
    }
}

/// The proxy. Accepts only connections with the password generated for this process.
pub(crate) struct Gate {
    listener: TcpListener,
    password: String,
    route: Arc<Route>,
    veil: bool,
}

const USER: &str = "qldm";

impl Gate {
    pub async fn open(route: Arc<Route>, veil: bool) -> io::Result<(Gate, String)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let password: String = random::<16>().iter().map(|b| format!("{b:02x}")).collect();
        let address = format!("socks5h://{USER}:{password}@{}", listener.local_addr()?);
        let gate = Gate {
            listener,
            password,
            route,
            veil,
        };
        Ok((gate, address))
    }

    pub async fn serve(self) {
        loop {
            match self.listener.accept().await {
                Ok((client, _)) => {
                    let (password, route, veil) = (self.password.clone(), self.route.clone(), self.veil);
                    tokio::spawn(async move {
                        let _ = pass(client, &password, &route, veil).await;
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }
}

async fn pass(mut client: TcpStream, password: &str, route: &Route, veil: bool) -> io::Result<()> {
    client.set_nodelay(true)?;
    let to = timeout(CONNECT, wanted(&mut client, password)).await??;
    let mut there = match route.reach(&to).await {
        Ok(there) => there,
        Err(e) => {
            let why = if e.kind() == io::ErrorKind::ConnectionRefused {
                5
            } else {
                4
            };
            client.write_all(&[5, why, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            return Err(e);
        }
    };
    client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    if !veil {
        return relay(client, there, None).await;
    }

    let mut opening = [0; OPENING];
    let mut have = 0;
    while have < OPENING && opening[..have.min(20)] == GREETING[..have.min(20)] {
        match client.read(&mut opening[have..]).await? {
            0 => return Ok(()),
            n => have += n,
        }
    }
    if have == OPENING && opening[..20] == *GREETING {
        if let Ok(Ok(veiled)) = timeout(PATIENCE, call(&mut there, &opening)).await {
            client.write_all(&veiled.heard).await?;
            return relay(client, there, Some((veiled.out, veiled.back))).await;
        }
        there = route.reach(&to).await?;
    }
    there.write_all(&opening[..have]).await?;
    relay(client, there, None).await
}

async fn wanted(client: &mut TcpStream, password: &str) -> io::Result<To> {
    let mut two = [0; 2];
    client.read_exact(&mut two).await?;
    let mut ways = vec![0; two[1].into()];
    client.read_exact(&mut ways).await?;
    if two[0] != 5 || !ways.contains(&2) {
        client.write_all(&[5, 0xff]).await?;
        return Err(wrong("it knows no password"));
    }
    client.write_all(&[5, 2]).await?;
    let mut said = Vec::new();
    client.read_exact(&mut [0]).await?;
    for _ in 0..2 {
        let length = client.read_u8().await?;
        let mut word = vec![0; length.into()];
        client.read_exact(&mut word).await?;
        said.push(word);
    }
    let right = said == [USER.as_bytes(), password.as_bytes()];
    client.write_all(&[1, u8::from(!right)]).await?;
    if !right {
        return Err(wrong("not the password"));
    }
    let mut request = [0; 4];
    client.read_exact(&mut request).await?;
    match request {
        [5, 1, _, 1] => {
            let mut ip = [0; 4];
            client.read_exact(&mut ip).await?;
            Ok(To::Address((ip, client.read_u16().await?).into()))
        }
        [5, 1, _, 3] => {
            let length = client.read_u8().await?;
            let mut name = vec![0; length.into()];
            client.read_exact(&mut name).await?;
            let name = String::from_utf8(name).map_err(|_| wrong("not a name"))?;
            Ok(To::Name(name, client.read_u16().await?))
        }
        [5, 1, _, 4] => {
            let mut ip = [0; 16];
            client.read_exact(&mut ip).await?;
            Ok(To::Address((ip, client.read_u16().await?).into()))
        }
        _ => {
            client.write_all(&[5, 8, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            Err(wrong("unsupported request"))
        }
    }
}

async fn relay(mut client: TcpStream, mut there: TcpStream, ciphers: Option<(Cipher, Cipher)>) -> io::Result<()> {
    let (out, back) = ciphers.unzip();
    let ((from_client, to_client), (from_there, to_there)) = (client.split(), there.split());
    tokio::select! {
        end = carry(from_client, to_there, out) => end,
        end = carry(from_there, to_client, back) => end,
    }
}

async fn carry(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    mut cipher: Option<Cipher>,
) -> io::Result<()> {
    let mut some = vec![0; 16 * 1024];
    loop {
        let n = from.read(&mut some).await?;
        if n == 0 {
            return to.shutdown().await;
        }
        if let Some(cipher) = &mut cipher {
            cipher.apply(&mut some[..n]);
        }
        to.write_all(&some[..n]).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cipher_is_the_known_one() {
        // Test vectors from RFC 6229
        let key = [1, 2, 3, 4, 5];
        let mut state: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, j.into());
        }
        let mut cipher = Cipher { state, i: 0, j: 0 };
        let mut stream = [0; 1040];
        cipher.apply(&mut stream);
        assert_eq!(stream[..4], [0xb2, 0x39, 0x63, 0x05]);
        assert_eq!(stream[1024..1028], [0x30, 0xab, 0xbc, 0xc7]);
    }

    #[test]
    fn both_sides_find_the_same_secret() {
        let (one, other) = (Secret::make(), Secret::make());
        assert_eq!(one.shared(&other.public()), other.shared(&one.public()));
        assert_ne!(one.shared(&other.public()), [0; 96]);
    }
}
