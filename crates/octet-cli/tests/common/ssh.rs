//! A stand-in SSH server for the tests of a project's servers: russh's own
//! server side, on 127.0.0.1 and a free port, nothing else. It takes one
//! public key for one user, runs a few pretend commands, takes and gives
//! files over SFTP inside a scratch folder, and writes down what it was
//! offered and asked. No test reaches a real server or the system's `ssh`.
//!
//! The pretend commands:
//! - `echo <text>`: prints `<text>` and a new line, exits 0;
//! - `both`: prints `to out` on its output and `to err` on its errors, exits 3;
//! - `forever`: never ends (it is written down when it is signalled or closed);
//! - `big`: prints 200 KiB of `x` and then `END`, exits 0;
//! - anything else: `unknown command` on its errors, exits 127.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};
use russh::server::{Auth, Msg, Session};
use russh::{Channel, ChannelId, MethodKind, MethodSet, Sig};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
};

/// What the stand-in saw.
#[derive(Default, Clone, Debug)]
pub struct Seen {
    /// The sign-in methods tried, in order (`publickey`, `password`,
    /// `keyboard-interactive`, `none`), with the user.
    pub methods: Vec<String>,
    /// The commands run.
    pub commands: Vec<String>,
    /// Signals and closings of the commands' sessions.
    pub ended: Vec<String>,
    /// Connections made (each new connection, also one that only looked).
    pub connections: u32,
}

pub struct StandIn {
    pub port: u16,
    /// The folder its SFTP shows as `/`.
    pub root: PathBuf,
    seen: Arc<Mutex<Seen>>,
    host_key: Arc<Mutex<PrivateKey>>,
    accepted: Arc<Mutex<Option<PublicKey>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn new_host_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

impl StandIn {
    /// A server that signs in `user` with a public key once one is given
    /// (`accept`), and with nothing else.
    pub async fn start(root: &Path, user: &str) -> StandIn {
        StandIn::with(root, user, true).await
    }

    /// A server that offers only a password and keyboard-interactive.
    pub async fn password_only(root: &Path, user: &str) -> StandIn {
        StandIn::with(root, user, false).await
    }

    async fn with(root: &Path, user: &str, public_key: bool) -> StandIn {
        std::fs::create_dir_all(root).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let host_key = Arc::new(Mutex::new(new_host_key()));
        let accepted = Arc::new(Mutex::new(None));
        let (task_seen, task_key, task_root, user, task_accepted) =
            (seen.clone(), host_key.clone(), root.to_path_buf(), user.to_string(), accepted.clone());
        let task = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else { break };
                task_seen.lock().unwrap().connections += 1;
                let methods = match public_key {
                    true => MethodSet::from(&[MethodKind::PublicKey][..]),
                    false => MethodSet::from(&[MethodKind::Password, MethodKind::KeyboardInteractive][..]),
                };
                let config = Arc::new(russh::server::Config {
                    methods,
                    auth_rejection_time: Duration::from_millis(5),
                    auth_rejection_time_initial: Some(Duration::from_millis(0)),
                    keys: vec![task_key.lock().unwrap().clone()],
                    inactivity_timeout: Some(Duration::from_secs(120)),
                    ..Default::default()
                });
                let handler = Server {
                    user: user.clone(),
                    accepted: task_accepted.clone(),
                    root: task_root.clone(),
                    seen: task_seen.clone(),
                    channels: HashMap::new(),
                };
                tokio::spawn(async move {
                    if let Ok(running) = russh::server::run_stream(config, socket, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });
        StandIn { port, root: root.to_path_buf(), seen, host_key, accepted, task }
    }

    /// From now on it signs in its user with this key (an OpenSSH public
    /// line, as `authorized_keys` holds it).
    pub fn accept(&self, public_line: &str) {
        *self.accepted.lock().unwrap() = Some(PublicKey::from_openssh(public_line.trim()).unwrap());
    }

    /// From now on it shows another identity (as a reinstalled server does).
    pub fn new_identity(&self) {
        *self.host_key.lock().unwrap() = new_host_key();
    }

    /// The fingerprint of the identity it shows now.
    pub fn fingerprint(&self) -> String {
        self.host_key.lock().unwrap().public_key().fingerprint(HashAlg::Sha256).to_string()
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().unwrap().clone()
    }
}

struct Server {
    user: String,
    accepted: Arc<Mutex<Option<PublicKey>>>,
    root: PathBuf,
    seen: Arc<Mutex<Seen>>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl Server {
    fn note_method(&self, method: &str, user: &str) {
        self.seen.lock().unwrap().methods.push(format!("{method} {user}"));
    }

    fn takes(&self, user: &str, key: &PublicKey) -> bool {
        user == self.user
            && self
                .accepted
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|accepted| accepted.key_data() == key.key_data())
    }
}

impl russh::server::Handler for Server {
    type Error = russh::Error;

    async fn auth_none(&mut self, user: &str) -> Result<Auth, Self::Error> {
        self.note_method("none", user);
        Ok(Auth::reject())
    }

    async fn auth_password(&mut self, user: &str, _password: &str) -> Result<Auth, Self::Error> {
        self.note_method("password", user);
        Ok(Auth::reject())
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        _response: Option<russh::server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        self.note_method("keyboard-interactive", user);
        Ok(Auth::reject())
    }

