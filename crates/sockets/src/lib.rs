//! librqbit-dualstack-sockets 0.7.0 by Igor Katson (Apache-2.0, see LICENSE).
//! Changed for QLDM: `BindDevice` is supported on Windows and Android; the original tests were removed.

mod bind_device;
mod connect;
mod error;
mod multicast;
mod traits;
pub use error::{Error, Result};

use crate::socket::MaybeDualstackSocket;

pub mod addr;
pub mod socket;

pub type TcpListener = MaybeDualstackSocket<tokio::net::TcpListener>;
pub type UdpSocket = MaybeDualstackSocket<tokio::net::UdpSocket>;
pub use bind_device::BindDevice;
#[cfg(target_os = "android")]
pub use bind_device::android;
pub use connect::{ConnectOpts, tcp_connect};
pub use multicast::{MulticastOpts, MulticastUdpSocket};
pub use socket::BindOpts;
pub use traits::PollSendToVectored;

#[cfg(feature = "axum")]
pub use socket::axum::WrappedSocketAddr;
