//! Connections over another network than the default one of the system.

use std::fmt::Debug;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use ureq::unversioned::transport::{Buffers, ConnectionDetails, LazyBuffers, NextTimeout, Transport};

/// A way to the internet, for example over mobile data while the device is connected to Wi-Fi
pub trait Route: Debug + Send + Sync {
    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>>;
    fn connect(&self, to: SocketAddr, timeout: Duration) -> io::Result<TcpStream>;
}

pub(crate) type Way = Option<Arc<dyn Route>>;

pub(crate) struct Stream {
    stream: TcpStream,
    buffers: LazyBuffers,
}

impl Stream {
    pub fn open(way: &dyn Route, to: SocketAddr, details: &ConnectionDetails, within: Duration) -> io::Result<Stream> {
        let stream = way.connect(to, within)?;
        stream.set_nodelay(true)?;
        let (input, output) = (details.config.input_buffer_size(), details.config.output_buffer_size());
        Ok(Stream {
            stream,
            buffers: LazyBuffers::new(input, output),
        })
    }
}

impl Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.stream.fmt(f)
    }
}

fn late(e: io::Error, timeout: NextTimeout) -> ureq::Error {
    match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => ureq::Error::Timeout(timeout.reason),
        _ => e.into(),
    }
}

impl Transport for Stream {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        let timeout = timeout.for_write();
        self.stream.set_write_timeout(timeout.not_zero().map(|t| *t))?;
        let output = &self.buffers.output()[..amount];
        self.stream.write_all(output).map_err(|e| late(e, timeout))
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let timeout = timeout.for_read();
        self.stream.set_read_timeout(timeout.not_zero().map(|t| *t))?;
        let amount = loop {
            match self.stream.read(self.buffers.input_append_buf()) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                answer => break answer.map_err(|e| late(e, timeout))?,
            }
        };
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        let is_idle = |e: &io::Error| e.kind() == io::ErrorKind::WouldBlock;
        let is_open =
            self.stream.set_nonblocking(true).is_ok() && self.stream.peek(&mut [0]).is_err_and(|e| is_idle(&e));
        is_open && self.stream.set_nonblocking(false).is_ok()
    }
}
