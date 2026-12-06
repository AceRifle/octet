//! The servers a thread's terminal runs, asked of the real engine the way
//! a window asks (`Request::BrowserServers`). The programs a thread's
//! worker starts are tried in `octet-engine`'s own tests (`local_servers`).

mod common;

use std::time::Duration;

use common::*;

use common::ports::free_port;

#[tokio::test]
async fn a_server_started_in_a_threads_terminal_is_listed_for_that_thread_only() {
    let h = Harness::start("local-servers").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    let other = h.thread().await;
    if cfg!(unix) && std::process::Command::new("python3").arg("--version").output().is_err() {
        println!("local-servers: python3 is not here; it passes without running");
        return;
    }
    let terminal = h.client.terminal_open(&thread, 100, 30).await.expect("the terminal did not open");
    let port = free_port();
    // On Linux the server is started by a shell that ends at once.
    let command = if cfg!(windows) {
        format!("$l=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,{port});$l.Start()\r")
    } else if cfg!(target_os = "macos") {
        // (macOS has no `timeout`: perl sets the alarm that ends it.)
        format!(
            "sh -c 'perl -e \"alarm 60; exec @ARGV\" python3 -m http.server {port} --bind 127.0.0.1 \
             >/dev/null 2>&1 &'\r"
        )
    } else {
        format!("sh -c 'timeout 60 python3 -m http.server {port} --bind 127.0.0.1 >/dev/null 2>&1 &'\r")
    };
    h.client.terminal_input(&terminal.id, &command).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let servers = loop {
        let servers = h.client.browser_servers(&thread).await.unwrap();
        if servers.iter().any(|server| server.port == port) {
            break servers;
        }
        assert!(tokio::time::Instant::now() < deadline, "the terminal's server was not listed: {servers:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let server = servers.iter().find(|server| server.port == port).unwrap();
    assert!(!server.program.is_empty() && server.since.is_some(), "{server:?}");
    println!("listed: {servers:?}");
    // Another thread does not run it.
    assert!(h.client.browser_servers(&other).await.unwrap().iter().all(|server| server.port != port));
    assert!(h.client.browser_servers("no-such-thread").await.is_err());

    // The terminal closes: the server goes with it.
    h.client.terminal_close(&terminal.id).await.unwrap();
    if cfg!(windows) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while h.client.browser_servers(&thread).await.unwrap().iter().any(|server| server.port == port) {
            assert!(tokio::time::Instant::now() < deadline, "the closed terminal's server is still listed");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}
