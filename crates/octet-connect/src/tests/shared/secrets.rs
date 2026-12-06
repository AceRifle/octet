//! T5 at the link and the hub: an apply that is held to what it replaces
//! (`was`), and the network key handed between the machines (grants), with
//! stand-in engines whose "sealing" is the key's id in front of the content
//! (the real sealing is checked in `octet-accounts` and end to end in
//! `octet-cli`'s tests).

use octet_core::shared::NetworkKey;

use super::*;
use crate::grants;
use crate::wire::{Answer, Ask, Grant, KeyMachine};

// ───────────────────────── a change in the instant between ─────────────────────────

/// The link looks, the person changes the item, the engine is asked to
/// take Connect's version: the engine finds that the item is no longer
/// what the link saw, takes nothing, and says so. The link then goes the
/// way of "both changed": both versions exist, one the item and one kept
/// in Connect, and nothing was marked as failed.
#[tokio::test]
async fn a_change_made_while_another_came_in_is_kept_beside_never_lost() {
    let server = Server::start("secrets-was").await;
    let a = Machine::on(&server, "A").await;
    let b = Machine::on(&server, "B").await;
    a.write("skill", "review", "the first version");
    settle(&server, &[&a, &b]).await;

    // B's person changes it just as A's change is being taken in there.
    b.fake.has().sneak.insert(key("skill", "review"), json!("B's own version"));
    a.write("skill", "review", "A's new version");
    until("B was asked to take A's change", || b.applied("skill", "review") >= 2).await;
    settle(&server, &[&a, &b]).await;

    let now = a.text("skill", "review").unwrap();
    assert_eq!(b.text("skill", "review").as_deref(), Some(now.as_str()));
    let kept: Vec<String> = overview(&server)
        .await
        .kept
        .into_iter()
        .filter(|kept| kept.kind == "skill" && kept.name == "review")
        .map(|kept| kept.hash)
        .collect();
    let mut both = vec![hash_of(&now)];
    both.extend(kept);
    both.sort();
    let mut wanted = vec![hash_of("A's new version"), hash_of("B's own version")];
    wanted.sort();
    assert_eq!(both, wanted, "one is the item, the other is kept in Connect");
    assert!(b.status().unwrap().failed.is_empty(), "changed here is no failure");
    a.end().await;
    b.end().await;
    server.end().await;
}

// ───────────────────────── the network key ─────────────────────────

/// The computer Connect runs on, as a machine of the person's.
async fn own_member(server: &Server, name: &str) -> Member {
    let key = PrivateKey::new();
    let question = Question::AddMachine { name: name.into(), public_key: key.public() };
    let Reply::Added { device } = server.ask(question).await.unwrap() else { panic!() };
    let joined = Joined {
        address: server.address(),
        hub_key: server.key.public(),
        device,
        name: name.into(),
        machine: true,
    };
    Member { joined, key }
}

impl Machine {
    /// This machine hands the network key on, with a key store of its own
    /// that its stand-in engine reads too.
    fn keyed(mut self) -> Machine {
        let keeper = Arc::new(MemKeeper::default());
        self.fake.has().keeper = Some(keeper.clone());
        self.secrets = Some(carry::Secrets { device: self.member.key.clone(), keeper });
        self
    }

    fn keeper(&self) -> Arc<MemKeeper> {
        self.fake.has().keeper.clone().expect("a machine with a key store")
    }

    fn network_key(&self) -> Option<NetworkKey> {
        self.keeper().key()
    }

    fn secrets_said(&self) -> Option<String> {
        self.status().and_then(|status| status.secrets)
    }
}

fn grants_file(server: &Server) -> crate::grants::Grants {
    crate::grants::read(&grants::grants_file(&server.paths)).unwrap()
}

