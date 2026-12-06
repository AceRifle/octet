//! Letting a new computer in: with approval on, `octet connect join` waits,
//! showing a code, until a device that may do everything lets it in
//! (`octet connect devices --let-in`) or refuses it.
//!
//! Scratch Octets on this computer (see `common::connect`): S plays the
//! server, P the PC that is in, Q the computer that asks to come in. No
//! internet, no Tailscale, no real key store.

mod common;

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use common::connect::*;
use common::*;
use octet_accounts::secrets;
use octet_connect::{files, link};

/// An `octet` that keeps running while the test goes on; what it prints is
/// gathered as it comes.
struct Running {
    child: Child,
    said: Arc<Mutex<String>>,
}

impl Running {
    fn start(home: &Path, folder: &Path, args: &[&str]) -> Running {
        let mut child = Command::new(octet_binary())
            .args(args)
            .current_dir(folder)
            .env("OCTET_HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("could not run octet");
        let said = Arc::new(Mutex::new(String::new()));
        for mut pipe in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                while let Ok(read) = pipe.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    said.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            });
        }
        Running { child, said }
    }

    fn said(&self) -> String {
        self.said.lock().unwrap().clone()
    }

    /// Until it has said `what`; what it said so far.
    async fn says(&self, what: &str) -> String {
        soon(what, || async { self.said().contains(what) }).await;
        self.said()
    }

    /// Whether it ended well, and everything it said.
    async fn ended(mut self) -> (bool, String) {
        let mut deadline = 0;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            deadline += 1;
            assert!(deadline < 600, "it never ended:\n{}", self.said());
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        // What was printed last is gathered.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        (status.success(), self.said())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The code a waiting `join` printed.
fn code_in(said: &str) -> String {
    let at = said.find("check that it shows this code: ").unwrap_or_else(|| panic!("no code in:\n{said}"));
    said[at + "check that it shows this code: ".len()..].split_whitespace().next().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_computer_waits_until_it_is_let_in() {
    let two = Two::start("connect-approval").await;
    let (s, p) = (&two.s, &two.p);
    let q = Harness::start("connect-approval-q").await;
    let r = Harness::start("connect-approval-r").await;
    let mut cleanup =
        Cleanup { homes: vec![q.paths.root().to_path_buf(), r.paths.root().to_path_buf()], done: false };

    // Off: said so in the status; switched on at the server.
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("New devices are in as soon as they use their pairing link."), "{status}");
    let on = ok(s, &["connect", "approval", "on"]).await;
    assert!(on.contains("New devices now have to be let in after their pairing link"), "{on}");
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("New devices have to be let in after their pairing link."), "{status}");
    // Not from a computer that only joined.
    let (worked, said) = octet(p, &["connect", "approval", "off"]).await;
    assert!(!worked, "{said}");

    // A pairing link made on the PC says where the request will appear.
    let paired = ok(p, &["connect", "pair"]).await;
    assert!(
        paired.contains("let it in with `octet connect devices` on a device that may do everything"),
        "{paired}"
    );
    // Q joins with it, and waits, showing its code.
    let joining = Running::start(
        q.paths.root(),
        &q.project,
        &["connect", "join", &link_in(&paired), "--name", "Laptop"],
    );
    let said = joining.says("check that it shows this code:").await;
    assert!(
        said.contains("Waiting to be let in. On a device that is already in, or at the server, check that it shows this code: "),
        "{said}"
    );
    let code = code_in(&said);
    assert_eq!(code.len(), 9, "{code}");
    // The PC lists it first, with the same code; the status at the server counts it.
    let devices = ok(p, &["connect", "devices"]).await;
    let first = devices.lines().next().unwrap();
    assert!(first.starts_with("Laptop"), "{devices}");
    assert!(first.contains(&format!("waiting to be let in, code {code}, asked just now")), "{devices}");
    assert!(devices.contains("octet connect devices --let-in <name>"), "{devices}");
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("1 device waits to be let in: octet connect devices"), "{status}");
    // Q's own link waits too, and says so (also after Ctrl+C on the join).
    soon("Q's link to wait", || async {
        link::read_status(&q.paths).is_some_and(|status| status.state == "waiting")
    })
    .await;
    let on_q = ok(&q, &["connect", "status"]).await;
    assert!(on_q.contains(&format!("Waiting to be let in (code {code}).")), "{on_q}");
    // Nobody reaches it yet.
    let (reached, said) = octet(p, &["--on", "Laptop", "threads"]).await;
    assert!(!reached, "{said}");

    // Let in from the PC: the join ends saying so, and Q is reached.
    let let_in = ok(p, &["connect", "devices", "--let-in", "Laptop"]).await;
    assert!(let_in.contains("Laptop is in now."), "{let_in}");
    let (worked, said) = joining.ended().await;
    assert!(worked, "{said}");
    assert!(said.contains("\nLaptop is in.\n"), "{said}");
    soon("Q's link", || async { link_up(&q.paths) }).await;
    let none = ok(p, &["--on", "Laptop", "threads"]).await;
    assert!(none.contains("No threads yet"), "{none}");
    let devices = ok(s, &["connect", "devices"]).await;
    assert!(!devices.contains("waiting"), "{devices}");

    // Another, refused at the server: its join ends with the sentence and
    // exit code 1, and it keeps nothing of that Connect.
    let paired = ok(s, &["connect", "pair", "--no-wait"]).await;
    assert!(paired.contains("Let it in with: octet connect devices --let-in <name>"), "{paired}");
    let joining = Running::start(
        r.paths.root(),
        &r.project,
        &["connect", "join", &link_in(&paired), "--name", "Stranger"],
    );
    joining.says("check that it shows this code:").await;
    let refused = ok(s, &["connect", "devices", "--refuse", "Stranger"]).await;
    assert!(refused.contains("Stranger was not let in."), "{refused}");
    let (worked, said) = joining.ended().await;
    assert!(!worked, "{said}");
    assert!(said.contains("This device was not let in."), "{said}");
    assert_eq!(files::read_joined(&r.paths).unwrap(), None);
    assert_eq!(secrets::connect_key(&r.paths, "device"), None);
    let devices = ok(s, &["connect", "devices"]).await;
    assert!(!devices.contains("Stranger"), "{devices}");
    soon("R's link to end", || async { link_gone(&r.paths) }).await;
    assert!(ok(&r, &["connect", "status"]).await.contains("has not joined one"));
    // Letting in or refusing what does not wait says so.
    let (worked, said) = octet(p, &["connect", "devices", "--let-in", "Nobody"]).await;
    assert!(!worked && said.contains("No device is waiting to be let in as Nobody."), "{said}");

    r.finish().await;
    q.finish().await;
    cleanup.done = true;
    two.finish().await;
}
