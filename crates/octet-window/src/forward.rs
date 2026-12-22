//! Local loopback TCP forwarder for remote Connect dev servers.
//!
//! Security invariants:
//! - Binds strictly to `127.0.0.1:0` (ephemeral loopback port, started strictly
//!   on demand, never `0.0.0.0` or any non-loopback interface).
//! - Pumps raw TCP bytes bidirectionally over the remote machine's sealed
//!   Connect channel using `Request::PortOpen`, `PortWrite`, `PortClose` and
//!   `Notification::PortData`, `PortClosed`.
//! - Intercepts `PortData` and `PortClosed` directly in Rust so raw TCP bytes
//!   never flood WebView JS IPC.
//! - Buffers early `PortData`/`PortClosed` notifications that arrive while a
//!   `PortOpen` is in flight so server-first / immediate-close connections
//!   never drop initial bytes or close notifications.
//! - Tears down listeners and active tunnels cleanly on `stop`, `stop_machine`
//!   (remote disconnect), `stop_all`, or `Drop`.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use octet_connect::Remote;
use octet_core::proto::{Notification, Request, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

/// Maximum bytes read from a local TCP socket per `PortWrite` request (well
/// under the engine's 64 KiB `PORT_WRITE_MAX_BYTES` limit).
const WRITE_CHUNK_BYTES: usize = 32 * 1024;
/// Maximum early `PortData`/`PortClosed` notifications buffered per tunnel
/// while `PortOpen` is in flight before registration completes.
const MAX_PENDING_PER_TUNNEL: usize = 64;

struct ActiveForward {
    local_port: u16,
    shutdown: watch::Sender<bool>,
}

#[derive(Debug, PartialEq, Eq)]
enum TunnelIncoming {
    Data(Vec<u8>),
    Closed,
}

#[derive(Default)]
struct TunnelState {
    active: HashMap<(String, String), mpsc::UnboundedSender<TunnelIncoming>>,
    /// Number of in-flight `PortOpen` calls per machine.
    opening: HashMap<String, usize>,
    /// Bounded buffer of early `PortData`/`PortClosed` notifications that
    /// arrived while `opening > 0` before `register` ran.
    pending: HashMap<(String, String), Vec<TunnelIncoming>>,
}

impl TunnelState {
    fn begin_open(&mut self, machine: &str) {
        *self.opening.entry(machine.to_string()).or_insert(0) += 1;
    }

    fn dec_opening(&mut self, machine: &str) {
        let remove = if let Some(count) = self.opening.get_mut(machine) {
            if *count <= 1 {
                true
            } else {
                *count -= 1;
                false
            }
        } else {
            false
        };
        if remove {
            self.opening.remove(machine);
            self.pending.retain(|(m, _), _| m != machine);
        }
    }

    fn register(&mut self, machine: &str, tunnel: String, tx: mpsc::UnboundedSender<TunnelIncoming>) {
        let key = (machine.to_string(), tunnel);
        let mut saw_closed = false;
        if let Some(buffered) = self.pending.remove(&key) {
            for item in buffered {
                if matches!(item, TunnelIncoming::Closed) {
                    saw_closed = true;
                }
                let _ = tx.send(item);
            }
        }
        if !saw_closed {
            self.active.insert(key, tx);
        }
        self.dec_opening(machine);
    }

    fn deliver(&mut self, machine: &str, tunnel: &str, msg: TunnelIncoming) {
        let key = (machine.to_string(), tunnel.to_string());
        if matches!(msg, TunnelIncoming::Closed) {
            if let Some(tx) = self.active.remove(&key) {
                let _ = tx.send(TunnelIncoming::Closed);
                return;
            }
        } else if let Some(tx) = self.active.get(&key) {
            let _ = tx.send(msg);
            return;
        }
        if self.opening.get(machine).copied().unwrap_or(0) > 0 {
            let buf = self.pending.entry(key).or_default();
            if buf.len() < MAX_PENDING_PER_TUNNEL
                || (matches!(msg, TunnelIncoming::Closed)
                    && !matches!(buf.last(), Some(TunnelIncoming::Closed)))
            {
                buf.push(msg);
            }
        }
    }

    fn remove(&mut self, machine: &str, tunnel: &str) {
        let key = (machine.to_string(), tunnel.to_string());
        self.active.remove(&key);
        self.pending.remove(&key);
    }

    fn stop_machine(&mut self, machine: &str) -> Vec<mpsc::UnboundedSender<TunnelIncoming>> {
        self.pending.retain(|(m, _), _| m != machine);
        let keys: Vec<(String, String)> = self.active.keys().filter(|(m, _)| m == machine).cloned().collect();
        keys.into_iter().filter_map(|k| self.active.remove(&k)).collect()
    }

    fn stop_all(&mut self) -> Vec<mpsc::UnboundedSender<TunnelIncoming>> {
        self.pending.clear();
        self.active.drain().map(|(_, tx)| tx).collect()
    }
}

/// Ensures `opening` is always decremented even if `PortOpen` fails or the
/// task is cancelled/dropped before registering the tunnel.
struct OpenGuard {
    tunnels: Arc<Mutex<TunnelState>>,
    machine: String,
    armed: bool,
}

impl OpenGuard {
    fn new(tunnels: Arc<Mutex<TunnelState>>, machine: String) -> Self {
        tunnels.lock().unwrap().begin_open(&machine);
        Self { tunnels, machine, armed: true }
    }

    fn register(mut self, tunnel: String, tx: mpsc::UnboundedSender<TunnelIncoming>) {
        self.armed = false;
        self.tunnels.lock().unwrap().register(&self.machine, tunnel, tx);
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        if self.armed {
            self.tunnels.lock().unwrap().dec_opening(&self.machine);
        }
    }
}

/// Manages on-demand local `127.0.0.1:0` listeners that forward TCP connections
/// to remote Connect machines' loopback ports.
#[derive(Default)]
pub struct PortForwarder {
    forwards: Mutex<HashMap<(String, u16), ActiveForward>>,
    tunnels: Arc<Mutex<TunnelState>>,
}

impl PortForwarder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start (or reuse) a local `127.0.0.1:<local_port>` forwarder to
    /// `remote_port` on `machine_id`.
    pub async fn start(
        &self,
        machine_id: &str,
        remote: Arc<Remote>,
        remote_port: u16,
    ) -> Result<u16, String> {
        if remote_port == 0 {
            return Err("Port 0 cannot be forwarded.".to_string());
        }
        let key = (machine_id.to_string(), remote_port);
        if let Some(active) = self.forwards.lock().unwrap().get(&key) {
            return Ok(active.local_port);
        }

        // Bind strictly to IPv4 loopback on an ephemeral port.
        let bind_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|err| format!("Could not bind local loopback port: {err}"))?;
        let local_port =
            listener.local_addr().map_err(|err| format!("Could not read local loopback port: {err}"))?.port();

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        {
            let mut forwards = self.forwards.lock().unwrap();
            if let Some(existing) = forwards.get(&key) {
                // Another caller started the same forward concurrently.
                return Ok(existing.local_port);
            }
            forwards.insert(key, ActiveForward { local_port, shutdown: shutdown_tx });
        }

        let tunnels = self.tunnels.clone();
        let machine = machine_id.to_string();
        tokio::spawn(async move {
            accept_loop(listener, machine, remote, remote_port, tunnels, shutdown_rx).await;
        });

        Ok(local_port)
    }

    /// Consume `Notification::PortData` and `Notification::PortClosed` directly
    /// in Rust. Returns `true` if the notification was handled (and should NOT
    /// be forwarded to the UI/WebView).
    pub fn handle_notification(&self, machine_id: &str, notification: &Notification) -> bool {
        match notification {
            Notification::PortData { tunnel, data } => {
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                    self.tunnels.lock().unwrap().deliver(machine_id, tunnel, TunnelIncoming::Data(bytes));
                }
                true
            }
            Notification::PortClosed { tunnel, .. } => {
                self.tunnels.lock().unwrap().deliver(machine_id, tunnel, TunnelIncoming::Closed);
                true
            }
            _ => false,
        }
    }

    /// Stop forwarding `(machine_id, remote_port)` and close its local listener.
    pub fn stop(&self, machine_id: &str, remote_port: u16) {
        let key = (machine_id.to_string(), remote_port);
        if let Some(active) = self.forwards.lock().unwrap().remove(&key) {
            let _ = active.shutdown.send(true);
        }
    }

    /// Stop all forwards and active tunnels for `machine_id` (e.g. on disconnect).
    pub fn stop_machine(&self, machine_id: &str) {
        let removed_forwards: Vec<ActiveForward> = {
            let mut forwards = self.forwards.lock().unwrap();
            let keys: Vec<(String, u16)> =
                forwards.keys().filter(|(m, _)| m == machine_id).cloned().collect();
            keys.into_iter().filter_map(|k| forwards.remove(&k)).collect()
        };
        for active in removed_forwards {
            let _ = active.shutdown.send(true);
        }
        let removed_tunnels = self.tunnels.lock().unwrap().stop_machine(machine_id);
        for tx in removed_tunnels {
            let _ = tx.send(TunnelIncoming::Closed);
        }
    }

    /// Stop all active forwards and tunnels across all machines.
    pub fn stop_all(&self) {
        let forwards: Vec<ActiveForward> =
            self.forwards.lock().unwrap().drain().map(|(_, active)| active).collect();
        for active in forwards {
            let _ = active.shutdown.send(true);
        }
        let tunnels = self.tunnels.lock().unwrap().stop_all();
        for tx in tunnels {
            let _ = tx.send(TunnelIncoming::Closed);
        }
    }
}

