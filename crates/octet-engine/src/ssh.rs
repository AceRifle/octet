//! The engine's own SSH client, for a project's servers (see
//! `server::project_servers`).
//!
//! The key is used here and nowhere else: it is handed in as an opened key
//! held in the engine's memory, signs the sign-in, and is never written,
//! put into a variable or an argument, or offered to an agent. Only the
//! recorded host, port and user are reached; the server's identity must be
//! the pinned one (a first connection only reads it, to be shown and
//! pinned); only public-key sign-in is tried (no password, no
//! keyboard-interactive, no agent, no forwarding, no X11, no terminal).
//! Ten seconds to connect and sign in, the tool's time for the work, then
//! the session and the connection are closed.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use octet_core::proto::ServerHostKey;
use russh::client::{self, Handle};
use russh::keys::{
    Algorithm, EcdsaCurve, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
};
use russh::{ChannelMsg, Disconnect, Preferred, Sig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long reaching a server and signing in may take.
pub const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// How much of each of a command's two outputs is kept: its end.
pub const OUTPUT_KEPT: usize = 64 * 1024;
/// The largest file sent or fetched (200 MB).
pub const FILE_MOST: u64 = 200 * 1024 * 1024;

/// Where a server is, as recorded.
#[derive(Clone, Debug)]
pub struct Place {
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Why something could not be done on a server.
#[derive(Debug)]
pub enum Failure {
    /// It answered with another identity than the pinned one: nothing was sent.
    Changed(ServerHostKey),
    /// It did not take the key.
    Refused,
    /// It identifies itself with RSA only, which this client does not take.
    RsaOnly,
    /// Anything else, in a sentence.
    Other(String),
}

impl Failure {
    fn other(what: &str, err: impl std::fmt::Display) -> Failure {
        Failure::Other(format!("{what}: {err}"))
    }

    /// Reaching the server failed: [`Failure::RsaOnly`] when the only cause
    /// is that every identity it offered is RSA, else in a sentence.
    fn unreached(err: russh::Error) -> Failure {
        match &err {
            russh::Error::NoCommonAlgo { kind: russh::AlgorithmKind::Key, theirs, .. }
                if !theirs.is_empty() && theirs.iter().all(|name| is_rsa(name)) =>
            {
                Failure::RsaOnly
            }
            _ => Failure::other("it could not be reached", err),
        }
    }
}

/// Whether a host key algorithm's name is one of RSA's (also as a certificate).
fn is_rsa(name: &str) -> bool {
    let name = name.trim();
    name.starts_with("ssh-rsa") || name.starts_with("rsa-sha2-")
}

/// The identities this client takes from a server: Ed25519 and ECDSA only
/// (Octet leaves RSA out, and with it the `rsa` crate).
const HOST_KEYS: &[Algorithm] = &[
    Algorithm::Ed25519,
    Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 },
    Algorithm::Ecdsa { curve: EcdsaCurve::NistP384 },
    Algorithm::Ecdsa { curve: EcdsaCurve::NistP521 },
];

/// A host key as it is pinned.
pub fn host_key(key: &PublicKey) -> ServerHostKey {
    ServerHostKey {
        algorithm: key.algorithm().as_str().to_string(),
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
        key: key.to_openssh().unwrap_or_default(),
    }
}

/// What the client does with the server's identity: a first look records
/// it and goes no further; otherwise it must be the pinned one.
struct Watch {
    pinned: Option<ServerHostKey>,
    seen: Arc<Mutex<Option<ServerHostKey>>>,
}

impl client::Handler for Watch {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let shown = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => host_key(key),
            // A certificate is taken for the key it certifies: pinned as that.
            PublicKeyOrCertificate::Certificate(certificate) => {
                host_key(&PublicKey::from(certificate.public_key().clone()))
            }
        };
        let same = self.pinned.as_ref().is_some_and(|pinned| pinned.key == shown.key);
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(shown);
        }
        Ok(same)
    }
}

fn config() -> Arc<client::Config> {
    Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(60 * 11)),
        keepalive_interval: Some(Duration::from_secs(30)),
        preferred: Preferred { key: Cow::Borrowed(HOST_KEYS), ..Preferred::DEFAULT },
        ..Default::default()
    })
}

