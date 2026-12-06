//! Local connection between Octet's processes.
//!
//! A named pipe on Windows, a unix socket elsewhere. Never a network port.
//! Messages are JSON, one per line.

use std::io;

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};

type BoxRead = Box<dyn AsyncRead + Send + Unpin>;
type BoxWrite = Box<dyn AsyncWrite + Send + Unpin>;

/// One open connection, split so reading and writing can live in separate tasks.
pub struct Conn {
    pub reader: FrameReader,
    pub writer: FrameWriter,
}

impl Conn {
    fn new<S>(stream: S) -> Self
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        let (read, write) = tokio::io::split(stream);
        Self {
            reader: FrameReader { lines: BufReader::new(Box::new(read) as BoxRead).lines() },
            writer: FrameWriter { inner: Box::new(write) },
        }
    }
}

pub struct FrameReader {
    lines: Lines<BufReader<BoxRead>>,
}

impl FrameReader {
    /// Next raw line, or `None` when the other side has gone.
    pub async fn line(&mut self) -> io::Result<Option<String>> {
        loop {
            match self.lines.next_line().await {
                Ok(Some(line)) if line.trim().is_empty() => continue,
                Ok(other) => return Ok(other),
                // A pipe closed by the other side is an ordinary end of stream.
                Err(err) if is_closed(&err) => return Ok(None),
                Err(err) => return Err(err),
            }
        }
    }

    /// Next message. A line that does not parse is an error for the caller to
    /// log and skip; it does not end the connection.
    pub async fn read<T: DeserializeOwned>(&mut self) -> io::Result<Option<Result<T, serde_json::Error>>> {
        Ok(self.line().await?.map(|line| serde_json::from_str(&line)))
    }
}

pub struct FrameWriter {
    inner: BoxWrite,
}

impl FrameWriter {
    pub async fn write<T: Serialize>(&mut self, value: &T) -> io::Result<()> {
        let line = serde_json::to_string(value).map_err(io::Error::other)?;
        self.write_line(&line).await
    }

    pub async fn write_line(&mut self, line: &str) -> io::Result<()> {
        self.inner.write_all(line.as_bytes()).await?;
        self.inner.write_all(b"\n").await?;
        self.inner.flush().await
    }
}

fn is_closed(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset | io::ErrorKind::UnexpectedEof
    ) || err.raw_os_error() == Some(109) // ERROR_BROKEN_PIPE
        || err.raw_os_error() == Some(233) // ERROR_PIPE_NOT_CONNECTED
}

/// True when a connect failed simply because nothing is listening.
pub fn is_absent(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)
}

pub use sys::{connect, Listener};