impl Drop for PortForwarder {
    fn drop(&mut self) {
        self.stop_all();
    }
}

async fn accept_loop(
    listener: TcpListener,
    machine: String,
    remote: Arc<Remote>,
    remote_port: u16,
    tunnels: Arc<Mutex<TunnelState>>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let machine = machine.clone();
                        let remote = remote.clone();
                        let tunnels = tunnels.clone();
                        let shutdown = shutdown.clone();
                        tokio::spawn(async move {
                            pump_socket(stream, machine, remote, remote_port, tunnels, shutdown).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        }
    }
}

async fn pump_socket(
    stream: TcpStream,
    machine: String,
    remote: Arc<Remote>,
    remote_port: u16,
    tunnels: Arc<Mutex<TunnelState>>,
    mut shutdown: watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    let guard = OpenGuard::new(tunnels.clone(), machine.clone());
    let tunnel = match remote.request(Request::PortOpen { port: remote_port }).await {
        Ok(Response::PortOpened { tunnel }) => tunnel,
        _ => return,
    };

    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<TunnelIncoming>();
    guard.register(tunnel.clone(), in_tx);

    let (mut read_half, mut write_half) = stream.into_split();

    // Remote -> local TCP writer.
    let mut writer = tokio::spawn(async move {
        while let Some(msg) = in_rx.recv().await {
            match msg {
                TunnelIncoming::Data(bytes) => {
                    if write_half.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
                TunnelIncoming::Closed => break,
            }
        }
        let _ = write_half.shutdown().await;
    });

    // Local -> remote TCP reader.
    let read_remote = remote.clone();
    let read_tunnel = tunnel.clone();
    let mut reader = tokio::spawn(async move {
        let mut buf = vec![0u8; WRITE_CHUNK_BYTES];
        loop {
            match read_half.read(&mut buf).await {
                Ok(0) => return true, // Clean local write-side EOF; allow remote response to finish.
                Ok(n) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                    if read_remote
                        .request(Request::PortWrite { tunnel: read_tunnel.clone(), data })
                        .await
                        .is_err()
                    {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    });

    let mut need_remote_close = true;
    tokio::select! {
        _ = shutdown.changed() => {
            reader.abort();
            writer.abort();
        }
        _ = &mut writer => {
            // Remote side closed or local write failed.
            reader.abort();
            need_remote_close = false;
        }
        read_res = &mut reader => {
            if matches!(read_res, Ok(true)) {
                // Local client cleanly closed its write half (common in HTTP/1.1);
                // wait for the remote response to finish or shutdown to fire.
                tokio::select! {
                    _ = shutdown.changed() => {
                        writer.abort();
                    }
                    _ = &mut writer => {
                        need_remote_close = false;
                    }
                }
            } else {
                writer.abort();
            }
        }
    }

    tunnels.lock().unwrap().remove(&machine, &tunnel);
    if need_remote_close {
        let _ = remote.request(Request::PortClose { tunnel }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_port_data_and_closed_before_registration_deliver_in_order() {
        let forwarder = PortForwarder::new();
        let guard = OpenGuard::new(forwarder.tunnels.clone(), "server-1".to_string());

        // Server-first banner + immediate close arrive before pump_socket wakes up and registers.
        let banner = base64::engine::general_purpose::STANDARD.encode(b"SSH-2.0-banner\r\n");
        let second = base64::engine::general_purpose::STANDARD.encode(b"more-bytes");
        assert!(forwarder.handle_notification(
            "server-1",
            &Notification::PortData { tunnel: "pf-7".into(), data: banner },
        ));
        assert!(forwarder.handle_notification(
            "server-1",
            &Notification::PortData { tunnel: "pf-7".into(), data: second },
        ));
        assert!(forwarder.handle_notification(
            "server-1",
            &Notification::PortClosed { tunnel: "pf-7".into(), error: None },
        ));

        let (tx, mut rx) = mpsc::unbounded_channel();
        guard.register("pf-7".to_string(), tx);

        assert_eq!(rx.try_recv().unwrap(), TunnelIncoming::Data(b"SSH-2.0-banner\r\n".to_vec()));
        assert_eq!(rx.try_recv().unwrap(), TunnelIncoming::Data(b"more-bytes".to_vec()));
        assert_eq!(rx.try_recv().unwrap(), TunnelIncoming::Closed);
        assert!(rx.try_recv().is_err());

        // Because Closed was already drained and opening dropped to 0, no active or pending state remains.
        let state = forwarder.tunnels.lock().unwrap();
        assert!(state.active.is_empty());
        assert!(state.opening.is_empty());
        assert!(state.pending.is_empty());
    }

    #[test]
    fn dropped_open_guard_clears_pending_when_last_open_fails() {
        let forwarder = PortForwarder::new();
        let guard = OpenGuard::new(forwarder.tunnels.clone(), "server-1".to_string());
        let data = base64::engine::general_purpose::STANDARD.encode(b"orphan");
        forwarder.handle_notification("server-1", &Notification::PortData { tunnel: "pf-9".into(), data });
        assert_eq!(forwarder.tunnels.lock().unwrap().pending.len(), 1);
        drop(guard);
        let state = forwarder.tunnels.lock().unwrap();
        assert!(state.opening.is_empty());
        assert!(state.pending.is_empty());
    }
}