/// Reach the server and read its identity, without signing in.
pub async fn look(place: &Place) -> Result<ServerHostKey, Failure> {
    let seen = Arc::new(Mutex::new(None));
    let watch = Watch { pinned: None, seen: seen.clone() };
    let reached = tokio::time::timeout(
        CONNECT_LIMIT,
        client::connect(config(), (place.host.as_str(), place.port), watch),
    )
    .await;
    let shown = seen.lock().ok().and_then(|mut seen| seen.take());
    match (shown, reached) {
        (Some(shown), _) => Ok(shown),
        (None, Err(_)) => {
            Err(Failure::Other(format!("it did not answer within {} seconds", CONNECT_LIMIT.as_secs())))
        }
        (None, Ok(Err(err))) => Err(Failure::unreached(err)),
        (None, Ok(Ok(_))) => Err(Failure::Other("it showed no identity".into())),
    }
}

/// Reach the server, check its identity is the pinned one, and sign in
/// with the key (and nothing else).
async fn open(place: &Place, pinned: &ServerHostKey, key: Arc<PrivateKey>) -> Result<Handle<Watch>, Failure> {
    let seen = Arc::new(Mutex::new(None));
    let watch = Watch { pinned: Some(pinned.clone()), seen: seen.clone() };
    let signed_in = tokio::time::timeout(CONNECT_LIMIT, async {
        let reached = client::connect(config(), (place.host.as_str(), place.port), watch).await;
        let mut session = match reached {
            Ok(session) => session,
            Err(err) => {
                let shown = seen.lock().ok().and_then(|seen| seen.clone());
                return Err(match shown {
                    Some(shown) if shown.key != pinned.key => Failure::Changed(shown),
                    _ => Failure::unreached(err),
                });
            }
        };
        // Never an RSA key (refused where a key is read), so no hash to choose.
        let answer = session
            .authenticate_publickey(place.user.clone(), PrivateKeyWithHashAlg::new(key, None))
            .await
            .map_err(|err| Failure::other("signing in failed", err))?;
        if !answer.success() {
            let _ = session.disconnect(Disconnect::ByApplication, "", "en").await;
            return Err(Failure::Refused);
        }
        Ok(session)
    })
    .await;
    match signed_in {
        Ok(result) => result,
        Err(_) => {
            Err(Failure::Other(format!("it did not answer within {} seconds", CONNECT_LIMIT.as_secs())))
        }
    }
}

async fn close(session: Handle<Watch>) {
    let _ = session.disconnect(Disconnect::ByApplication, "", "en").await;
}

/// What a command came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ran {
    /// `None` when it was ended (by its time, or a signal).
    pub exit_code: Option<i64>,
    pub stdout: String,
    pub stderr: String,
    /// Some of an output was left out (only the last [`OUTPUT_KEPT`] bytes
    /// of each are kept).
    pub cut: bool,
    /// It was still running at its time and was ended.
    pub timed_out: bool,
}

/// The end of an output, kept as it comes.
#[derive(Default)]
struct Tail {
    bytes: Vec<u8>,
    cut: bool,
}

impl Tail {
    fn push(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > OUTPUT_KEPT * 2 {
            let over = self.bytes.len() - OUTPUT_KEPT;
            self.bytes.drain(..over);
            self.cut = true;
        }
    }

    fn text(mut self) -> (String, bool) {
        if self.bytes.len() > OUTPUT_KEPT {
            let over = self.bytes.len() - OUTPUT_KEPT;
            self.bytes.drain(..over);
            self.cut = true;
        }
        let slice =
            if self.cut { octet_core::text::trim_leading_incomplete_utf8(&self.bytes) } else { &self.bytes };
        (String::from_utf8_lossy(slice).into_owned(), self.cut)
    }
}

/// Run one command in a new session: no terminal, nothing on its input,
/// ended when it runs longer than `limit`.
pub async fn run(
    place: &Place,
    pinned: &ServerHostKey,
    key: Arc<PrivateKey>,
    command: &str,
    limit: Duration,
) -> Result<Ran, Failure> {
    let session = open(place, pinned, key).await?;
    let outcome = async {
        let mut channel = session
            .channel_open_session()
            .await
            .map_err(|err| Failure::other("no session was opened", err))?;
        channel
            .exec(true, command)
            .await
            .map_err(|err| Failure::other("the command was not started", err))?;
        // Nothing is typed into it.
        let _ = channel.eof().await;
        let (mut out, mut err, mut exit_code) = (Tail::default(), Tail::default(), None);
        let deadline = tokio::time::Instant::now() + limit;
        let mut timed_out = false;
        loop {
            match tokio::time::timeout_at(deadline, channel.wait()).await {
                Err(_) => {
                    timed_out = true;
                    let _ = channel.signal(Sig::TERM).await;
                    let _ = channel.close().await;
                    break;
                }
                Ok(None) => break,
                Ok(Some(ChannelMsg::Data { data })) => out.push(&data),
                Ok(Some(ChannelMsg::ExtendedData { data, ext: 1 })) => err.push(&data),
                Ok(Some(ChannelMsg::ExitStatus { exit_status })) => exit_code = Some(i64::from(exit_status)),
                Ok(Some(ChannelMsg::Close)) => break,
                Ok(Some(_)) => {}
            }
        }
        let (stdout, out_cut) = out.text();
        let (stderr, err_cut) = err.text();
        Ok(Ran { exit_code, stdout, stderr, cut: out_cut || err_cut, timed_out })
    }
    .await;
    close(session).await;
    outcome
}

