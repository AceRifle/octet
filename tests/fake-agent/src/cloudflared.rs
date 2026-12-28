//! A stand-in for Cloudflare's `cloudflared`, for the tests of `octet
//! connect publish` (and the lead's trial at a terminal).
//!
//! It is this when the environment names a folder for it
//! (`OCTET_FAKE_CLOUDFLARED`) and its first word is `tunnel`. Every call is
//! written down, one JSON object per line, in `calls.jsonl` in that folder:
//! `args`, `pid`, `home` and `userprofile` (the variables it was given),
//! `tunnel_vars` (the names of every `TUNNEL_…` variable it saw) and
//! `refused` (why it refused, when it did).
//!
//! **It refuses** (exit 97, the reason on its error output and in
//! `calls.jsonl`) unless it was started the way Octet must start the real
//! one: no variable starting `TUNNEL_`, no `NO_AUTOUPDATE`, no `HOMEDRIVE`
//! or `HOMEPATH`; `HOME` (and on Windows `USERPROFILE`) the folder `home`
//! beside the `--config` file; `--config` naming a file that exists;
//! `--origincert` naming `<that home>/.cloudflared/cert.pem`; `run` with
//! `--no-autoupdate`; nothing on its input (it ends at once).
//!
//! What it does is decided by files in its folder:
//!
//! | File                 | What it does                                       |
//! |----------------------|----------------------------------------------------|
//! | `authorised`         | `login` goes through (until then it waits, as the  |
//! |                      | real one does while nobody signs in)               |
//! | `login-fails`        | `login` fails (exit 1) after printing the address  |
//! | `name-taken`         | `create` fails: the name is taken                  |
//! | `create-fails`       | `create` fails: no certificate (said as JSON)      |
//! | `dns-exists`         | `route dns` fails: a record of that name exists    |
//! |                      | (`--overwrite-dns` gets past it)                   |
//! | `run-never-connects` | `run`'s `/ready` answers 503 (read at each ask)    |
//! | `run-dies`           | `run` ends (exit 1) after this many seconds        |
//! | `edge-port`          | `run` plays Cloudflare's edge on this port of      |
//! |                      | 127.0.0.1: each connection is passed on to the     |
//! |                      | config file's ingress service                      |
//! | `edge-ip`            | the `CF-Connecting-IP` the edge adds (without it:  |
//! |                      | 203.0.113.7)                                       |
//! | `edge-status`        | the edge answers every request with this HTTP      |
//! |                      | status (`530`, `403`, …) in place of passing it on |
//! | `edge-to`            | the edge passes connections on to this port of     |
//! |                      | 127.0.0.1 in place of the ingress service          |
//! | `edge-garbage`       | the edge answers with something that is not HTTP   |
//!
//! It writes down what it made: `routes.jsonl` (one `{tunnel, name,
//! overwrite}` per route), `tunnels/<id>` for each tunnel made, and
//! `deleted.jsonl` (the ids deleted). While it runs it holds a lock on
//! `alive/<pid>`: whether that lock is free says whether the program of a
//! call has ended (its pid alone may name another program by then).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// What the fake certificate holds: a test looks for it in output and logs.
pub const API_TOKEN: &str = "fake-cloudflare-api-token-7c1d";
/// What the fake credentials file holds.
pub const TUNNEL_SECRET: &str = "fake-tunnel-secret-9b2e";
/// What the fake `create -o json` says (the real one may carry a token).
pub const TUNNEL_TOKEN: &str = "fake-tunnel-token-5a8f";

/// The folder of the test, when this call is one for `cloudflared`.
pub fn folder(args: &[String]) -> Option<PathBuf> {
    let folder = std::env::var_os("OCTET_FAKE_CLOUDFLARED").filter(|value| !value.is_empty())?;
    (args.first().map(String::as_str) == Some("tunnel")).then(|| PathBuf::from(folder))
}

/// The value after `flag` (`--flag value` or `--flag=value`).
fn flag(args: &[String], name: &str) -> Option<String> {
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == name {
            return words.next().cloned();
        }
        if let Some(value) = word.strip_prefix(&format!("{name}=")) {
            return Some(value.to_string());
        }
    }
    None
}

