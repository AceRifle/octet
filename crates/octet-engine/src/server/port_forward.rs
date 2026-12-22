//! Loopback-only TCP port forwarding for remote dev servers over Connect.
//!
//! Security invariants:
//! - Connects ONLY to `127.0.0.1:<port>` (falling back to `[::1]:<port>` ONLY
//!   when IPv4 loopback returns `ConnectionRefused`).
//! - Rejects `port == 0`. Never accepts a hostname or IP address.
//! - Every tunnel is strictly owned by the connection (`conn`) that opened it:
//!   no other connection may write to or close it, and `PortData`/`PortClosed`
//!   notifications are sent ONLY to the owning connection's `Tx`.
//! - Enforces a maximum of [`MAX_TUNNELS_PER_CONN`] concurrent tunnels per
//!   connection and [`PORT_WRITE_MAX_BYTES`] decoded bytes per write.
//! - All tunnels of a connection are torn down immediately on disconnect.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use octet_core::proto::{EngineFrame, Notification, Response, PORT_WRITE_MAX_BYTES};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{push, Engine, Msg, Reply};

/// Maximum concurrent forwarded tunnels (open + connecting) per connection.
const MAX_TUNNELS_PER_CONN: usize = 32;
/// Maximum bytes read from the local loopback socket per `PortData` frame.
const READ_CHUNK_BYTES: usize = 32 * 1024;
/// Maximum time to establish the loopback TCP connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct PortForwards {
    next_id: u64,
    tunnels: HashMap<String, Tunnel>,
    /// In-flight `PortOpen` connects per connection, counted toward the limit.
    opening: HashMap<u64, usize>,
}

struct Tunnel {
    conn: u64,
    write_tx: mpsc::UnboundedSender<Vec<u8>>,
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
}

impl Tunnel {
    fn abort(self) {
        drop(self.write_tx);
        self.reader.abort();
        self.writer.abort();
    }
}

impl PortForwards {
    fn count_for(&self, conn: u64) -> usize {
        let active = self.tunnels.values().filter(|t| t.conn == conn).count();
        let opening = self.opening.get(&conn).copied().unwrap_or(0);
        active + opening
    }

    fn dec_opening(&mut self, conn: u64) {
        if let Some(count) = self.opening.get_mut(&conn) {
            if *count <= 1 {
                self.opening.remove(&conn);
            } else {
                *count -= 1;
            }
        }
    }
}

/// Connect strictly to loopback (`127.0.0.1:<port>`, falling back to
/// `[::1]:<port>` ONLY on IPv4 `ConnectionRefused`) within `CONNECT_TIMEOUT`.
async fn connect_loopback(port: u16) -> Result<TcpStream> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(v4)).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(err)) if err.kind() == ErrorKind::ConnectionRefused => {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("Nothing answered on port {port}.");
            }
            let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
            match tokio::time::timeout(remaining, TcpStream::connect(v6)).await {
                Ok(Ok(stream)) => Ok(stream),
                _ => bail!("Nothing answered on port {port}."),
            }
        }
        _ => bail!("Nothing answered on port {port}."),
    }
}

impl Engine {
    /// `Request::PortOpen`: open a loopback-only TCP tunnel for `reply.conn`.
    pub(super) fn port_open(&mut self, reply: Reply, port: u16) -> Result<Option<Response>> {
        if port == 0 {
            bail!("Port 0 cannot be forwarded.");
        }
        if self.port_forwards.count_for(reply.conn) >= MAX_TUNNELS_PER_CONN {
            bail!("Too many open forwarded connections.");
        }
        *self.port_forwards.opening.entry(reply.conn).or_insert(0) += 1;
        let engine_tx = self.inbox.clone();
        tokio::spawn(async move {
            let connected = connect_loopback(port).await;
            let _ = engine_tx.send(Msg::Then(Box::new(move |engine| {
                engine.port_open_finished(reply, connected);
            })));
        });
        Ok(None)
    }

