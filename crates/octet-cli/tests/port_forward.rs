//! Forwarding a remote machine's loopback dev server through Octet Connect:
//! - HTTP GET and multi-chunk TCP echo through `PortForwarder` bound on `127.0.0.1:0`
//! - `PortOpen { port: 0 }` refused
//! - Cross-connection isolation: another connection cannot write to or close someone else's tunnel
//! - Clean teardown on forwarder stop / disconnect

mod common;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use common::connect::*;
use common::*;
use octet_connect::{Channel, Remote, RemoteEvent, RemoteOptions, Session};
use octet_core::proto::{EngineFrame, Notification, Request, Response, UiFrame};
use octet_window::forward::PortForwarder;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A minimal direct Connect channel to a remote engine, for protocol-level checks.
struct Far {
    channel: Channel,
    next_id: u64,
    told: Vec<Notification>,
}

impl Far {
    async fn open(session: &Session, machine: &str) -> Far {
        session.up().await.expect("the session did not come up");
        let channel = session.open(machine).await.expect("the machine was not opened");
        Far { channel, next_id: 100, told: Vec::new() }
    }

    async fn frame(&mut self) -> EngineFrame {
        loop {
            let text = tokio::time::timeout(PATIENCE, self.channel.next())
                .await
                .expect("nothing came through the channel")
                .unwrap_or_else(|| panic!("the channel closed: {:?}", self.channel.why()));
            if let Ok(frame) = serde_json::from_str(&text) {
                return frame;
            }
        }
    }

    async fn ask(&mut self, req: Request) -> Result<Response, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.channel.send(&UiFrame { id, req, request_id: None }).expect("the channel is closed");
        loop {
            match self.frame().await {
                EngineFrame::Response { id: answered, ok, err } if answered == id => {
                    return match (ok, err) {
                        (Some(response), _) => Ok(response),
                        (None, err) => Err(err.unwrap_or_default()),
                    };
                }
                EngineFrame::Response { .. } => {}
                EngineFrame::Notify(notification) => self.told.push(notification),
            }
        }
    }
}