    async fn auth_publickey_offered(
        &mut self,
        user: &str,
        offer: russh::server::PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(if self.takes(user, offer.public_key) { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.note_method("publickey", user);
        Ok(if self.takes(user, key.public_key) { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(data).into_owned();
        self.seen.lock().unwrap().commands.push(command.clone());
        session.channel_success(channel)?;
        let handle = session.handle();
        tokio::spawn(async move {
            let (out, err, code): (Vec<u8>, Vec<u8>, Option<u32>) = match command.as_str() {
                text if text.starts_with("echo ") => {
                    (format!("{}\n", &text[5..]).into_bytes(), Vec::new(), Some(0))
                }
                "both" => (b"to out\n".to_vec(), b"to err\n".to_vec(), Some(3)),
                "forever" => (Vec::new(), Vec::new(), None),
                "big" => {
                    for _ in 0..200 {
                        let _ = handle.data(channel, vec![b'x'; 1024]).await;
                    }
                    (b"END\n".to_vec(), Vec::new(), Some(0))
                }
                _ => (Vec::new(), b"unknown command\n".to_vec(), Some(127)),
            };
            if !out.is_empty() {
                let _ = handle.data(channel, out).await;
            }
            if !err.is_empty() {
                let _ = handle.extended_data(channel, 1, err).await;
            }
            let Some(code) = code else { return };
            let _ = handle.exit_status_request(channel, code).await;
            let _ = handle.eof(channel).await;
            let _ = handle.close(channel).await;
        });
        Ok(())
    }

    async fn signal(
        &mut self,
        channel: ChannelId,
        signal: Sig,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.seen.lock().unwrap().ended.push(format!("signal {signal:?} {channel}"));
        Ok(())
    }

    async fn channel_close(&mut self, channel: ChannelId, _session: &mut Session) -> Result<(), Self::Error> {
        self.seen.lock().unwrap().ended.push(format!("closed {channel}"));
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match (name, self.channels.remove(&channel)) {
            ("sftp", Some(opened)) => {
                session.channel_success(channel)?;
                let sftp = Sftp { root: self.root.clone(), open: HashMap::new(), next: 0 };
                tokio::spawn(russh_sftp::server::run(opened.into_stream(), sftp));
            }
            _ => session.channel_failure(channel)?,
        }
        Ok(())
    }
}

/// SFTP inside the scratch folder (`/` is the folder).
struct Sftp {
    root: PathBuf,
    open: HashMap<String, PathBuf>,
    next: u32,
}

impl Sftp {
    fn place(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    fn ok(id: u32) -> Status {
        Status { id, status_code: StatusCode::Ok, error_message: "Ok".into(), language_tag: "en-US".into() }
    }

    fn attrs(id: u32, path: &Path) -> Result<Attrs, StatusCode> {
        let meta = std::fs::metadata(path).map_err(|_| StatusCode::NoSuchFile)?;
        Ok(Attrs { id, attrs: FileAttributes { size: Some(meta.len()), ..Default::default() } })
    }
}

impl russh_sftp::server::Handler for Sftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        flags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.place(&filename);
        if flags.contains(OpenFlags::CREATE) || flags.contains(OpenFlags::WRITE) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|_| StatusCode::Failure)?;
            }
            std::fs::File::create(&path).map_err(|_| StatusCode::PermissionDenied)?;
        } else if !path.is_file() {
            return Err(StatusCode::NoSuchFile);
        }
        self.next += 1;
        let handle = format!("h{}", self.next);
        self.open.insert(handle.clone(), path);
        Ok(Handle { id, handle: handle.into() })
    }

    async fn close(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Status, Self::Error> {
        self.open.remove(&String::from_utf8_lossy(handle.as_bytes()).into_owned());
        Ok(Sftp::ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        use std::io::{Read, Seek, SeekFrom};
        let path = self.open.get(&*String::from_utf8_lossy(handle.as_bytes())).ok_or(StatusCode::Failure)?;
        let mut file = std::fs::File::open(path).map_err(|_| StatusCode::Failure)?;
        if offset >= file.metadata().map_err(|_| StatusCode::Failure)?.len() {
            return Err(StatusCode::Eof);
        }
        file.seek(SeekFrom::Start(offset)).map_err(|_| StatusCode::Failure)?;
        let mut data = vec![0u8; len as usize];
        let read = file.read(&mut data).map_err(|_| StatusCode::Failure)?;
        data.truncate(read);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        use std::io::{Seek, SeekFrom, Write};
        let path = self.open.get(&*String::from_utf8_lossy(handle.as_bytes())).ok_or(StatusCode::Failure)?;
        let mut file = std::fs::OpenOptions::new().write(true).open(path).map_err(|_| StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset)).map_err(|_| StatusCode::Failure)?;
        file.write_all(&data).map_err(|_| StatusCode::Failure)?;
        Ok(Sftp::ok(id))
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        Sftp::attrs(id, &self.place(&path))
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        Sftp::attrs(id, &self.place(&path))
    }

    async fn fstat(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Attrs, Self::Error> {
        let path =
            self.open.get(&*String::from_utf8_lossy(handle.as_bytes())).ok_or(StatusCode::Failure)?.clone();
        Sftp::attrs(id, &path)
    }

    async fn setstat(
        &mut self,
        id: u32,
        _path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        Ok(Sftp::ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        _handle: russh_sftp::protocol::SftpHandle,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        Ok(Sftp::ok(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        Ok(Name { id, files: vec![File::dummy(path)] })
    }
}
