//! A small client for tool servers that speak the Model Context Protocol
//! over standard input and output (one JSON-RPC message per line).
//!
//! Vendor programs bring their own; the models Octet talks to directly get
//! this one. It serves Octet's own tool server (`delegate`, `skill`) and
//! the user's own tool servers, and is what tries one of those out.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;

use super::tools::Outcome;
use super::wire::ToolDef;
use super::Cancel;

const PROTOCOL: &str = "2025-06-18";
/// How long a server gets to say hello and list its tools.
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

pub struct McpClient {
    /// The name the server goes by, for messages.
    name: String,
    child: Child,
    job: Option<crate::process::ChildJob>,
    stdin: ChildStdin,
    waiting: Waiting,
    next_id: u64,
    pub tools: Vec<ToolDef>,
}

impl McpClient {
    /// Start Octet's own server, shake hands and ask which tools it offers.
    pub async fn start(name: &str, command: &PathBuf, args: &[String]) -> Result<Self> {
        Self::start_for(name, command, args, SETUP_TIMEOUT).await
    }

    /// Start a stdio server with a caller-supplied setup timeout (used for
    /// Octet's own server and the `octet __mcp-run` lazy launcher).
    pub async fn start_for(
        name: &str,
        command: &PathBuf,
        args: &[String],
        patience: Duration,
    ) -> Result<Self> {
        let mut cmd = Command::new(command);
        cmd.args(args);
        Self::run(name, cmd, patience).await
    }

    /// Start a tool server of the user's. It is their program, not a
    /// vendor's: it runs with the user's own environment plus what its
    /// entry sets, minus Octet's own secrets (see `crate::mcp::user_env`).
    pub async fn start_user(
        name: &str,
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        patience: Duration,
    ) -> Result<Self> {
        let mut cmd = Command::new(crate::mcp::program(command));
        cmd.args(args);
        crate::mcp::user_env(&mut cmd, env);
        Self::run(name, cmd, patience).await
    }

    async fn run(name: &str, mut cmd: Command, patience: Duration) -> Result<Self> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().with_context(|| format!("could not start the {name} tool server"))?;
        let job = crate::process::ChildJob::assign(&child);
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;