#[cfg(windows)]
mod sys {
    use super::*;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};

    const ERROR_PIPE_BUSY: i32 = 231;
    const ERROR_ACCESS_DENIED: i32 = 5;

    pub struct Listener {
        addr: String,
        next: NamedPipeServer,
    }

    impl Listener {
        /// Fails with `AddrInUse` when another process already listens here,
        /// which is how a second engine notices it is not needed.
        pub fn bind(addr: &str) -> io::Result<Self> {
            let next = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(addr)
                .map_err(|err| {
                    if err.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
                        io::Error::new(io::ErrorKind::AddrInUse, "another engine is already running")
                    } else {
                        err
                    }
                })?;
            Ok(Self { addr: addr.to_string(), next })
        }

        pub async fn accept(&mut self) -> io::Result<Conn> {
            self.next.connect().await?;
            let fresh = ServerOptions::new().reject_remote_clients(true).create(&self.addr)?;
            Ok(Conn::new(std::mem::replace(&mut self.next, fresh)))
        }
    }

    pub async fn connect(addr: &str) -> io::Result<Conn> {
        let mut busy_tries = 0;
        loop {
            match ClientOptions::new().open(addr) {
                Ok(client) => return Ok(Conn::new(client)),
                Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) && busy_tries < 100 => {
                    busy_tries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

#[cfg(unix)]
mod sys {
    use super::*;
    use tokio::net::{UnixListener, UnixStream};

    pub struct Listener {
        inner: UnixListener,
    }

    impl Listener {
        /// Fails with `AddrInUse` when another process already listens here.
        pub fn bind(addr: &str) -> io::Result<Self> {
            let addr = reachable(addr)?;
            let addr: &str = &addr;
            if std::os::unix::net::UnixStream::connect(addr).is_ok() {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "another engine is already running"));
            }
            // A leftover socket file from a crashed engine.
            let _ = std::fs::remove_file(addr);
            let inner = UnixListener::bind(addr)?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(addr, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self { inner })
        }

        pub async fn accept(&mut self) -> io::Result<Conn> {
            let (stream, _) = self.inner.accept().await?;
            Ok(Conn::new(stream))
        }
    }

    pub async fn connect(addr: &str) -> io::Result<Conn> {
        Ok(Conn::new(UnixStream::connect(&*reachable(addr)?).await?))
    }

    /// The longest path the system takes for a unix socket (`sun_path`,
    /// less the byte that ends it): 103 on macOS, 107 on Linux.
    const LONGEST: usize = if cfg!(target_vendor = "apple") { 103 } else { 107 };

    /// A path the system takes for the socket at `addr`. A path that is too
    /// long (a home folder deep inside another, or macOS's long folder for
    /// temporary files) is reached through a short link to its folder:
    /// `/tmp/octet-<user id>/<hash of the folder>`. Both sides work out the
    /// same link, and the socket itself stays where it was. The folder of
    /// links is the user's own and closed to everyone else.
    fn reachable(addr: &str) -> io::Result<std::borrow::Cow<'_, str>> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        use std::path::Path;

        if addr.len() <= LONGEST {
            return Ok(addr.into());
        }
        let path = Path::new(addr);
        let (Some(folder), Some(name)) = (path.parent().filter(|dir| dir.is_absolute()), path.file_name())
        else {
            return Ok(addr.into());
        };
        // SAFETY: a plain system call that cannot fail.
        let user = unsafe { libc::geteuid() };
        let links = Path::new("/tmp").join(format!("octet-{user}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&links) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        let meta = std::fs::symlink_metadata(&links)?;
        if !meta.is_dir() || meta.uid() != user || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is not a folder only you can use", links.display()),
            ));
        }
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(folder.as_os_str().as_encoded_bytes());
        let short: String = hash.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
        let link = links.join(short);
        if std::fs::read_link(&link).ok().as_deref() != Some(folder) {
            let _ = std::fs::remove_file(&link);
            match std::os::unix::fs::symlink(folder, &link) {
                Ok(()) => {}
                // Another process made the same link just now.
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        Ok(link.join(name).to_string_lossy().into_owned().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Paths;

    #[tokio::test]
    async fn round_trip_and_single_listener() {
        let home = std::env::temp_dir().join(format!("octet-ipc-{}", crate::new_id()));
        std::fs::create_dir_all(&home).unwrap();
        let addr = Paths::at(&home).socket();

        let mut listener = Listener::bind(&addr).unwrap();
        assert_eq!(Listener::bind(&addr).err().map(|e| e.kind()), Some(io::ErrorKind::AddrInUse));

        let server = tokio::spawn(async move {
            // The failed second bind above may have left a probe connection
            // that closes without saying anything; skip those.
            loop {
                let mut conn = listener.accept().await.unwrap();
                let Some(got) = conn.reader.read::<serde_json::Value>().await.unwrap() else { continue };
                conn.writer.write(&serde_json::json!({ "echo": got.unwrap() })).await.unwrap();
                break;
            }
        });

        let mut client = connect(&addr).await.unwrap();
        client.writer.write(&serde_json::json!({ "n": 1 })).await.unwrap();
        let reply: serde_json::Value = client.reader.read().await.unwrap().unwrap().unwrap();
        assert_eq!(reply["echo"]["n"], 1);
        server.await.unwrap();
        // The server side is gone now: reading reports a clean end.
        assert!(client.reader.line().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn connect_to_nothing_is_absent() {
        let addr = Paths::at(std::env::temp_dir().join(format!("octet-none-{}", crate::new_id()))).socket();
        let err = connect(&addr).await.err().unwrap();
        assert!(is_absent(&err), "{err:?}");
    }
}
