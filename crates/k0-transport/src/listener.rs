//! Server-side WebSocket listener.

use std::net::SocketAddr;

use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

use crate::connection::Connection;
use crate::error::TransportError;

/// A bound TCP listener that upgrades connections to K0 sessions.
pub struct Listener {
    inner: TcpListener,
}

impl Listener {
    /// Bind to an address (use port 0 for an ephemeral port).
    pub async fn bind(address: impl ToSocketAddrs) -> Result<Self, TransportError> {
        let inner = TcpListener::bind(address).await?;
        Ok(Self { inner })
    }

    /// The actual bound address.
    pub fn local_addr(&self) -> Result<SocketAddr, TransportError> {
        Ok(self.inner.local_addr()?)
    }

    /// Accept and complete a WebSocket handshake.
    pub async fn accept(&self) -> Result<Connection<TcpStream>, TransportError> {
        let (stream, _peer) = self.inner.accept().await?;
        Connection::accept(stream).await
    }
}
