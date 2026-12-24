//! Native-only low-latency UDP transport (`udp-transport` feature).

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};

use crate::error::NetError;
use crate::transport::NetTransport;

/// Maximum UDP datagram payload accepted by [`UdpTransport`].
pub const MAX_UDP_PACKET_BYTES: usize = 1500;

/// Non-blocking pure-safe `std::net::UdpSocket` implementation of [`NetTransport`].
///
/// Uses deterministic `BTreeMap` peer routing and caller-supplied RTT updates so it
/// obeys the workspace determinism lints with zero `unsafe` code.
#[derive(Debug)]
pub struct UdpTransport {
    socket: UdpSocket,
    peers_by_id: BTreeMap<u8, SocketAddr>,
    ids_by_addr: BTreeMap<SocketAddr, u8>,
    rtt_ms_by_peer: BTreeMap<u8, u32>,
    recv_buf: Vec<u8>,
}

impl UdpTransport {
    /// Binds a non-blocking UDP socket on `bind_addr`.
    pub fn bind(bind_addr: SocketAddr) -> Result<Self, NetError> {
        let socket = UdpSocket::bind(bind_addr)
            .map_err(|err| NetError::Transport(format!("failed to bind {bind_addr}: {err}")))?;
        socket
            .set_nonblocking(true)
            .map_err(|err| NetError::Transport(format!("failed to set nonblocking: {err}")))?;
        Ok(Self {
            socket,
            peers_by_id: BTreeMap::new(),
            ids_by_addr: BTreeMap::new(),
            rtt_ms_by_peer: BTreeMap::new(),
            recv_buf: vec![0u8; MAX_UDP_PACKET_BYTES],
        })
    }

    /// Returns the local socket address bound by this transport.
    pub fn local_addr(&self) -> Result<SocketAddr, NetError> {
        self.socket
            .local_addr()
            .map_err(|err| NetError::Transport(format!("failed to query local_addr: {err}")))
    }

    /// Registers or updates a remote peer's socket address.
    pub fn register_peer(&mut self, peer_id: u8, addr: SocketAddr) {
        if let Some(old_addr) = self.peers_by_id.insert(peer_id, addr) {
            self.ids_by_addr.remove(&old_addr);
        }
        self.ids_by_addr.insert(addr, peer_id);
    }

    /// Removes a remote peer from the routing table.
    pub fn unregister_peer(&mut self, peer_id: u8) {
        if let Some(old_addr) = self.peers_by_id.remove(&peer_id) {
            self.ids_by_addr.remove(&old_addr);
        }
        self.rtt_ms_by_peer.remove(&peer_id);
    }

    /// Updates the tracked RTT estimate (ms) for `peer_id` from an external ping/pong measurement.
    pub fn set_estimated_rtt_ms(&mut self, peer_id: u8, rtt_ms: u32) {
        self.rtt_ms_by_peer.insert(peer_id, rtt_ms);
    }

    /// Returns the registered socket address for `peer_id`, if any.
    #[must_use]
    pub fn peer_addr(&self, peer_id: u8) -> Option<SocketAddr> {
        self.peers_by_id.get(&peer_id).copied()
    }
}

impl NetTransport for UdpTransport {
    fn send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError> {
        if packet.len() > MAX_UDP_PACKET_BYTES {
            return Err(NetError::Transport(format!(
                "packet size {} exceeds MAX_UDP_PACKET_BYTES ({MAX_UDP_PACKET_BYTES})",
                packet.len()
            )));
        }
        let Some(&addr) = self.peers_by_id.get(&peer_id) else {
            return Err(NetError::Transport(format!(
                "unknown UDP peer id {peer_id}"
            )));
        };
        match self.socket.send_to(packet, addr) {
            Ok(_) => Ok(()),
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(err) => Err(NetError::Transport(format!(
                "UDP send_to {addr} failed: {err}"
            ))),
        }
    }

    fn poll_recv(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut out = Vec::new();
        loop {
            match self.socket.recv_from(&mut self.recv_buf) {
                Ok((len, src)) => {
                    if let Some(&peer_id) = self.ids_by_addr.get(&src) {
                        out.push((peer_id, self.recv_buf[..len].to_vec()));
                    }
                }
                Err(err)
                    if err.kind() == ErrorKind::WouldBlock
                        || err.kind() == ErrorKind::Interrupted =>
                {
                    break;
                }
                Err(_) => {
                    break;
                }
            }
        }
        out
    }

    fn estimated_rtt_ms(&self, peer_id: u8) -> u32 {
        self.rtt_ms_by_peer.get(&peer_id).copied().unwrap_or(0)
    }
}