/// The words that are not flags or their values, after `tunnel`.
fn words(args: &[String]) -> Vec<String> {
    const WITH_VALUE: [&str; 8] = [
        "--config",
        "--origincert",
        "--metrics",
        "--loglevel",
        "--protocol",
        "--credentials-file",
        "-o",
        "--output",
    ];
    let mut out = Vec::new();
    let mut words = args.iter().skip(1);
    while let Some(word) = words.next() {
        if WITH_VALUE.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with('-') {
            out.push(word.clone());
        }
    }
    out
}

fn same(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// Why this call is not one Octet should make, if it is not.
fn refusal(args: &[String]) -> Option<String> {
    let tunnel_vars: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|n| n.starts_with("TUNNEL_"))
        .collect();
    if !tunnel_vars.is_empty() {
        return Some(format!("it was given TUNNEL_ variables: {}", tunnel_vars.join(", ")));
    }
    for name in ["NO_AUTOUPDATE", "HOMEDRIVE", "HOMEPATH"] {
        if std::env::var_os(name).is_some() {
            return Some(format!("it was given {name}"));
        }
    }
    let Some(config) = flag(args, "--config") else { return Some("there is no --config".into()) };
    let config = PathBuf::from(config);
    if !config.is_file() {
        return Some(format!("--config names no file: {}", config.display()));
    }
    let home = config.parent().map(|dir| dir.join("home")).unwrap_or_default();
    match std::env::var_os("HOME") {
        Some(given) if same(Path::new(&given), &home) => {}
        Some(given) => return Some(format!("HOME is not Octet's: {}", Path::new(&given).display())),
        None => return Some("there is no HOME".into()),
    }
    if cfg!(windows) {
        match std::env::var_os("USERPROFILE") {
            Some(given) if same(Path::new(&given), &home) => {}
            _ => return Some("USERPROFILE is not Octet's".into()),
        }
    }
    let Some(cert) = flag(args, "--origincert") else { return Some("there is no --origincert".into()) };
    let wanted = home.join(".cloudflared").join("cert.pem");
    if Path::new(&cert) != wanted && !same(Path::new(&cert), &wanted) {
        return Some(format!("--origincert is not Octet's place: {cert}"));
    }
    if words(args).first().map(String::as_str) == Some("run") && !args.iter().any(|a| a == "--no-autoupdate")
    {
        return Some("run without --no-autoupdate".into());
    }
    if !input_closed() {
        return Some("its input is not closed".into());
    }
    None
}

/// Whether nothing can come in on the input: it ends at once.
fn input_closed() -> bool {
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        let _ = tell.send(matches!(std::io::stdin().read(&mut byte), Ok(0)));
    });
    told.recv_timeout(Duration::from_millis(500)).unwrap_or(false)
}

pub fn run(folder: &Path, args: &[String]) -> i32 {
    let _ = std::fs::create_dir_all(folder);
    // Before the call is written down: whoever reads its pid there can ask
    // the lock whether this very program still runs.
    hold_alive(folder);
    let refused = refusal(args);
    let tunnel_vars: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|n| n.starts_with("TUNNEL_"))
        .collect();
    let call = json!({
        "args": args,
        "pid": std::process::id(),
        "home": std::env::var("HOME").ok(),
        "userprofile": std::env::var("USERPROFILE").ok(),
        "tunnel_vars": tunnel_vars,
        "refused": refused,
    });
    append(&folder.join("calls.jsonl"), &call);
    if let Some(why) = refused {
        eprintln!("octet-fake-cloudflared refuses: {why}");
        return 97;
    }
    let config = PathBuf::from(flag(args, "--config").unwrap_or_default());
    let cert = PathBuf::from(flag(args, "--origincert").unwrap_or_default());
    let words = words(args);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["login"] => login(folder, &cert),
        ["create", name] => create(folder, args, &cert, name),
        ["route", "dns", tunnel, name] => route(folder, args, &cert, tunnel, name),
        ["cleanup", _] => 0,
        ["delete", id] => delete(folder, args, &cert, id),
        ["run", id] => serve(folder, args, &config, id),
        _ => {
            eprintln!("octet-fake-cloudflared does not know {words:?}");
            2
        }
    }
}

