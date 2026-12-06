//! A public name in front of the hub: `publish`, `unpublish`, the tunnel
//! the hub is handed, and trying the address from outside.

use std::sync::Mutex;

use super::*;
use crate::outside::{self, Outside};
use crate::tunnel::{Cloudflare, Tunnel, TunnelState};

/// A tunnel that only writes down what it is told.
#[derive(Debug, Default)]
struct Told {
    said: Mutex<Vec<String>>,
}

impl Told {
    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }
}

impl Tunnel for Told {
    fn start(&self, published: &Cloudflare, port: u16) {
        self.said.lock().unwrap().push(format!("start {} {} {port}", published.name, published.tunnel));
    }
    fn stop(&self) {
        self.said.lock().unwrap().push("stop".into());
    }
    fn state(&self) -> TunnelState {
        TunnelState { connected: true, connections: 4, since: None, why: None }
    }
}

fn publish(address: Option<String>) -> Question {
    Question::Publish {
        name: "octet.example.com".into(),
        tunnel: "6ff42ae2-765d-4adf-8112-31c55c1551ef".into(),
        tunnel_name: Some("octet-ab12cd34".into()),
        address,
    }
}

async fn status(server: &Server) -> admin::Status {
    let Reply::Status(status) = server.ask(Question::Status).await.unwrap() else { panic!() };
    status
}

fn hub_json(server: &Server) -> Value {
    serde_json::from_str(&std::fs::read_to_string(files::hub_file(&server.paths)).unwrap()).unwrap()
}

#[tokio::test]
async fn a_hub_without_a_tunnel_does_not_publish() {
    let server = Server::start("publish-none").await;
    let err = server.ask(publish(None)).await.unwrap_err();
    assert_eq!(err.to_string(), hub::NO_TUNNEL);
    let status = status(&server).await;
    assert!(!status.public && status.published.is_none());
    assert_eq!(status.address, Some(server.address()));
    server.end().await;
}