        let waiting: Waiting = Arc::default();
        let answers = waiting.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                // Only answers are of interest; what the server says on its
                // own (progress, log lines) is let go.
                let Some(id) = message["id"].as_u64().filter(|_| message.get("method").is_none()) else {
                    continue;
                };
                if let Some(waiter) = lock(&answers).remove(&id) {
                    let _ = waiter.send(message);
                }
            }
            // The server has gone: nobody is going to be answered.
            lock(&answers).clear();
        });

        let mut client =
            Self { name: name.to_string(), child, job, stdin, waiting, next_id: 0, tools: Vec::new() };
        let setup = async {
            let hello = client
                .request(
                    "initialize",
                    json!({
                        "protocolVersion": PROTOCOL,
                        "capabilities": {},
                        "clientInfo": { "name": "octet", "version": env!("CARGO_PKG_VERSION") },
                    }),
                )
                .await?
                .await
                .map_err(|_| anyhow!("the {name} tool server stopped before it answered"))?;
            if let Some(error) = hello["error"]["message"].as_str() {
                bail!("the {name} tool server refused the connection: {error}");
            }
            client.notify("notifications/initialized", json!({})).await?;
            let listed = client
                .request("tools/list", json!({}))
                .await?
                .await
                .map_err(|_| anyhow!("the {name} tool server stopped before it answered"))?;
            anyhow::Ok(listed)
        };
        let listed = tokio::time::timeout(patience, setup).await.map_err(|_| {
            anyhow!("the {name} tool server did not answer in {} seconds", patience.as_secs())
        })??;
        if let Some(error) = listed["error"]["message"].as_str() {
            bail!("the {name} tool server could not list its tools: {error}");
        }
        client.tools = listed["result"]["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tool| {
                Some(ToolDef {
                    name: tool["name"].as_str()?.to_string(),
                    description: tool["description"].as_str().unwrap_or_default().to_string(),
                    schema: match &tool["inputSchema"] {
                        schema @ Value::Object(_) => schema.clone(),
                        _ => json!({ "type": "object", "properties": {} }),
                    },
                    deferred: false,
                })
            })
            .collect();
        Ok(client)
    }

    pub fn offers(&self, tool: &str) -> bool {
        self.tools.iter().any(|offered| offered.name == tool)
    }

    async fn write(&mut self, message: Value) -> Result<()> {
        let line = format!("{message}\n");
        self.stdin
            .write_all(line.as_bytes())
            .await
            .with_context(|| format!("the {} tool server is no longer running", self.name))?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.write(json!({ "jsonrpc": "2.0", "method": method, "params": params })).await
    }

    /// Send a request; the answer arrives on what is returned.
    async fn request(&mut self, method: &str, params: Value) -> Result<oneshot::Receiver<Value>> {
        self.next_id += 1;
        let id = self.next_id;
        let (tx, rx) = oneshot::channel();
        lock(&self.waiting).insert(id, tx);
        if let Err(err) =
            self.write(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await
        {
            lock(&self.waiting).remove(&id);
            return Err(err);
        }
        Ok(rx)
    }

    /// Use one of the server's tools. There is no time limit (a sub-agent
    /// may work for a long while), but the user can stop it: the server is
    /// then told the call is off.
    pub async fn call(&mut self, tool: &str, input: &Value, cancel: &Cancel) -> Outcome {
        let answer = match self.request("tools/call", json!({ "name": tool, "arguments": input })).await {
            Ok(answer) => answer,
            Err(err) => return Outcome::error(format!("{err:#}")),
        };
        let id = self.next_id;
        let answer = tokio::select! {
            answer = answer => answer,
            _ = cancel.cancelled() => {
                lock(&self.waiting).remove(&id);
                let _ = self.notify("notifications/cancelled", json!({ "requestId": id, "reason": "stopped by the user" })).await;
                return Outcome::error("Stopped by the user.");
            }
        };
        let Ok(answer) = answer else {
            return Outcome::error(format!("The {} tool server stopped before it answered.", self.name));
        };
        if let Some(error) = answer.get("error").filter(|error| !error.is_null()) {
            return Outcome::error(error["message"].as_str().unwrap_or("The tool failed.").to_string());
        }
        let result = &answer["result"];
        let blocks = result["content"].as_array();
        let text: Vec<&str> =
            blocks.into_iter().flatten().filter_map(|block| block["text"].as_str()).collect();
        // Preserve the first inline MCP `image` content block (e.g. a Computer
        // Use screenshot) up to 8 MiB of base64 so vision models see it in one turn.
        const MAX_IMAGE_B64: usize = 8 * 1024 * 1024;
        let image = blocks.into_iter().flatten().find_map(|block| {
            if block["type"].as_str() != Some("image") {
                return None;
            }
            let data = block["data"].as_str()?.trim();
            if data.is_empty() || data.len() > MAX_IMAGE_B64 {
                return None;
            }
            let mime =
                block["mimeType"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("image/png");
            Some(octet_core::proto::ToolImage { mime: mime.to_string(), data: data.to_string() })
        });
        let output = if text.is_empty() && !result["structuredContent"].is_null() {
            result["structuredContent"].to_string()
        } else {
            text.join("\n")
        };
        let output = octet_core::event::cap_text(&output, 30_000);
        Outcome { output, is_error: result["isError"].as_bool().unwrap_or(false), image }
    }

    pub async fn stop(mut self) {
        let pid = self.child.id();
        // Closing its input is how such a server is told to leave.
        drop(self.stdin);
        if tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await.is_err() {
            crate::process::kill_tree(pid, &mut self.child).await;
        }
        drop(self.job.take());
    }
}

fn lock(waiting: &Waiting) -> std::sync::MutexGuard<'_, HashMap<u64, oneshot::Sender<Value>>> {
    waiting.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