/// A lock on `alive/<pid>` in the folder, held until this program ends
/// however it ends (the system lets go of it then, also when it is killed).
/// A test asks that lock whether a call's program still runs, never the
/// pid alone: Windows hands an ended program's pid to the next program
/// started, at once, and the pid would then name another program.
fn hold_alive(folder: &Path) {
    static HELD: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
    let dir = folder.join("alive");
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(std::process::id().to_string()));
    if let Ok(file) = file {
        if file.try_lock().is_ok() {
            let _ = HELD.set(file);
        }
    }
}

fn append(file: &Path, line: &Value) {
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = out.write_all(format!("{line}\n").as_bytes());
    }
}

fn info(line: &str) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    eprintln!("{now} INF {line}");
}

fn needs_cert(cert: &Path) -> bool {
    if std::fs::metadata(cert).map(|meta| meta.len() > 0).unwrap_or(false) {
        return true;
    }
    eprintln!(
        "Cannot determine default origin certificate path. No file cert.pem in [~/.cloudflared ~/.cloudflare-warp \
         ~/cloudflare-warp /etc/cloudflared /usr/local/etc/cloudflared]. You need to specify the origin certificate \
         path by specifying the origincert option in the configuration file, or set TUNNEL_ORIGIN_CERT environment \
         variable originCertPath="
    );
    false
}