/// Start a tiny loopback HTTP server on `127.0.0.1:0` that serves:
/// - `GET /hello` -> 200 OK with a known body
/// - `POST /echo` -> echoes back a multi-chunk payload (> 64 KiB)
async fn start_test_dev_server() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind loopback dev server");
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end = loop {
                    match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                        }
                    }
                };
                let head = String::from_utf8_lossy(&buf[..header_end]);
                let first_line = head.lines().next().unwrap_or("");
                if first_line.starts_with("GET /hello ") {
                    let body = "hello from remote dev server!";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.shutdown().await;
                } else if first_line.starts_with("POST /echo ") {
                    let content_len: usize = head
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok()).flatten()
                        })
                        .unwrap_or(0);
                    let mut body = buf[header_end..].to_vec();
                    while body.len() < content_len {
                        match socket.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => body.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let resp_head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(resp_head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                    let _ = socket.shutdown().await;
                }
            });
        }
    });
    (port, handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_dev_server_forwards_over_connect_and_enforces_isolation() {
    common::setup(&[]);
    let two = Two::start("port-forward").await;
    let (remote_port, _dev_server) = start_test_dev_server().await;

    // 1. Protocol-level checks: port == 0 refused, cross-connection isolation.
    let session = window(&two.p.paths);
    let mut conn_a = Far::open(&session, &two.server).await;
    let mut conn_b = Far::open(&session, &two.server).await;

    let zero_err = conn_a.ask(Request::PortOpen { port: 0 }).await.expect_err("port 0 must be refused");
    assert!(!zero_err.is_empty());

    let Ok(Response::PortOpened { tunnel }) = conn_a.ask(Request::PortOpen { port: remote_port }).await
    else {
        panic!("conn_a could not open tunnel to remote_port");
    };

    // conn_b MUST NOT be allowed to write to or close conn_a's tunnel!
    let encoded = base64::engine::general_purpose::STANDARD.encode(b"GET /hello HTTP/1.1\r\n\r\n");
    conn_b
        .ask(Request::PortWrite { tunnel: tunnel.clone(), data: encoded })
        .await
        .expect_err("another connection must not write to conn_a's tunnel");
    conn_b
        .ask(Request::PortClose { tunnel: tunnel.clone() })
        .await
        .expect_err("another connection must not close conn_a's tunnel");

    // conn_a can cleanly close its own tunnel.
    assert!(matches!(conn_a.ask(Request::PortClose { tunnel }).await, Ok(Response::Ok)));

    // 2. Full end-to-end PortForwarder test: HTTP GET + multi-chunk echo (> 64 KiB).
    let (remote, mut events) = Remote::start(&session, &two.server, RemoteOptions::default());
    let remote = Arc::new(remote);
    let forwarder = Arc::new(PortForwarder::new());

    // Wait for Remote to come up and pump PortData / PortClosed into PortForwarder.
    loop {
        match tokio::time::timeout(PATIENCE, events.recv())
            .await
            .expect("remote did not come up")
            .expect("remote events ended")
        {
            RemoteEvent::Up(welcome) => {
                assert!(
                    welcome.capabilities.iter().any(|c| c == "port_forward"),
                    "remote engine must advertise port_forward"
                );
                break;
            }
            RemoteEvent::Down(_) | RemoteEvent::Notify(_) => {}
        }
    }
    let pump_forwarder = forwarder.clone();
    let machine_id = two.server.clone();
    let pump = tokio::spawn(async move {
        while let Some(ev) = events.recv().await {
            if let RemoteEvent::Notify(note) = ev {
                let _ = pump_forwarder.handle_notification(&machine_id, &note);
            }
        }
    });

    let local_port =
        forwarder.start(&two.server, remote.clone(), remote_port).await.expect("PortForwarder::start failed");
    assert_ne!(local_port, 0);
    // Starting again for the same (machine, remote_port) reuses the same local port.
    let same_port = forwarder
        .start(&two.server, remote.clone(), remote_port)
        .await
        .expect("second PortForwarder::start failed");
    assert_eq!(local_port, same_port);

    // 2a. Real HTTP GET through 127.0.0.1:<local_port>
    let mut client = TcpStream::connect(("127.0.0.1", local_port)).await.expect("connect local forward");
    client.write_all(b"GET /hello HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), client.read_to_end(&mut response))
        .await
        .expect("HTTP GET timed out")
        .expect("HTTP GET read failed");
    let response_text = String::from_utf8_lossy(&response);
    assert!(response_text.starts_with("HTTP/1.1 200 OK\r\n"), "unexpected status: {response_text}");
    assert!(response_text.ends_with("hello from remote dev server!"), "unexpected body: {response_text}");

    // 2b. Multi-chunk echo (> 100 KiB to exercise chunking both ways)
    let payload: Vec<u8> = (0..100_000usize).map(|i| (i % 251) as u8).collect();
    let mut echo_client =
        TcpStream::connect(("127.0.0.1", local_port)).await.expect("connect local forward for echo");
    let req_head = format!(
        "POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    echo_client.write_all(req_head.as_bytes()).await.unwrap();
    echo_client.write_all(&payload).await.unwrap();
    let mut echo_resp = Vec::new();
    tokio::time::timeout(Duration::from_secs(15), echo_client.read_to_end(&mut echo_resp))
        .await
        .expect("multi-chunk echo timed out")
        .expect("multi-chunk echo read failed");
    let split =
        echo_resp.windows(4).position(|w| w == b"\r\n\r\n").expect("HTTP header separator in echo response")
            + 4;
    assert_eq!(&echo_resp[split..], payload.as_slice(), "echo payload mismatch");

    // 3. Teardown: stopping the forwarder closes the local listener cleanly.
    forwarder.stop(&two.server, remote_port);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        TcpStream::connect(("127.0.0.1", local_port)).await.is_err(),
        "local listener should be closed after stop"
    );

    pump.abort();
}