async fn sftp(session: &Handle<Watch>) -> Result<russh_sftp::client::SftpSession, Failure> {
    let channel =
        session.channel_open_session().await.map_err(|err| Failure::other("no session was opened", err))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|err| Failure::other("the server offers no file transfer (SFTP)", err))?;
    russh_sftp::client::SftpSession::new(channel.into_stream())
        .await
        .map_err(|err| Failure::other("the server offers no file transfer (SFTP)", err))
}

/// Send the local file `from` (already checked) to `to` on the server.
/// The number of bytes sent.
pub async fn upload(
    place: &Place,
    pinned: &ServerHostKey,
    key: Arc<PrivateKey>,
    from: &Path,
    to: &str,
    limit: Duration,
) -> Result<u64, Failure> {
    let mut local =
        tokio::fs::File::open(from).await.map_err(|err| Failure::other("the file could not be read", err))?;
    let size = local.metadata().await.map(|meta| meta.len()).unwrap_or(0);
    if size > FILE_MOST {
        return Err(Failure::Other(too_big()));
    }
    let session = open(place, pinned, key).await?;
    let outcome = tokio::time::timeout(limit, async {
        let sftp = sftp(&session).await?;
        let mut remote =
            sftp.create(to).await.map_err(|err| Failure::other("the server would not take the file", err))?;
        let mut sent = 0u64;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = local
                .read(&mut buffer)
                .await
                .map_err(|err| Failure::other("the file could not be read", err))?;
            if read == 0 {
                break;
            }
            sent += read as u64;
            if sent > FILE_MOST {
                return Err(Failure::Other(too_big()));
            }
            remote
                .write_all(&buffer[..read])
                .await
                .map_err(|err| Failure::other("the file could not be sent", err))?;
        }
        remote.shutdown().await.map_err(|err| Failure::other("the file could not be sent", err))?;
        let _ = sftp.close().await;
        Ok(sent)
    })
    .await
    .unwrap_or_else(|_| Err(Failure::Other(format!("it took longer than {} seconds", limit.as_secs()))));
    close(session).await;
    outcome
}

/// Fetch `from` on the server into the local file `to` (already checked:
/// a new file, or one that is no link). It is written beside `to` first and
/// takes its place once whole: a file that is too big, or a fetch that
/// fails, leaves `to` as it was. The number of bytes fetched.
pub async fn download(
    place: &Place,
    pinned: &ServerHostKey,
    key: Arc<PrivateKey>,
    from: &str,
    to: &Path,
    limit: Duration,
) -> Result<u64, Failure> {
    let session = open(place, pinned, key).await?;
    let name = to.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let part = to.with_file_name(format!(".{name}.octet-part-{}", std::process::id()));
    let outcome = tokio::time::timeout(limit, async {
        let sftp = sftp(&session).await?;
        if let Ok(meta) = sftp.metadata(from).await {
            if meta.size.is_some_and(|size| size > FILE_MOST) {
                return Err(Failure::Other(too_big()));
            }
        }
        let mut remote = sftp
            .open(from)
            .await
            .map_err(|err| Failure::other("the server could not give that file", err))?;
        let mut local = tokio::fs::File::create(&part)
            .await
            .map_err(|err| Failure::other("the file could not be written", err))?;
        let mut got = 0u64;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = remote
                .read(&mut buffer)
                .await
                .map_err(|err| Failure::other("the file could not be fetched", err))?;
            if read == 0 {
                break;
            }
            got += read as u64;
            if got > FILE_MOST {
                return Err(Failure::Other(too_big()));
            }
            local
                .write_all(&buffer[..read])
                .await
                .map_err(|err| Failure::other("the file could not be written", err))?;
        }
        local.flush().await.map_err(|err| Failure::other("the file could not be written", err))?;
        drop(local);
        let _ = sftp.close().await;
        tokio::fs::rename(&part, to)
            .await
            .map_err(|err| Failure::other("the file could not be written", err))?;
        Ok(got)
    })
    .await
    .unwrap_or_else(|_| Err(Failure::Other(format!("it took longer than {} seconds", limit.as_secs()))));
    if outcome.is_err() {
        // Nothing half-fetched is left behind.
        let _ = tokio::fs::remove_file(&part).await;
    }
    close(session).await;
    outcome
}