fn login(folder: &Path, cert: &Path) -> i32 {
    if std::fs::metadata(cert).map(|meta| meta.len() > 0).unwrap_or(false) {
        eprintln!(
            "You have an existing certificate at {} which login would overwrite.\nIf this is intentional, please \
             move or delete that file then run this command again.",
            cert.display()
        );
        return 0;
    }
    let url = format!(
        "https://dash.cloudflare.com/argotunnel?aud=&callback=https%3A%2F%2Flogin.cloudflareaccess.org%2Ffake{}",
        std::process::id()
    );
    eprintln!(
        "Please open the following URL and log in with your Cloudflare account:\n\n{url}\n\nLeave cloudflared \
         running to download the cert automatically."
    );
    let _ = std::io::stderr().flush();
    loop {
        if folder.join("login-fails").exists() {
            eprintln!(
                "Failed to write the certificate.\n\nYour browser will download the certificate instead."
            );
            return 1;
        }
        if folder.join("authorised").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(dir) = cert.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = format!(
        "-----BEGIN ARGO TUNNEL TOKEN-----\n{}\n-----END ARGO TUNNEL TOKEN-----\n",
        json!({"zoneID": "fake-zone", "accountID": "fake-account", "apiToken": API_TOKEN})
    );
    if std::fs::write(cert, body).is_err() {
        eprintln!("Failed to write the certificate.");
        return 1;
    }
    eprintln!(
        "You have successfully logged in.\nIf you wish to copy your credentials to a server, they have been saved \
         to:\n{}",
        cert.display()
    );
    0
}

fn new_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let hex = format!("{:032x}", nanos ^ ((std::process::id() as u128) << 64));
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// How the real program says an error of `create -o json` (seen with
/// 2026.10.7): a JSON object on one line, with `level`, `message`, more
/// fields and `time`; then the error once more as a plain line.
fn json_error(message: &str, more: serde_json::Value, plain: &str) {
    let mut line = json!({"level": "error", "message": message});
    if let (Some(line), Some(more)) = (line.as_object_mut(), more.as_object()) {
        line.extend(more.clone());
        line.insert("time".into(), json!("2026-11-24T07:11:52Z"));
    }
    eprintln!("{line}");
    eprintln!("{plain}");
}

fn create(folder: &Path, args: &[String], cert: &Path, name: &str) -> i32 {
    if flag(args, "-o").or_else(|| flag(args, "--output")).as_deref() != Some("json") {
        eprintln!("octet-fake-cloudflared: Octet asks for -o json");
        return 2;
    }
    let shown = cert.display();
    if !std::fs::metadata(cert).map(|meta| meta.len() > 0).unwrap_or(false)
        || folder.join("create-fails").exists()
    {
        json_error(
            &format!(
                "Cannot find a valid certificate for your origin at the path:\n\n    {shown}\n\nIf the path above is \
                 wrong, specify the path with the -origincert option.\nIf you don't have a certificate signed by \
                 Cloudflare, run the command:\n\n\tcloudflared login\n"
            ),
            json!({"originCertPath": shown.to_string()}),
            &format!(
                "failed to create tunnel: couldn't create client to talk to Cloudflare Tunnel backend: Error \
                 locating origin cert: cannot find a valid certificate at the path {shown}"
            ),
        );
        return 1;
    }
    if folder.join("name-taken").exists() {
        json_error(
            "Create Tunnel API call failed: tunnel with name already exists",
            json!({"tunnelName": name}),
            "failed to create tunnel: Create Tunnel API call failed: tunnel with name already exists",
        );
        return 1;
    }
    let Some(credentials) = flag(args, "--credentials-file") else {
        eprintln!("octet-fake-cloudflared: Octet names --credentials-file");
        return 2;
    };
    let id = new_id();
    let file =
        json!({"AccountTag": "fake-account", "TunnelSecret": TUNNEL_SECRET, "TunnelID": id, "Endpoint": ""});
    if std::fs::write(&credentials, file.to_string()).is_err() {
        eprintln!("failed to write the tunnel credentials file");
        return 1;
    }
    let _ = std::fs::create_dir_all(folder.join("tunnels"));
    let _ = std::fs::write(folder.join("tunnels").join(&id), name);
    let out = json!({
        "id": id,
        "name": name,
        "created_at": "2026-11-24T10:00:00Z",
        "deleted_at": "0001-01-01T00:00:00Z",
        "connections": [],
        "token": TUNNEL_TOKEN,
    });
    println!("{out:#}");
    0
}

fn route(folder: &Path, args: &[String], cert: &Path, tunnel: &str, name: &str) -> i32 {
    if !needs_cert(cert) {
        return 1;
    }
    let overwrite = args.iter().any(|a| a == "--overwrite-dns" || a == "-f");
    if folder.join("dns-exists").exists() && !overwrite {
        eprintln!(
            "Failed to add route: code: 1003, reason: Failed to create record {name} with err An A, AAAA, or CNAME \
             record with that host already exists. For more details, refer to \
             <https://developers.cloudflare.com/dns/manage-dns-records/troubleshooting/records-with-same-name/>."
        );
        return 1;
    }
    append(&folder.join("routes.jsonl"), &json!({"tunnel": tunnel, "name": name, "overwrite": overwrite}));
    info(&format!("Added CNAME {name} which will route to this tunnel tunnelID={tunnel}"));
    0
}

fn delete(folder: &Path, args: &[String], cert: &Path, id: &str) -> i32 {
    if !needs_cert(cert) {
        return 1;
    }
    if let Some(credentials) = flag(args, "--credentials-file") {
        let _ = std::fs::remove_file(credentials);
    }
    let _ = std::fs::remove_file(folder.join("tunnels").join(id));
    append(&folder.join("deleted.jsonl"), &json!(id));
    info(&format!("Deleted tunnel {id}"));
    0
}

/// The port of the ingress service in the config file (the first
/// `service: http://127.0.0.1:<port>`).
fn ingress_port(config: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(config).ok()?;
    text.lines().find_map(|line| {
        let rest = line.trim().trim_start_matches("- ").trim().strip_prefix("service:")?.trim();
        let rest = rest.trim_matches('"').strip_prefix("http://127.0.0.1:")?;
        rest.trim_end_matches('/').parse().ok()
    })
}

fn cue(folder: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(folder.join(name)).ok().map(|text| text.trim().to_string())
}

fn serve(folder: &Path, args: &[String], config: &Path, id: &str) -> i32 {
    let text = std::fs::read_to_string(config).unwrap_or_default();
    if !text.contains(&format!("tunnel: {id}")) || !text.contains("credentials-file:") {
        eprintln!("octet-fake-cloudflared: the config file does not name tunnel {id} and its credentials");
        return 1;
    }
    let Some(metrics) = flag(args, "--metrics") else {
        eprintln!("octet-fake-cloudflared: Octet names --metrics");
        return 2;
    };
    let Ok(listener) = TcpListener::bind(&metrics) else {
        eprintln!("failed to bind the metrics server on {metrics}");
        return 1;
    };
    info(&format!("Starting metrics server on {metrics}/metrics"));
    let ready_folder = folder.to_path_buf();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let folder = ready_folder.clone();
            std::thread::spawn(move || ready(stream, &folder));
        }
    });
    if let Some(port) = cue(folder, "edge-port").and_then(|port| port.parse::<u16>().ok()) {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(edge) => {
                let folder = folder.to_path_buf();
                let config = config.to_path_buf();
                std::thread::spawn(move || {
                    for stream in edge.incoming().flatten() {
                        let (folder, config) = (folder.clone(), config.clone());
                        std::thread::spawn(move || {
                            let _ = pass_on(stream, &folder, &config);
                        });
                    }
                });
            }
            Err(err) => eprintln!("octet-fake-cloudflared: the edge cannot listen on {port}: {err}"),
        }
    }
    if cue(folder, "run-never-connects").is_none() {
        for index in 0..4 {
            info(&format!("Registered tunnel connection connIndex={index} event=0 ip=198.41.200.13 location=fake protocol=quic"));
        }
    }
    let dies = cue(folder, "run-dies").and_then(|secs| secs.parse::<f64>().ok());
    let started = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        if let Some(secs) = dies {
            if started.elapsed().as_secs_f64() >= secs {
                eprintln!("{} ERR the fake tunnel ends, as asked", 0);
                return 1;
            }
        }
    }
}