/// Everything under the hub's folder, as text.
fn everything_under(dir: &std::path::Path) -> String {
    let mut all = String::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return all };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            all.push_str(&everything_under(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            all.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    all
}

fn hex(key: &NetworkKey) -> String {
    key.bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The hub's head of an item, once it is there with a hash that begins so.
async fn head_sealed_with(server: &Server, kind: &str, name: &str, id: &str) -> SharedHead {
    for _ in 0..1000 {
        if let Some(head) =
            head(server, kind, name).await.filter(|head| head.hash.starts_with(&format!("{id}:")))
        {
            return head;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{kind}/{name} never came sealed with {id}: {:?}", head(server, kind, name).await);
}

#[tokio::test]
async fn the_key_is_made_where_connect_runs_and_reaches_every_machine_that_may_have_it() {
    let server = Server::start("secrets-grants").await;
    let mut home = Machine::with(own_member(&server, "Home").await, "grants-home").keyed();
    home.start();
    until("Home made the key", || home.network_key().is_some()).await;
    let key = home.network_key().unwrap();
    until("Connect knows it", || grants_file(&server).current.as_deref() == Some(key.id.as_str())).await;
    until("Home says it has it", || home.secrets_said().as_deref() == Some(carry::HAS_KEY)).await;

    // A machine that was joined, and one that joins later: both get it.
    let mut pc = Machine::new(&server, "PC").await.keyed();
    pc.start();
    until("PC got the key", || pc.network_key().as_ref() == Some(&key)).await;
    let mut later = Machine::new(&server, "Later").await.keyed();
    later.start();
    until("the later one got the key", || later.network_key().as_ref() == Some(&key)).await;

    // A window-only device and one that may only look get none.
    let window = server.device("Phone", false, false).await;
    let looker = server.device("Looker", true, true).await;
    let mut looking = Machine::with(looker, "grants-looker").keyed();
    looking.start();
    let mut window_session = window.session(Kind::Window).await;
    assert!(window_session.shared().is_none(), "a window has no side for the shared set");
    a_while().await;
    assert_eq!(looking.network_key(), None);
    assert_eq!(looking.secrets_said(), None, "it does not take part");
    let held: BTreeSet<String> = grants_file(&server).grants.into_iter().map(|held| held.device).collect();
    let wanted: BTreeSet<String> = [home.id(), pc.id(), later.id()].into_iter().map(str::to_string).collect();
    assert_eq!(held, wanted, "a grant for each machine that may do everything, none else");
    // The window may not even ask which machines there are.
    let refused = window_session.ask(Ask::Keys).await.unwrap_err().to_string();
    assert!(refused.contains("runs threads"), "{refused}");
    let refused = Session::start(looking.member.options(Kind::Window)).unwrap();
    soon(refused.up()).await.unwrap();
    assert!(refused.ask(Ask::Keys).await.is_err());

    // A grant opens with its own machine's key only: PC cannot open the
    // one that was sealed to Home.
    let grants = grants_file(&server);
    let homes = grants.of(home.id()).unwrap();
    assert_eq!(grants::open(&pc.member.key, &homes.sealed, &key.id), None);
    assert_eq!(grants::open(&home.member.key, &homes.sealed, &key.id), Some(key.clone()));
    // And nothing the hub keeps holds the key.
    let all = everything_under(&server.paths.connect_dir());
    assert!(all.contains(&key.id), "the id is there");
    assert!(!all.contains(&hex(&key)) && !all.contains(&key.to_text()), "the key is not");

    // A machine cannot give a grant over another's, nor for a key that is
    // not Connect's. (PC's link is stopped: one machine connection each.)
    pc.stop().await;
    let hand = Hand::start(&pc.member).await;
    let theirs = grants.of(later.id()).unwrap().sealed.clone();
    let forged = grants::grant(
        &key,
        &KeyMachine {
            device: later.id().into(),
            name: "x".into(),
            public_key: pc.member.key.public(),
            granted: false,
        },
    )
    .unwrap();
    assert!(hand.line.send(&Up::Grants { key: key.id.clone(), grants: vec![forged.clone()] }));
    assert!(hand.line.send(&Up::Grants { key: "other".into(), grants: vec![forged] }));
    a_while().await;
    assert_eq!(grants_file(&server).of(later.id()).unwrap().sealed, theirs);
    assert_eq!(grants_file(&server).current.as_deref(), Some(key.id.as_str()));

    // Removed, a machine's grant goes.
    assert_eq!(server.ask(Question::Remove { device: later.id().into() }).await.unwrap(), Reply::Done);
    until("its grant went", || grants_file(&server).of(later.id()).is_none()).await;

    for machine in [home, pc, later, looking] {
        machine.end().await;
    }
    server.end().await;
}

/// The stand-in "sealing" of a secret's plain content with a key.
fn sealed_hash(key: &NetworkKey, text: &str) -> String {
    format!("{}:{}", key.id, hash_of(text))
}

#[tokio::test]
async fn without_the_key_secrets_wait_and_nothing_is_deleted_and_with_it_they_are_shared() {
    let mut server = Server::start("secrets-wait").await;
    let mut home = Machine::with(own_member(&server, "Home").await, "wait-home").keyed();
    // The key store fails at first: no key is made over one that merely
    // could not be read.
    home.keeper().fail(true);
    home.write("account", "acct-a", "home's account");
    home.start();
    a_while().await;
    assert_eq!(grants_file(&server).current, None);
    assert_eq!(head(&server, "account", "acct-a").await, None, "nothing was sent without a key");
    home.keeper().fail(false);
    until("Home made the key", || home.network_key().is_some()).await;
    let key = home.network_key().unwrap();
    head_sealed_with(&server, "account", "acct-a", &key.id).await;

    // PC has an account of its own and no key yet: it is listed unfit,
    // nothing of it goes, and nothing is deleted anywhere.
    home.stop().await;
    let mut pc = Machine::new(&server, "PC").await.keyed();
    pc.write("account", "acct-p", "pc's account");
    pc.start();
    until("PC tried to take Home's account in", || pc.applied("account", "acct-a") >= 1).await;
    a_while().await;
    assert_eq!(pc.secrets_said().as_deref(), Some(carry::WAITING_FOR_KEY));
    assert_eq!(head(&server, "account", "acct-p").await, None);
    assert_eq!(pc.text("account", "acct-p").as_deref(), Some("pc's account"));
    assert_eq!(home.text("account", "acct-a").as_deref(), Some("home's account"));
    assert!(!head(&server, "account", "acct-a").await.unwrap().deleted);
    let failed = pc.status().unwrap().failed;
    assert!(failed.iter().any(|note| note.name == "acct-a"), "{failed:?}");
    // Without a grant it cannot make a new key either.
    let asking = pc.member.session(Kind::Window).await;
    let refused =
        asking.ask(Ask::NewKey { key: grants::new_key().id, grants: Vec::new() }).await.unwrap_err();
    assert!(refused.to_string().contains("does not have the key"), "{refused}");

    // The key store failing for a moment on a machine that has the key:
    // its secrets are unfit for that moment, which deletes nothing.
    home.start();
    until("PC got the key", || pc.network_key().as_ref() == Some(&key)).await;
    // Home's account, which could not be opened, is taken in now; PC's own
    // is shared.
    until("PC has Home's account", || pc.text("account", "acct-a").is_some()).await;
    head_sealed_with(&server, "account", "acct-p", &key.id).await;
    until("Home has PC's account", || home.text("account", "acct-p").is_some()).await;
    assert!(pc.status().unwrap().failed.is_empty());
    pc.keeper().fail(true);
    a_while().await;
    restart_hub(&mut server).await;
    a_while().await;
    pc.keeper().fail(false);
    a_while().await;
    for name in ["acct-a", "acct-p"] {
        let head = head_sealed_with(&server, "account", name, &key.id).await;
        assert!(!head.deleted, "{name}");
        assert!(pc.text("account", name).is_some() && home.text("account", name).is_some(), "{name}");
    }
    assert_eq!(head(&server, "account", "acct-p").await.unwrap().hash, sealed_hash(&key, "pc's account"));
    home.end().await;
    pc.end().await;
    server.end().await;
}

async fn restart_hub(server: &mut Server) {
    server.stop().await;
    restart(server).await;
}

#[tokio::test]
async fn a_new_key_reaches_every_machine_and_nobodys_version_is_kept_beside_anybodys() {
    let server = Server::start("secrets-new-key").await;
    let mut home = Machine::with(own_member(&server, "Home").await, "new-key-home").keyed();
    home.start();
    until("Home made the key", || home.network_key().is_some()).await;
    let first = home.network_key().unwrap();
    let mut pc = Machine::new(&server, "PC").await.keyed();
    let mut laptop = Machine::new(&server, "Laptop").await.keyed();
    // The same secret on every machine, and one only on Home.
    for machine in [&home, &pc, &laptop] {
        machine.write("account", "acct-same", "the same account");
    }
    home.write("tool_server", "github", "home's server");
    pc.start();
    laptop.start();
    until("everyone has the key", || {
        [&pc, &laptop].iter().all(|machine| machine.network_key().as_ref() == Some(&first))
    })
    .await;
    until("everyone has the server", || {
        [&pc, &laptop].iter().all(|machine| machine.text("tool_server", "github").is_some())
    })
    .await;
    head_sealed_with(&server, "account", "acct-same", &first.id).await;
    a_while().await;
    let before = overview(&server).await;
    assert!(before.kept.is_empty(), "equal contents: nothing kept beside ({:?})", before.kept);

    // A machine removed now kept its key.
    let mut gone = Machine::new(&server, "Gone").await.keyed();
    gone.start();
    until("Gone got the key", || gone.network_key().as_ref() == Some(&first)).await;
    gone.stop().await;
    assert_eq!(server.ask(Question::Remove { device: gone.id().into() }).await.unwrap(), Reply::Done);

    // `octet connect new-key`, from PC, over a window of its own.
    let asking = pc.member.session(Kind::Window).await;
    let Answer::Keys { current, machines } = asking.ask(Ask::Keys).await.unwrap() else { panic!() };
    assert_eq!(current.as_deref(), Some(first.id.as_str()));
    let names: BTreeSet<&str> = machines.iter().map(|machine| machine.name.as_str()).collect();
    assert_eq!(names, ["Home", "Laptop", "PC"].into_iter().collect(), "the one removed is not among them");
    let second = grants::new_key();
    let given: Vec<Grant> = machines.iter().filter_map(|machine| grants::grant(&second, machine)).collect();
    pc.keeper().set(&second);
    assert!(asking.ask(Ask::NewKey { key: second.id.clone(), grants: given.clone() }).await.is_ok());
    // The same key again is no new one.
    let laptops = laptop.member.session(Kind::Window).await;
    let again = laptops.ask(Ask::NewKey { key: second.id.clone(), grants: given }).await.unwrap_err();
    assert_eq!(again.to_string(), "That is not a new key.");

    until("every machine has the new key", || {
        [&home, &pc, &laptop].iter().all(|machine| machine.network_key().as_ref() == Some(&second))
    })
    .await;
    for (kind, name) in [("account", "acct-same"), ("tool_server", "github")] {
        head_sealed_with(&server, kind, name, &second.id).await;
    }
    a_while().await;
    let after = overview(&server).await;
    assert!(
        after.kept.is_empty(),
        "after a new key nobody's version is kept beside anybody's: {:?}",
        after.kept
    );
    assert_eq!(grants_file(&server).current.as_deref(), Some(second.id.as_str()));
    assert_eq!(grants_file(&server).grants.len(), 3);
    // A secret sealed with the old key is not taken any more.
    home.stop().await;
    let mut hand = Hand::start(&home.member).await;
    let old = serde_json::value::to_raw_value(&json!({"key": first.id, "sealed": "x"})).unwrap();
    hand.next += 1;
    let id = hand.next;
    assert!(hand.line.send(&Up::SharedPut {
        id,
        kind: "account".into(),
        name: "acct-old".into(),
        base: None,
        hash: "h".into(),
        content: Some(old),
        at: Utc::now(),
    }));
    loop {
        match soon(hand.said.recv()).await.unwrap() {
            SharedSaid::PutDone { id: done, outcome, why, .. } if done == id => {
                assert_eq!(outcome, PutOutcome::Refused);
                assert!(why.unwrap().contains("not your computers' current one"));
                break;
            }
            _ => continue,
        }
    }
    // What the removed machine kept is the old key, which is not what the
    // hub's contents are sealed with now (the real opening is tried in
    // `octet-cli`'s tests).
    assert_eq!(gone.network_key().as_ref(), Some(&first));
    for machine in [home, pc, laptop, gone] {
        machine.end().await;
    }
    server.end().await;
}

#[tokio::test]
async fn a_machine_set_to_look_takes_no_key_and_no_secret_and_sends_none() {
    let server = Server::start("secrets-look").await;
    let mut home = Machine::with(own_member(&server, "Home").await, "look-home").keyed();
    home.write("account", "acct-h", "home's account");
    home.start();
    until("Home made the key", || home.network_key().is_some()).await;
    let key = home.network_key().unwrap();
    head_sealed_with(&server, "account", "acct-h", &key.id).await;

    let mut pc = Machine::new(&server, "PC").await.keyed();
    pc.access.send_replace(ConnectAccess::Look);
    pc.write("account", "acct-p", "pc's account");
    pc.start();
    a_while().await;
    a_while().await;
    assert_eq!(pc.network_key(), None, "no key");
    assert_eq!(pc.applied("account", "acct-h"), 0, "no secret taken in");
    assert_eq!(head(&server, "account", "acct-p").await, None, "none sent");
    assert_eq!(pc.secrets_said(), None);

    // Set to everything, it takes part.
    pc.access.send_replace(ConnectAccess::Everything);
    until("PC got the key", || pc.network_key().as_ref() == Some(&key)).await;
    head_sealed_with(&server, "account", "acct-p", &key.id).await;
    until("PC has Home's account", || pc.text("account", "acct-h").is_some()).await;
    home.end().await;
    pc.end().await;
    server.end().await;
}
