//! Test server and helpers for the tests of all crates.

pub mod media;
pub mod stand_in;
mod torrent;

pub use torrent::torrent;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const MB: usize = 1 << 20;

pub struct Asked {
    pub n: usize,
    pub path: String,
    pub headers: HashMap<String, String>,
}

pub struct Server {
    port: u16,
    asked: Arc<AtomicUsize>,
    paths: Arc<std::sync::Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Server {
    pub fn start(answer: impl Fn(&Asked, &mut TcpStream) + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server {
            port: listener.local_addr().unwrap().port(),
            asked: Arc::default(),
            paths: Arc::default(),
            stop: Arc::default(),
        };
        let paths = s.paths.clone();
        let (asked, stop, answer) = (s.asked.clone(), s.stop.clone(), Arc::new(answer));
        thread::spawn(move || {
            for conn in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut conn) = conn else { continue };
                let (asked, answer, paths) = (asked.clone(), answer.clone(), paths.clone());
                thread::spawn(move || {
                    if let Some((path, headers)) = read_request(&conn) {
                        let n = asked.fetch_add(1, Ordering::SeqCst);
                        paths.lock().unwrap().push(path.clone());
                        answer(&Asked { n, path, headers }, &mut conn);
                        close(conn);
                    }
                });
            }
        });
        s
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn paths(&self) -> Vec<String> {
        self.paths.lock().unwrap().clone()
    }

    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Closes after the client, because closing with unread data would reset the connection.
pub fn close(mut conn: TcpStream) {
    let _ = conn.shutdown(Shutdown::Write);
    let _ = conn.set_read_timeout(Some(Duration::from_secs(1)));
    let mut rest = [0; 1024];
    while conn.read(&mut rest).is_ok_and(|n| n > 0) {}
}

fn read_request(conn: &TcpStream) -> Option<(String, HashMap<String, String>)> {
    let mut reader = BufReader::new(conn.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok().filter(|&n| n > 0)?;
    let path = line.split_whitespace().nth(1)?.to_string();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            return Some((path, headers));
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Serve<'a> {
    pub etag: Option<&'a str>,
    /// More header lines, each with its end
    pub headers: &'a str,
    pub rate: usize,
    pub cut_after: Option<usize>,
}

/// The first and the last byte that a request asks for
pub fn range(asked: &Asked, len: usize) -> (usize, usize) {
    let range = asked
        .headers
        .get("range")
        .and_then(|r| r.strip_prefix("bytes=")?.split_once('-'));
    let last = len - 1;
    range.map_or((0, last), |(a, b)| {
        (a.parse().unwrap(), b.parse().unwrap_or(last).min(last))
    })
}

/// Begins the answer with a part of a file. Returns whether the connection still exists.
pub fn send_head(out: &mut TcpStream, (from, to): (usize, usize), len: usize, headers: &str) -> bool {
    let head = format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{to}/{len}\r\n{headers}Connection: close\r\n\r\n",
        to + 1 - from,
    );
    out.write_all(head.as_bytes()).is_ok()
}

pub fn send_file(asked: &Asked, out: &mut TcpStream, body: &[u8], how: Serve<'_>) {
    let (from, to) = range(asked, body.len());
    let etag = how.etag.map(|e| format!("ETag: {e}\r\n")).unwrap_or_default();
    if !send_head(out, (from, to), body.len(), &format!("{etag}{}", how.headers)) {
        return;
    }
    let part = &body[from..=to];
    let part = &part[..how.cut_after.unwrap_or(part.len()).min(part.len())];
    send_at(out, part, how.rate);
}

fn send_at(out: &mut TcpStream, bytes: &[u8], rate: usize) {
    let began = Instant::now();
    let mut sent = 0;
    for chunk in bytes.chunks(16 * 1024) {
        if out.write_all(chunk).is_err() {
            return;
        }
        sent += chunk.len();
        if rate > 0
            && let Some(wait) = Duration::from_secs_f64(sent as f64 / rate as f64).checked_sub(began.elapsed())
        {
            thread::sleep(wait);
        }
    }
}

pub fn send_page(out: &mut TcpStream, html: &str) {
    let _ = write!(
        out,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
}

pub fn send_status(out: &mut TcpStream, status: u16) {
    let _ = write!(
        out,
        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

pub fn redirect(out: &mut TcpStream, to: &str) {
    let _ = write!(
        out,
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

pub fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect()
}

pub struct Folder(PathBuf);

impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() || thread::panicking() {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

pub fn folder(suite: &str, test: &str) -> Folder {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-files")
        .join(suite)
        .join(format!("{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir.canonicalize().unwrap())
}

/// Like `folder`, but it is deleted when the thread of the test ends.
pub fn test_folder(suite: &str, test: &str) -> PathBuf {
    thread_local!(static FOLDERS: std::cell::RefCell<Vec<Folder>> = const { std::cell::RefCell::new(Vec::new()) });
    let new = folder(suite, test);
    let path = new.to_path_buf();
    FOLDERS.with_borrow_mut(|all| all.push(new));
    path
}

pub fn send_busy(out: &mut TcpStream, retry_after: u32) {
    let _ = write!(
        out,
        "HTTP/1.1 503 X\r\nRetry-After: {retry_after}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

pub fn send_plain(out: &mut TcpStream, body: &[u8], rate: usize) {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if out.write_all(head.as_bytes()).is_ok() {
        send_at(out, body, rate);
    }
}