fn ready(stream: TcpStream, folder: &Path) {
    // Through the stream itself, never a `try_clone` of it: on Windows that
    // copy is a handle a program started meanwhile would inherit.
    let mut reader = BufReader::new(&stream);
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let mut stream = &stream;
    let (status, body) = if !first.starts_with("GET /ready ") {
        ("404 Not Found", "404 page not found".to_string())
    } else if folder.join("run-never-connects").exists() {
        (
            "503 Service Unavailable",
            json!({"status": 503, "readyConnections": 0, "connectorId": "fake"}).to_string(),
        )
    } else {
        ("200 OK", json!({"status": 200, "readyConnections": 4, "connectorId": "fake"}).to_string())
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Cloudflare's edge: the request's head with `CF-Connecting-IP` set, then
/// both ways as they come.
fn pass_on(mut client: TcpStream, folder: &Path, config: &Path) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
        if head.len() > 64 * 1024 {
            return Ok(());
        }
    }
    if cue(folder, "edge-garbage").is_some() {
        client.write_all(b"SSH-2.0-OpenSSH_9.9\r\n\r\n")?;
        return Ok(());
    }
    if let Some(status) = cue(folder, "edge-status") {
        let body = format!("error code: {status}");
        write!(
            client,
            "HTTP/1.1 {status} Fake\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        return Ok(());
    }
    let port =
        cue(folder, "edge-to").and_then(|port| port.parse::<u16>().ok()).or_else(|| ingress_port(config));
    let Some(port) = port else {
        write!(client, "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
        return Ok(());
    };
    let Ok(mut origin) = TcpStream::connect(("127.0.0.1", port)) else {
        write!(client, "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
        return Ok(());
    };
    let ip = cue(folder, "edge-ip").unwrap_or_else(|| "203.0.113.7".to_string());
    let text = String::from_utf8_lossy(&head).to_string();
    let mut lines = text.split("\r\n");
    let mut out = String::new();
    out.push_str(lines.next().unwrap_or(""));
    out.push_str("\r\n");
    for line in lines.filter(|line| !line.is_empty()) {
        if line.to_ascii_lowercase().starts_with("cf-connecting-ip:") {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(&format!("CF-Connecting-IP: {ip}\r\n\r\n"));
    origin.write_all(out.as_bytes())?;
    // Both ways at once, each on a thread, through the same two streams
    // (never a `try_clone`, which on Windows a program started meanwhile
    // would inherit).
    let (client, origin) = (std::sync::Arc::new(client), std::sync::Arc::new(origin));
    let (from_client, to_origin) = (client.clone(), origin.clone());
    let up = std::thread::spawn(move || {
        let _ = std::io::copy(&mut &*from_client, &mut &*to_origin);
        let _ = to_origin.shutdown(std::net::Shutdown::Write);
    });
    let _ = std::io::copy(&mut &*origin, &mut &*client);
    let _ = client.shutdown(std::net::Shutdown::Both);
    let _ = up.join();
    Ok(())
}
