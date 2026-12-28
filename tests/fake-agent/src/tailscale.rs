//! A stand-in for the `tailscale` program, for the tests of
//! `octet connect setup` and `octet connect remove`.
//!
//! It is this when the environment names a folder for it
//! (`OCTET_FAKE_TAILSCALE`) and its first word is one of Tailscale's. Every
//! call is written down, one JSON list of its words per line, in
//! `calls.jsonl` in that folder. What it answers is decided by files there:
//!
//! | File          | What it does                                            |
//! |---------------|---------------------------------------------------------|
//! | `status.json` | the answer to `status --json` (without it: connected,   |
//! |               | as `server.tail1234.ts.net`, with HTTPS certificates)   |
//! | `serve.json`  | what is served: the answer to `serve status --json`     |
//! |               | (without it: `{}`). `serve --bg --https=<port> <target>`|
//! |               | and `serve --https=<port> off` change it, as the real   |
//! |               | program changes what it serves.                         |
//! | `serve-fails` | `serve --bg …` fails: the file's text goes to its error |
//! |               | output, and nothing is served                           |
//! | `serve-hangs` | `serve --bg …` prints the file's text and never ends    |
//!
//! Anything else it is asked (`funnel`, say) is written down too, and
//! refused.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The words of Tailscale's this stand-in can be started with.
const WORDS: [&str; 5] = ["status", "serve", "funnel", "up", "set"];
const NAME: &str = "server.tail1234.ts.net";

/// The folder of the test, when this call is one for Tailscale's program.
pub fn folder(args: &[String]) -> Option<PathBuf> {
    let folder = std::env::var_os("OCTET_FAKE_TAILSCALE").filter(|value| !value.is_empty())?;
    args.first().is_some_and(|word| WORDS.contains(&word.as_str())).then(|| PathBuf::from(folder))
}

fn read(file: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

pub fn run(folder: &Path, args: &[String]) -> i32 {
    let _ = std::fs::create_dir_all(folder);
    if let Ok(mut calls) =
        std::fs::OpenOptions::new().create(true).append(true).open(folder.join("calls.jsonl"))
    {
        let _ = calls.write_all(format!("{}\n", json!(args)).as_bytes());
    }
    let status = read(&folder.join("status.json")).unwrap_or_else(|| {
        json!({
            "Version": "1.104.7",
            "BackendState": "Running",
            "Self": {"HostName": "server", "DNSName": format!("{NAME}.")},
            "MagicDNSSuffix": "tail1234.ts.net",
            "CertDomains": [NAME],
        })
    });
    let serve_file = folder.join("serve.json");
    let mut served = read(&serve_file).unwrap_or_else(|| json!({}));
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let port_of = |word: &str| word.strip_prefix("--https=").map(str::to_string);
    match words.as_slice() {
        ["status", "--json"] => {
            println!("{status:#}");
            0
        }
        ["serve", "status", "--json"] => {
            println!("{served:#}");
            0
        }
        ["serve", "--bg", port, target] if port_of(port).is_some() => {
            if let Ok(text) = std::fs::read_to_string(folder.join("serve-fails")) {
                eprint!("{text}");
                return 1;
            }
            if let Ok(text) = std::fs::read_to_string(folder.join("serve-hangs")) {
                print!("{text}");
                let _ = std::io::stdout().flush();
                std::thread::sleep(std::time::Duration::from_secs(600));
                return 1;
            }
            let port = port_of(port).unwrap_or_default();
            let name = status["Self"]["DNSName"].as_str().unwrap_or(NAME).trim_end_matches('.').to_string();
            served["TCP"][&port] = json!({"HTTPS": true});
            served["Web"][format!("{name}:{port}")] = json!({"Handlers": {"/": {"Proxy": target}}});
            let _ = std::fs::write(&serve_file, format!("{served:#}"));
            println!("Available within your tailnet:\n\nhttps://{name}:{port}/\n|-- proxy {target}\n");
            println!("Serve started and running in the background.");
            0
        }
        ["serve", port, "off"] if port_of(port).is_some() => {
            let port = port_of(port).unwrap_or_default();
            if let Some(ports) = served["TCP"].as_object_mut() {
                ports.remove(&port);
            }
            if let Some(sites) = served["Web"].as_object_mut() {
                sites.retain(|key, _| !key.ends_with(&format!(":{port}")));
            }
            for part in ["TCP", "Web"] {
                if served[part].as_object().is_some_and(|entries| entries.is_empty()) {
                    served.as_object_mut().map(|whole| whole.remove(part));
                }
            }
            let _ = std::fs::write(&serve_file, format!("{served:#}"));
            0
        }
        _ => {
            eprintln!("octet-fake-agent (as tailscale): not something a test expects: {args:?}");
            2
        }
    }
}