    fn port_open_finished(&mut self, reply: Reply, connected: Result<TcpStream>) {
        self.port_forwards.dec_opening(reply.conn);
        let stream = match connected {
            Ok(stream) => stream,
            Err(err) => {
                self.answer(reply, Err(err));
                return;
            }
        };
        let Some(ui) = self.uis.get(&reply.conn) else {
            // The owning window disconnected while connecting.
            drop(stream);
            return;
        };
        let ui_tx = ui.tx.clone();
        let _ = stream.set_nodelay(true);

        self.port_forwards.next_id += 1;
        let tunnel_id = format!("pf-{}", self.port_forwards.next_id);
        let (mut read_half, mut write_half) = stream.into_split();
        let (write_tx, mut write_rx) = mpsc::unbounded_channel::<Vec<u8>>();

        let writer = tokio::spawn(async move {
            while let Some(bytes) = write_rx.recv().await {
                if write_half.write_all(&bytes).await.is_err() {
                    break;
                }
            }
            let _ = write_half.shutdown().await;
        });

        // Answer PortOpen BEFORE spawning the reader task so Response::PortOpened
        // is always queued on ui.tx ahead of any Notification::PortData/PortClosed.
        self.answer(reply, Ok(Response::PortOpened { tunnel: tunnel_id.clone() }));

        let read_tunnel = tunnel_id.clone();
        let engine_tx = self.inbox.clone();
        let reader = tokio::spawn(async move {
            let mut buf = vec![0u8; READ_CHUNK_BYTES];
            let close_error = loop {
                match read_half.read(&mut buf).await {
                    Ok(0) => break None,
                    Ok(n) => {
                        let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                        push(
                            &ui_tx,
                            &EngineFrame::Notify(Notification::PortData {
                                tunnel: read_tunnel.clone(),
                                data,
                            }),
                        );
                    }
                    Err(err) => break Some(err.to_string()),
                }
            };
            push(
                &ui_tx,
                &EngineFrame::Notify(Notification::PortClosed {
                    tunnel: read_tunnel.clone(),
                    error: close_error,
                }),
            );
            let _ = engine_tx.send(Msg::Then(Box::new(move |engine| {
                engine.port_forwards.tunnels.remove(&read_tunnel);
            })));
        });

        self.port_forwards.tunnels.insert(tunnel_id, Tunnel { conn: reply.conn, write_tx, reader, writer });
    }

    /// `Request::PortWrite`: write base64-encoded bytes to a tunnel owned by `reply.conn`.
    pub(super) fn port_write(&mut self, conn: u64, tunnel: &str, data: &str) -> Result<Response> {
        let Some(entry) = self.port_forwards.tunnels.get(tunnel) else {
            bail!("That forwarded connection is not open.");
        };
        if entry.conn != conn {
            bail!("That forwarded connection is not open.");
        }
        // Quick upper bound on base64 length before decoding.
        if data.len() > PORT_WRITE_MAX_BYTES * 2 {
            bail!("Forwarded data chunk is too large.");
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| anyhow!("Forwarded data is not valid base64."))?;
        if bytes.len() > PORT_WRITE_MAX_BYTES {
            bail!("Forwarded data chunk is too large.");
        }
        entry.write_tx.send(bytes).map_err(|_| anyhow!("That forwarded connection closed."))?;
        Ok(Response::Ok)
    }

    /// `Request::PortClose`: close a tunnel owned by `conn`.
    /// Refuses closing a tunnel owned by another connection.
    pub(super) fn port_close(&mut self, conn: u64, tunnel: &str) -> Result<Response> {
        if let Some(entry) = self.port_forwards.tunnels.get(tunnel) {
            if entry.conn != conn {
                bail!("That forwarded connection is not open.");
            }
        } else {
            return Ok(Response::Ok);
        }
        if let Some(entry) = self.port_forwards.tunnels.remove(tunnel) {
            entry.abort();
        }
        Ok(Response::Ok)
    }

    /// Tear down all forwarded tunnels owned by a disconnected connection.
    pub(super) fn port_forwards_gone(&mut self, conn: u64) {
        let ids: Vec<String> = self
            .port_forwards
            .tunnels
            .iter()
            .filter(|(_, tunnel)| tunnel.conn == conn)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some(tunnel) = self.port_forwards.tunnels.remove(&id) {
                tunnel.abort();
            }
        }
    }

    /// Tear down all forwarded tunnels on engine shutdown.
    pub(super) fn port_forwards_stop_all(&mut self) {
        for (_, tunnel) in self.port_forwards.tunnels.drain() {
            tunnel.abort();
        }
    }
}
