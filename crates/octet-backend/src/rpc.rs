//! JSON-RPC over a child program's standard input and output, one JSON
//! object per line. Shared by the Codex adapter and the ACP adapter.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

use crate::{collect_stderr_tapped, stderr_text};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// [`REQUEST_TIMEOUT`] as this build counts it. A debug build reads
/// `OCTET_RPC_UNIT_MS`, how long one of its seconds is, so that a test can
/// see which request waits under which limit.
fn request_timeout() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(unit) = std::env::var("OCTET_RPC_UNIT_MS").ok().and_then(|unit| unit.parse::<u64>().ok()) {
        return Duration::from_millis(REQUEST_TIMEOUT.as_secs().saturating_mul(unit));
    }
    REQUEST_TIMEOUT
}

/// The standard code for "this program does not offer that method".
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// Why a request got no result: the program's own error answer (`code` is
/// set), or the program going away or staying silent (`code` is `None`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RpcError {
    pub code: Option<i64>,
    pub message: String,
    /// What else the program said about it.
    pub data: Value,
}

impl RpcError {
    fn transport(message: String) -> Self {
        Self { code: None, message, data: Value::Null }
    }
}

type Outcome = Result<Value, RpcError>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Outcome>>>>;

#[derive(Clone)]
pub(crate) struct Rpc {
    /// The program's input; `None` once given up ([`Rpc::close`]).
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    /// The program's name, for messages.
    name: &'static str,
    /// Whether every message carries `"jsonrpc": "2.0"` (Codex leaves it out).
    tagged: bool,
}

pub(crate) enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// The answer to a request sent with [`Rpc::post`]: it arrives here, in
    /// order with everything the program said before it.
    Response {
        id: u64,
        outcome: Result<Value, RpcError>,
    },
    Closed {
        stderr: String,
    },
}

pub(crate) struct Server {
    pub child: Child,
    pub rpc: Rpc,
    pub incoming: mpsc::UnboundedReceiver<Incoming>,
}

/// Start `cmd` (made by `Program::command`, so its input and output are
/// piped) and read what it says.
pub(crate) fn start(cmd: Command, name: &'static str, tagged: bool) -> Result<Server> {
    start_tapped(cmd, name, tagged, None)
}

/// [`start`], with every line the program prints that is not a message of
/// the protocol (on its standard output, and all of its error output) also
/// handed to `tap`, in memory only.
pub(crate) fn start_tapped(
    mut cmd: Command,
    name: &'static str,
    tagged: bool,
    tap: Option<mpsc::UnboundedSender<String>>,
) -> Result<Server> {
    let mut child = cmd.spawn().with_context(|| format!("could not start {name}"))?;
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let stderr = collect_stderr_tapped(child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?, tap.clone());

    let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
    let (tx, incoming) = mpsc::unbounded_channel();
    let reader_pending = pending.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                if let Some(tap) = &tap {
                    let _ = tap.send(line);
                }
                continue;
            };
            let method = message["method"].as_str().map(str::to_string);
            let id = message.get("id").filter(|id| !id.is_null()).cloned();
            match (method, id) {
                (Some(method), Some(id)) => {
                    let _ = tx.send(Incoming::Request { id, method, params: message["params"].clone() });
                }
                (Some(method), None) => {
                    let _ = tx.send(Incoming::Notification { method, params: message["params"].clone() });
                }
                (None, Some(id)) => {
                    let Some(id) = id.as_u64() else { continue };
                    let outcome = match message.get("error").filter(|e| !e.is_null()) {
                        Some(error) => Err(RpcError {
                            code: error["code"].as_i64(),
                            message: error["message"]
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or(error.to_string()),
                            data: error["data"].clone(),
                        }),
                        None => Ok(message["result"].clone()),
                    };
                    let waiter = reader_pending.lock().unwrap().remove(&id);
                    match waiter {
                        Some(waiter) => {
                            let _ = waiter.send(outcome);
                        }
                        None => {
                            let _ = tx.send(Incoming::Response { id, outcome });
                        }
                    }
                }
                (None, None) => {}
            }
        }
        reader_pending.lock().unwrap().clear();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = tx.send(Incoming::Closed { stderr: stderr_text(&stderr) });
    });

    let rpc = Rpc {
        stdin: Arc::new(tokio::sync::Mutex::new(Some(stdin))),
        pending,
        next_id: Arc::new(AtomicU64::new(1)),
        name,
        tagged,
    };
    Ok(Server { child, rpc, incoming })
}

impl Rpc {
    async fn write(&self, mut value: Value) -> Result<()> {
        if self.tagged {
            value["jsonrpc"] = json!("2.0");
        }
        let mut line = serde_json::to_vec(&value)?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        let stdin = stdin.as_mut().ok_or_else(|| anyhow!("{} is no longer running", self.name))?;
        stdin.write_all(&line).await.with_context(|| format!("{} is no longer running", self.name))?;
        stdin.flush().await?;
        Ok(())
    }

    fn message(id: u64, method: &str, params: Value) -> Value {
        let mut message = json!({ "id": id, "method": method });
        if !params.is_null() {
            message["params"] = params;
        }
        message
    }

    /// Ask and wait for the answer, keeping the program's error as it gave it.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.call_for(method, params, request_timeout()).await
    }

    /// [`call`](Self::call), giving up after `limit` instead of the usual minute.
    pub async fn call_for(&self, method: &str, params: Value, limit: Duration) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        if let Err(err) = self.write(Self::message(id, method, params)).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(RpcError::transport(format!("{err:#}")));
        }
        match tokio::time::timeout(limit, rx).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => {
                Err(RpcError::transport(format!("{} closed before answering `{method}`", self.name)))
            }
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(RpcError::transport(format!("{} did not answer `{method}` in time", self.name)))
            }
        }
    }

    /// Ask and wait for the answer.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.call(method, params).await.map_err(|err| anyhow!("{}", err.message))
    }

    /// An id for a request sent with [`Rpc::post`].
    pub fn reserve(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Ask without waiting: the answer comes as [`Incoming::Response`] with
    /// this id (from [`Rpc::reserve`]), however long it takes.
    pub async fn post(&self, id: u64, method: &str, params: Value) -> Result<()> {
        self.write(Self::message(id, method, params)).await
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut message = json!({ "method": method });
        if !params.is_null() {
            message["params"] = params;
        }
        self.write(message).await
    }

    pub async fn respond(&self, id: &Value, result: Value) -> Result<()> {
        self.write(json!({ "id": id, "result": result })).await
    }

    /// Answer a request with "method not found".
    pub async fn respond_error(&self, id: &Value, message: &str) -> Result<()> {
        self.write(json!({ "id": id, "error": { "code": METHOD_NOT_FOUND, "message": message } })).await
    }

    /// End the program's input: the handle is given up, so that the program
    /// sees its input end (`shutdown` of it only flushes on Windows: the
    /// program would run on until killed). Anything sent after this fails.
    pub async fn close(&self) {
        drop(self.stdin.lock().await.take());
    }
}