fn too_big() -> String {
    format!("the file is larger than {} MB", FILE_MOST / 1024 / 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_of_an_output_is_kept() {
        let mut tail = Tail::default();
        tail.push(b"hello");
        assert_eq!(tail.text(), ("hello".to_string(), false));
        let mut tail = Tail::default();
        for _ in 0..200 {
            tail.push(&[b'a'; 1024]);
        }
        tail.push(b"END");
        let (text, cut) = tail.text();
        assert!(cut);
        assert_eq!(text.len(), OUTPUT_KEPT);
        assert!(text.ends_with("aEND"));
    }

    /// A stand-in on 127.0.0.1 that greets as an SSH server and offers
    /// `host_keys` as its only identities, then waits: enough for the
    /// client to find whether it can agree on one (no key is ever used).
    async fn offering(host_keys: &'static str) -> (u16, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let mut payload = vec![20u8]; // SSH_MSG_KEXINIT
            payload.extend_from_slice(&[7u8; 16]);
            for list in [
                "curve25519-sha256",
                host_keys,
                "chacha20-poly1305@openssh.com",
                "chacha20-poly1305@openssh.com",
                "hmac-sha2-256",
                "hmac-sha2-256",
                "none",
                "none",
                "",
                "",
            ] {
                payload.extend_from_slice(&(list.len() as u32).to_be_bytes());
                payload.extend_from_slice(list.as_bytes());
            }
            payload.extend_from_slice(&[0, 0, 0, 0, 0]);
            let mut padding = 8 - (5 + payload.len()) % 8;
            if padding < 4 {
                padding += 8;
            }
            let mut packet = ((1 + payload.len() + padding) as u32).to_be_bytes().to_vec();
            packet.push(padding as u8);
            packet.extend_from_slice(&payload);
            packet.extend(std::iter::repeat_n(0u8, padding));
            let _ = socket.write_all(b"SSH-2.0-OctetStandIn\r\n").await;
            let _ = socket.write_all(&packet).await;
            let mut sink = [0u8; 4096];
            while matches!(socket.read(&mut sink).await, Ok(read) if read > 0) {}
        });
        (port, task)
    }

    fn here(port: u16) -> Place {
        Place { host: "127.0.0.1".into(), port, user: "deploy".into() }
    }

    #[tokio::test]
    async fn a_server_that_identifies_itself_with_rsa_only_is_refused_as_such() {
        let (port, task) = offering("rsa-sha2-512,rsa-sha2-256,ssh-rsa").await;
        assert!(matches!(look(&here(port)).await, Err(Failure::RsaOnly)));
        task.abort();
        // Another identity the client does not take is said as it is.
        let (port, task) = offering("ssh-dss").await;
        match look(&here(port)).await {
            Err(Failure::Other(why)) => assert!(why.starts_with("it could not be reached"), "{why}"),
            other => panic!("{other:?}"),
        }
        task.abort();
    }

    #[test]
    fn rsa_is_known_by_its_names() {
        assert!(is_rsa("ssh-rsa") && is_rsa("rsa-sha2-256") && is_rsa("ssh-rsa-cert-v01@openssh.com"));
        assert!(!is_rsa("ssh-ed25519") && !is_rsa("ecdsa-sha2-nistp256"));
        assert!(HOST_KEYS.iter().all(|algorithm| !is_rsa(algorithm.as_str())));
    }

    #[test]
    fn tail_truncation_never_splits_multibyte_utf8() {
        for sample in ["é", "你好", "🚀"] {
            let chunk = sample.repeat(OUTPUT_KEPT / sample.len() + 5);
            for pad in 0..sample.len() {
                let mut tail = Tail::default();
                tail.push(&vec![b'a'; pad]);
                tail.push(chunk.as_bytes());
                let (text, cut) = tail.text();
                assert!(cut);
                assert!(!text.contains('\u{FFFD}'), "sample={sample:?} pad={pad}");
            }
        }
    }
}
