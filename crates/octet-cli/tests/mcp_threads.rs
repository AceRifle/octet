//! Cross-project and cross-machine MCP `thread_*` tools end to end:
//! real `octet __mcp`, real engine, fake agent, and an in-process Connect hub
//! between two scratch Octet homes (Server + PC).

mod common;

use std::path::Path;
use std::process::Stdio;

use common::connect::Two;
use common::*;
use octet_core::model::{PermissionMode, ThreadStatus};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Minimal JSON-RPC client speaking to `octet __mcp` over stdio.
struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    async fn start(home: &Path, thread: &str) -> Self {
        let mut child = Command::new(octet_binary())
            .args(["__mcp", "--thread", thread, "--home"])
            .arg(home)
            .args(["--delegate", "false"])
            .env("OCTET_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("could not spawn `octet __mcp`");
        let stdin = child.stdin.take().expect("mcp stdin");
        let stdout = BufReader::new(child.stdout.take().expect("mcp stdout"));
        let mut client = Self { child, stdin, stdout, next_id: 1 };
        let init = client.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
        assert!(init["serverInfo"]["name"] == "octet", "bad init: {init}");
        client
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let line = format!("{}\n", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        self.stdin.write_all(line.as_bytes()).await.expect("write mcp request");
        self.stdin.flush().await.expect("flush mcp request");
        let mut buf = String::new();
        loop {
            buf.clear();
            let read = tokio::time::timeout(PATIENCE, self.stdout.read_line(&mut buf))
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for MCP response to {method}"))
                .expect("read mcp stdout");
            assert!(read > 0, "MCP server closed stdout before answering {method}");
            let msg: Value = serde_json::from_str(&buf).expect("valid JSON-RPC from MCP");
            if msg.get("id") == Some(&json!(id)) {
                assert!(msg.get("error").is_none(), "JSON-RPC error from {method}: {msg}");
                return msg["result"].clone();
            }
        }
    }

    async fn call(&mut self, name: &str, arguments: Value) -> (String, bool) {
        let result = self.request("tools/call", json!({ "name": name, "arguments": arguments })).await;
        let text = result["content"][0]["text"].as_str().unwrap_or_default().to_string();
        let is_error = result["isError"].as_bool().unwrap_or(false);
        (text, is_error)
    }

    async fn close(mut self) {
        drop(self.stdin);
        let _ = tokio::time::timeout(PATIENCE, self.child.wait()).await;
    }
}

/// Extract the thread ID inside backticks after `Thread \`` in a tool response.
fn extract_thread_id(output: &str) -> String {
    let marker = "Thread `";
    let start = output.find(marker).unwrap_or_else(|| panic!("no `Thread \\`` in:\n{output}")) + marker.len();
    let end = output[start..].find('`').unwrap_or_else(|| panic!("unterminated backtick in:\n{output}"));
    output[start..start + end].to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn cross_project_local_create_list_read_send_and_permission_inheritance() {
    let h = Harness::start("mcp-threads-local").await;
    h.account("claude", "main").await;

    let project_b = h.paths.root().parent().unwrap().join("project-b");
    std::fs::create_dir_all(&project_b).unwrap();

    // Calling thread in Project A with PermissionMode::Ask.
    let caller =
        h.client.create_thread(&h.project, None, None, Some(PermissionMode::Ask)).await.unwrap().meta.id;
    let mut mcp = McpClient::start(h.paths.root(), &caller).await;

    // Create a thread in Project B with prompt + wait: true.
    let (created_text, is_err) = mcp
        .call(
            "thread_create",
            json!({
                "project_dir": project_b.to_string_lossy(),
                "prompt": "hello from B",
                "title": "Project B worker",
                "wait": true,
            }),
        )
        .await;
    assert!(!is_err, "thread_create failed:\n{created_text}");
    assert!(created_text.contains("You said: hello from B"), "{created_text}");
    let id_b = extract_thread_id(&created_text);

    // Permission mode must NOT escalate beyond Ask.
    let threads = h.client.threads(true).await.unwrap();
    let snap_b = threads.iter().find(|t| t.meta.id == id_b).expect("thread B in engine");
    assert_eq!(snap_b.meta.permission, PermissionMode::Ask);

    // Default thread_list (project: true) shows only Project A.
    let (list_default, is_err) = mcp.call("thread_list", json!({})).await;
    assert!(!is_err, "{list_default}");
    assert!(list_default.contains(&caller), "{list_default}");
    assert!(!list_default.contains(&id_b), "default list should not include Project B:\n{list_default}");

    // thread_list(project: false) shows both projects.
    let (list_all, is_err) = mcp.call("thread_list", json!({ "project": false })).await;
    assert!(!is_err, "{list_all}");
    assert!(list_all.contains(&caller) && list_all.contains(&id_b), "{list_all}");

    // thread_list(project_dir: Project B with trailing slash) shows only Project B.
    let dir_with_slash = format!("{}{}", project_b.display(), std::path::MAIN_SEPARATOR);
    let (list_b, is_err) = mcp.call("thread_list", json!({ "project_dir": dir_with_slash })).await;
    assert!(!is_err, "{list_b}");
    assert!(list_b.contains(&id_b), "project_dir filter missed Project B:\n{list_b}");
    assert!(!list_b.contains(&format!("- {caller}")), "project_dir filter included Project A:\n{list_b}");

    // thread_read reads Project B's transcript.
    let (read_text, is_err) = mcp.call("thread_read", json!({ "thread": &id_b })).await;
    assert!(!is_err, "{read_text}");
    assert!(
        read_text.contains("hello from B") && read_text.contains("You said: hello from B"),
        "{read_text}"
    );

    // thread_send(wait: true) sends a follow-up and returns its reply.
    let (send_text, is_err) =
        mcp.call("thread_send", json!({ "thread": &id_b, "message": "follow up B", "wait": true })).await;
    assert!(!is_err, "{send_text}");
    assert!(send_text.contains("You said: follow up B"), "{send_text}");

    mcp.close().await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_thread_send_wait_returns_queued_turn_reply() {
    let mut h = Harness::start("mcp-threads-queue").await;
    h.account("claude", "main").await;

    let project_b = h.paths.root().parent().unwrap().join("project-b");
    std::fs::create_dir_all(&project_b).unwrap();

    let caller = h.thread().await;
    let target = h.client.create_thread(&project_b, None, None, None).await.unwrap().meta.id;
    h.subscribe(&target, 0).await;

    // Make the target thread busy with a held slow turn.
    h.hold(true);
    h.client.send(&target, "[slow] first busy task").await.unwrap();
    h.wait_for(&target, |snap| snap.meta.status == ThreadStatus::Running).await;

    // Call thread_send(wait: true, steer: false) while target is busy.
    let home = h.paths.root().to_path_buf();
    let caller_id = caller.clone();
    let target_id = target.clone();
    let send_task = tokio::spawn(async move {
        let mut mcp = McpClient::start(&home, &caller_id).await;
        let res = mcp
            .call(
                "thread_send",
                json!({ "thread": target_id, "message": "second queued task", "wait": true }),
            )
            .await;
        mcp.close().await;
        res
    });

    // Wait until the message is queued behind the running turn, then release the hold.
    h.wait_for(&target, |snap| snap.queue.len() == 1).await;
    h.hold(false);

    let (reply, is_err) = send_task.await.expect("send task panicked");
    assert!(!is_err, "queued thread_send failed:\n{reply}");
    let body = reply.split_once("replied:\n\n").map_or(reply.as_str(), |(_, body)| body);
    assert!(body.contains("You said: second queued task"), "expected queued turn's reply, got:\n{reply}");
    assert!(
        !body.contains("first busy task"),
        "returned earlier in-flight turn's reply instead of queued turn:\n{reply}"
    );

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cross_machine_over_connect_list_create_read_send() {
    let two = Two::start("mcp-threads-connect").await;
    two.s.account("claude", "server-main").await;
    two.p.account("claude", "pc-main").await;

    let caller = two
        .p
        .client
        .create_thread(&two.p.project, None, None, Some(PermissionMode::Ask))
        .await
        .unwrap()
        .meta
        .id;
    let mut mcp = McpClient::start(two.p.paths.root(), &caller).await;

    // 1. thread_list on Server works and includes Machine header.
    let (list_empty, is_err) = mcp.call("thread_list", json!({ "machine": "Server" })).await;
    assert!(!is_err, "remote thread_list failed:\n{list_empty}");
    assert!(list_empty.contains("Machine: Server"), "{list_empty}");

    // 2. thread_create on Server WITHOUT project_dir is refused clearly.
    let (missing_dir, is_err) =
        mcp.call("thread_create", json!({ "machine": "Server", "prompt": "no dir" })).await;
    assert!(is_err, "expected error when project_dir omitted on remote:\n{missing_dir}");
    assert!(missing_dir.contains("project_dir") && missing_dir.contains("Server"), "{missing_dir}");

    // 3. thread_create on Server WITH project_dir executes end-to-end on Server.
    let (created, is_err) = mcp
        .call(
            "thread_create",
            json!({
                "machine": "Server",
                "project_dir": two.s.project.to_string_lossy(),
                "prompt": "hello server",
                "title": "Remote worker",
                "wait": true,
            }),
        )
        .await;
    assert!(!is_err, "remote thread_create failed:\n{created}");
    assert!(created.contains("Machine: Server"), "{created}");
    assert!(created.contains("You said: hello server"), "{created}");
    let remote_id = extract_thread_id(&created);

    // Verify the thread really lives on Server and inherited Ask permission.
    let server_threads = two.s.client.threads(true).await.unwrap();
    let remote_snap = server_threads.iter().find(|t| t.meta.id == remote_id).expect("thread on Server");
    assert_eq!(remote_snap.meta.permission, PermissionMode::Ask);

    // 4. thread_list on Server shows the new thread without (current).
    let (list_after, is_err) = mcp.call("thread_list", json!({ "machine": "Server" })).await;
    assert!(!is_err, "{list_after}");
    assert!(list_after.contains("Machine: Server"), "{list_after}");
    assert!(list_after.contains(&remote_id), "{list_after}");
    assert!(!list_after.contains("(current)"), "{list_after}");

    // 5. thread_read on Server reads the remote transcript.
    let (read_text, is_err) =
        mcp.call("thread_read", json!({ "machine": "Server", "thread": &remote_id })).await;
    assert!(!is_err, "remote thread_read failed:\n{read_text}");
    assert!(read_text.contains("Machine: Server"), "{read_text}");
    assert!(
        read_text.contains("hello server") && read_text.contains("You said: hello server"),
        "{read_text}"
    );

    // 6. thread_send on Server sends a follow-up and waits for the remote reply.
    let (send_text, is_err) = mcp
        .call(
            "thread_send",
            json!({ "machine": "Server", "thread": &remote_id, "message": "ping server", "wait": true }),
        )
        .await;
    assert!(!is_err, "remote thread_send failed:\n{send_text}");
    assert!(send_text.contains("Machine: Server"), "{send_text}");
    assert!(send_text.contains("You said: ping server"), "{send_text}");

    mcp.close().await;
    two.finish().await;
}
