//! Reads a file of a torrent while it is downloaded. The pieces after the position are downloaded first.

use std::io;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use librqbit::{ManagedTorrent, TorrentStatsState};
use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};
use tokio::runtime::Handle;

trait ReadSeek: AsyncRead + AsyncSeek + Send {}
impl<T: AsyncRead + AsyncSeek + Send> ReadSeek for T {}

pub struct Stream {
    inner: Pin<Box<dyn ReadSeek>>,
    at: u64,
    runtime: Handle,
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("{e:#}"))
}

impl Stream {
    /// Returns `None` while the torrent is not ready.
    pub(crate) fn open(torrent: &Arc<ManagedTorrent>, runtime: Handle, file: usize) -> io::Result<Option<Stream>> {
        if !matches!(
            torrent.stats().state,
            TorrentStatsState::Live | TorrentStatsState::Paused
        ) {
            return Ok(None);
        }
        let entered = runtime.enter();
        let mut opening = pin!(torrent.clone().stream(file));
        let opened = opening.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        drop(entered);
        match opened {
            Poll::Ready(stream) => Ok(Some(Stream {
                inner: Box::pin(stream.map_err(other)?),
                at: 0,
                runtime,
            })),
            Poll::Pending => Ok(None),
        }
    }

    /// Reads at a position. Returns 0 if the data is not there yet.
    pub fn read_at(&mut self, at: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let _entered = self.runtime.enter();
        if self.at != at {
            self.inner.as_mut().start_seek(io::SeekFrom::Start(at))?;
            self.at = at;
        }
        let mut buffer = ReadBuf::new(buffer);
        let read = self
            .inner
            .as_mut()
            .poll_read(&mut Context::from_waker(Waker::noop()), &mut buffer);
        match read {
            Poll::Ready(read) => {
                read?;
                self.at += buffer.filled().len() as u64;
                Ok(buffer.filled().len())
            }
            Poll::Pending => Ok(0),
        }
    }
}