#[tokio::test]
async fn publishing_sets_the_address_and_runs_the_tunnel_with_the_hub() {
    let told = Arc::new(Told::default());
    let tunnel: Arc<dyn Tunnel> = told.clone();
    let mut server = Server::start_with("publish-run", |options| options.tunnel = Some(tunnel)).await;
    assert!(told.said().is_empty());

    assert_eq!(server.ask(publish(None)).await.unwrap(), Reply::Done);
    let port = server.port;
    assert_eq!(told.said(), [format!("start octet.example.com 6ff42ae2-765d-4adf-8112-31c55c1551ef {port}")]);
    let now = status(&server).await;
    assert_eq!(now.address.as_deref(), Some("wss://octet.example.com"));
    assert!(now.public && now.approval);
    let published = now.published.unwrap();
    assert_eq!(published.name, "octet.example.com");
    assert_eq!(published.tunnel_name.as_deref(), Some("octet-ab12cd34"));
    assert_eq!(published.state.unwrap().connections, 4);
    let file = hub_json(&server);
    assert_eq!(file["cloudflare"]["name"], "octet.example.com");
    assert_eq!(file["cloudflare"]["tunnel"], "6ff42ae2-765d-4adf-8112-31c55c1551ef");
    assert_eq!(file["public"], true);

    // Another address is refused while it is published.
    let err = server
        .ask(Question::SetAddress {
            address: "wss://other.example.com".into(),
            tailscale: None,
            public: None,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("octet connect unpublish"), "{err}");
    // Approval cannot be switched off either (the address is public).
    assert!(server.ask(Question::SetApproval { on: false }).await.is_err());

    // The hub writes hub.json for its own reasons: what is published stays.
    let own = PrivateKey::new();
    server.ask(Question::AddMachine { name: "PC".into(), public_key: own.public() }).await.unwrap();
    assert_eq!(hub_json(&server)["cloudflare"]["name"], "octet.example.com");

    // It stops with the hub, and starts with it again.
    server.stop().await;
    assert_eq!(told.said().last().map(String::as_str), Some("stop"));
    let hub = hub::start(server.options.clone()).await.unwrap();
    let port = hub.port();
    server.port = port;
    server.hub = Some(hub);
    assert_eq!(
        told.said().last().cloned(),
        Some(format!("start octet.example.com 6ff42ae2-765d-4adf-8112-31c55c1551ef {port}"))
    );
    server.end().await;
}

#[tokio::test]
async fn unpublishing_stops_the_tunnel_and_clears_the_address() {
    let told = Arc::new(Told::default());
    let tunnel: Arc<dyn Tunnel> = told.clone();
    let mut server = Server::start_with("publish-undo", |options| options.tunnel = Some(tunnel)).await;
    server.ask(publish(None)).await.unwrap();
    assert_eq!(server.ask(Question::Unpublish).await.unwrap(), Reply::Done);
    assert_eq!(told.said().last().map(String::as_str), Some("stop"));
    let now = status(&server).await;
    assert_eq!(now.address, None);
    assert!(!now.public && now.published.is_none());
    // Letting new devices in stays as it was.
    assert!(now.approval);
    assert!(hub_json(&server).get("cloudflare").is_none());

    // A hub started again runs no tunnel.
    let before = told.said().len();
    server.stop().await;
    let hub = hub::start(server.options.clone()).await.unwrap();
    server.port = hub.port();
    server.hub = Some(hub);
    assert!(!told.said()[before..].iter().any(|said| said.starts_with("start")), "{:?}", told.said());

    // Nothing published: an address given another way is kept.
    server
        .ask(Question::SetAddress { address: server.address(), tailscale: None, public: None })
        .await
        .unwrap();
    server.ask(Question::Unpublish).await.unwrap();
    assert_eq!(status(&server).await.address, Some(server.address()));
    server.end().await;
}

#[tokio::test]
async fn the_address_is_tried_from_outside_up_to_the_challenge() {
    let told = Arc::new(Told::default());
    let tunnel: Arc<dyn Tunnel> = told.clone();
    let server = Server::start_with("publish-outside", |options| options.tunnel = Some(tunnel)).await;
    // (In a test the published address is the hub's own.)
    server.ask(publish(Some(server.address()))).await.unwrap();
    assert_eq!(status(&server).await.address, Some(server.address()));
    let wait = Duration::from_secs(10);
    assert_eq!(outside::check(&server.address(), &server.key.public(), wait).await, Outside::Works);
    // Another hub's key: something else answers.
    let other = PrivateKey::new().public();
    assert_eq!(outside::check(&server.address(), &other, wait).await, Outside::SomethingElse);
    // The try leaves nothing: no device asks, none came in, and it did not
    // count as a refused try.
    let now = status(&server).await;
    assert_eq!(now.waiting, 0);
    assert_eq!(now.devices, 0);
    assert!(now.connected.is_empty());
    server.end().await;
}

/// Something that answers every request with `status` in plain HTTP.
async fn answering(status: &'static str) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(
                    format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").as_bytes(),
                )
                .await;
        }
    });
    (port, task)
}

#[tokio::test]
async fn each_way_the_outside_try_fails_is_told_apart() {
    let key = PrivateKey::new().public();
    let wait = Duration::from_secs(10);
    let (port, task) = answering("530 <none>").await;
    assert_eq!(outside::check(&format!("ws://127.0.0.1:{port}"), &key, wait).await, Outside::NotConnected);
    task.abort();
    let (port, task) = answering("403 Forbidden").await;
    assert_eq!(outside::check(&format!("ws://127.0.0.1:{port}"), &key, wait).await, Outside::Refused(403));
    task.abort();
    // Nothing there at port 1:
    // the system never hands it out, and nothing listens
    // there. (A port bound and let go again may be another test's
    // by the time it is asked.)
    assert_eq!(outside::check("ws://127.0.0.1:1", &key, wait).await, Outside::Unreachable);
    // A WebSocket that never says anything.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let silent = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(socket);
    });
    let short = Duration::from_secs(2);
    assert_eq!(outside::check(&format!("ws://127.0.0.1:{port}"), &key, short).await, Outside::NoAnswer);
    silent.abort();
}
