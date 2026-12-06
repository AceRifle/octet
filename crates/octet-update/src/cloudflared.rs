//! Octet's own copy of Cloudflare's `cloudflared`, for `octet connect
//! publish`.
//!
//! One version is pinned, with the size and SHA-256 of its file for each
//! kind of computer Octet runs on ([`PINNED`]); nothing else is ever run.
//! It is fetched from GitHub's release page of `cloudflare/cloudflared`,
//! which answers with a redirect to GitHub's download server
//! ([`HOP`]): exactly that one hop is followed, and no other. The file must
//! be exactly the pinned size and have the pinned SHA-256, or nothing is
//! kept. It lives at `<home>/connect/cloudflare/cloudflared(.exe)`
//! ([`program`]), which `uninstall` counts as part of the program.
//!
//! Moving the pin (once a year at least, since Cloudflare supports only
//! about a year of releases): take the new version's three files from the
//! release, compute each one's SHA-256 and size yourself, and compare the
//! hash with the three places Cloudflare and GitHub publish it. The release
//! has no checksum or signature files of its own. The three places are:
//! - the release notes' "SHA256 Checksums" block;
//! - the GitHub API's `digest` field of each asset (`sha256:…`, from
//!   `GET /repos/cloudflare/cloudflared/releases/tags/<version>`);
//! - the `checksum` in the JSON answer of Cloudflare's update service,
//!   `https://update.argotunnel.com/?os=<os>&arch=<arch>&clientVersion=<older>&version=<version>`.
//!
//! All three must agree. Then put the version, sizes and hashes below, and
//! check that the download still takes exactly one redirect, to [`HOP`].

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use sha2::{Digest, Sha256};

/// The version of `cloudflared` Octet runs.
pub const VERSION: &str = "2026.10.7";

/// Where GitHub's release page sends a download, and the only place a
/// download is taken from.
pub const HOP: &str = "https://release-assets.githubusercontent.com/";

/// One pinned file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pinned {
    /// `std::env::consts::OS` and `ARCH` of the computers it is for.
    pub os: &'static str,
    pub arch: &'static str,
    /// Its name at the release.
    pub file: &'static str,
    /// Expected size and SHA-256 of the downloaded release asset.
    pub bytes: u64,
    pub sha256: &'static str,
    /// On macOS, Cloudflare ships a `.tgz` archive holding `cloudflared`.
    /// When `Some`, `bytes`/`sha256` verify the `.tgz` and this tuple verifies
    /// the extracted `cloudflared` binary inside it.
    pub archive_binary: Option<(u64, &'static str)>,
}

/// The pinned files, one for each kind of computer Octet runs on.
pub const PINNED: [Pinned; 5] = [
    Pinned {
        os: "linux",
        arch: "x86_64",
        file: "cloudflared-linux-amd64",
        bytes: 40_274_445,
        sha256: "1f99fb518b83dec2ba8d870a7cc991d82a77e6196295a3d2754ba17ab9f91872",
        archive_binary: None,
    },
    Pinned {
        os: "linux",
        arch: "aarch64",
        file: "cloudflared-linux-arm64",
        bytes: 37_667_293,
        sha256: "3df43aedc9ff291d1735b5cb576cb97e0b157488796db2e32b28aecabb445775",
        archive_binary: None,
    },
    Pinned {
        os: "windows",
        arch: "x86_64",
        file: "cloudflared-windows-amd64.exe",
        bytes: 55_390_512,
        sha256: "2493dbc168923bb3e59e5e7716f71deced92992eea9acd6e9d74f84ac7751343",
        archive_binary: None,
    },
    Pinned {
        os: "macos",
        arch: "aarch64",
        file: "cloudflared-darwin-arm64.tgz",
        bytes: 19_847_161,
        sha256: "3586ccf397e98e5f437e60e7c307ca6ac463e110580503af8bb8e6f9ebf831bd",
        archive_binary: Some((
            39_487_168,
            "2136431d5eb467bf447d2ee514b713e192719b143aec1d9e09bf7dc290d5bb12",
        )),
    },
    Pinned {
        os: "macos",
        arch: "x86_64",
        file: "cloudflared-darwin-amd64.tgz",
        bytes: 21_834_416,
        sha256: "02f3edfd87684dd5b705607688e4eb4b323f6e777b81e7b3a85af556aa356848",
        archive_binary: Some((
            42_430_512,
            "5c55e77da7012cebca19170357e196176c48c9647cc2ead404702fa125ddbd86",
        )),
    },
];

/// Expected size and SHA-256 of the `cloudflared` binary extracted from a `.tgz` archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    pub binary_bytes: u64,
    pub binary_sha256: String,
}

/// What there is to fetch for this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The release page's address of the file.
    pub url: String,
    /// What the one redirect must lead to (the start of an address).
    pub hop: String,
    pub bytes: u64,
    pub sha256: String,
    pub version: String,
    /// When `Some`, the downloaded file is a `.tgz` archive holding `cloudflared`.
    pub archive: Option<Archive>,
}

/// The sentence for a computer there is no pinned file for.
pub fn not_here() -> String {
    format!(
        "Publishing Connect under a name of your own is not available on this kind of computer ({} on {}). \
         It works on Windows (x86-64), macOS (Apple Silicon and Intel) and Linux (x86-64 and ARM64).",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// The pinned file for this computer, if there is one.
pub fn pinned() -> Option<&'static Pinned> {
    PINNED.iter().find(|pinned| pinned.os == std::env::consts::OS && pinned.arch == std::env::consts::ARCH)
}

/// What to fetch here, or the sentence that publishing is not available
/// on this computer.
pub fn plan() -> Result<Plan> {
    let pinned = pinned().ok_or_else(|| anyhow!(not_here()))?;
    let mut plan = Plan {
        url: format!("https://github.com/cloudflare/cloudflared/releases/download/{VERSION}/{}", pinned.file),
        hop: HOP.to_string(),
        bytes: pinned.bytes,
        sha256: pinned.sha256.to_string(),
        version: VERSION.to_string(),
        archive: pinned.archive_binary.map(|(binary_bytes, binary_sha256)| Archive {
            binary_bytes,
            binary_sha256: binary_sha256.to_string(),
        }),
    };
    stand_in(&mut plan);
    Ok(plan)
}

/// The tests' stand-ins for the address, the hop, the checksum and the
/// size. **A release build never reads these variables**: this function
/// is not compiled into one (the one below is).
#[cfg(debug_assertions)]
fn stand_in(plan: &mut Plan) {
    let var =
        |name: &str| std::env::var(name).ok().map(|value| value.trim().to_string()).filter(|v| !v.is_empty());
    let mut overridden = false;
    if let Some(url) = var("OCTET_CLOUDFLARED_DOWNLOAD_URL") {
        plan.url = url;
        overridden = true;
    }
    if let Some(hop) = var("OCTET_CLOUDFLARED_DOWNLOAD_HOP") {
        plan.hop = hop;
    }
    if let Some(sha256) = var("OCTET_CLOUDFLARED_DOWNLOAD_SHA256") {
        plan.sha256 = sha256.to_ascii_lowercase();
        overridden = true;
    }
    if let Some(bytes) = var("OCTET_CLOUDFLARED_DOWNLOAD_SIZE").and_then(|bytes| bytes.parse().ok()) {
        plan.bytes = bytes;
        overridden = true;
    }
    if overridden {
        plan.archive = None;
    }
}

#[cfg(not(debug_assertions))]
fn stand_in(_plan: &mut Plan) {}

/// The file name of the program on this computer.
pub fn program_name() -> &'static str {
    if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    }
}

/// `<home>/connect/cloudflare`: the program, its own home folder, and the
/// files of what is published.
pub fn folder(home: &Path) -> PathBuf {
    home.join("connect").join("cloudflare")
}

/// Where Octet keeps its copy of the program.
pub fn program(home: &Path) -> PathBuf {
    folder(home).join(program_name())
}

/// True when `path` is the file the plan names: its size and its SHA-256.
pub fn is_pinned(path: &Path, plan: &Plan) -> bool {
    let (expected_bytes, expected_sha256) = match &plan.archive {
        Some(archive) => (archive.binary_bytes, archive.binary_sha256.as_str()),
        None => (plan.bytes, plan.sha256.as_str()),
    };
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() || meta.len() != expected_bytes {
        return false;
    }
    let Ok(mut file) = File::open(path) else { return false };
    let mut hash = Sha256::new();
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => hash.update(&chunk[..read]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    hex(&hash.finalize()) == expected_sha256
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

const NOTHING_KEPT: &str = "Nothing was kept.";

fn unreachable() -> anyhow::Error {
    anyhow!("GitHub cannot be reached from this computer right now, so cloudflared was not fetched. Try again later. {NOTHING_KEPT}")
}

fn not_expected() -> anyhow::Error {
    anyhow!(
        "What GitHub sent is not the cloudflared {VERSION} Octet expects (its size or checksum is different), \
         so it was thrown away. Try again later; if it keeps happening, this version of Octet needs an update."
    )
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent("octet")
        .build()
}

/// Fetch the file the plan names to `dest` (its folder is made). Either it
/// is there afterwards, exactly as pinned and able to run, or nothing is.
pub fn fetch(plan: &Plan, dest: &Path) -> Result<()> {
    if let Some(folder) = dest.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = dest.with_extension("part");
    let unpacked = dest.with_extension("bin.part");
    let fetched = receive(plan, &part).and_then(|sha256| {
        if sha256 != plan.sha256 {
            return Err(not_expected());
        }
        let ready = if let Some(archive) = &plan.archive {
            extract_cloudflared_from_tgz(&part, &unpacked, archive)?;
            let _ = std::fs::remove_file(&part);
            &unpacked
        } else {
            &part
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(ready, std::fs::Permissions::from_mode(0o755))?;
        }
        std::fs::rename(ready, dest)?;
        Ok(())
    });
    if fetched.is_err() {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&unpacked);
    }
    fetched
}

/// Extract the single `cloudflared` regular file from a verified `.tgz`
/// archive into `dest`, checking its exact size and SHA-256 on the way.
fn extract_cloudflared_from_tgz(tgz: &Path, dest: &Path, archive: &Archive) -> Result<()> {
    let file = File::open(tgz)?;
    let mut reader = flate2::read::GzDecoder::new(file);
    let mut header = [0u8; 512];
    loop {
        if !read_full_block(&mut reader, &mut header)? || header.iter().all(|&b| b == 0) {
            return Err(not_expected());
        }
        let name = tar_cstr(&header[0..100]);
        let prefix = tar_cstr(&header[345..500]);
        let full_name = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        let clean = full_name.trim_start_matches("./");
        let size = tar_octal(&header[124..136]).ok_or_else(not_expected)?;
        let kind = header[156];
        let is_regular = kind == 0 || kind == b'0';
        if is_regular && clean == "cloudflared" {
            if size != archive.binary_bytes {
                return Err(not_expected());
            }
            let mut out = File::create(dest)?;
            let mut hash = Sha256::new();
            let mut remaining = size;
            let mut buf = vec![0u8; 256 * 1024];
            while remaining > 0 {
                let want = (remaining as usize).min(buf.len());
                let read = reader.read(&mut buf[..want])?;
                if read == 0 {
                    return Err(not_expected());
                }
                hash.update(&buf[..read]);
                out.write_all(&buf[..read])?;
                remaining -= read as u64;
            }
            out.flush()?;
            if hex(&hash.finalize()) != archive.binary_sha256 {
                return Err(not_expected());
            }
            return Ok(());
        }
        // Skip non-matching entry data + 512-byte padding.
        let padded = size.checked_add(511).ok_or_else(not_expected)? / 512 * 512;
        io::copy(&mut Read::by_ref(&mut reader).take(padded), &mut io::sink())?;
    }
}

fn read_full_block<R: Read>(reader: &mut R, buf: &mut [u8; 512]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

fn tar_cstr(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}

fn tar_octal(bytes: &[u8]) -> Option<u64> {
    let text = tar_cstr(bytes).trim_matches([' ', '\0']);
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

/// The release page's one redirect, then the file into `file`, refusing
/// more than `plan.bytes`; the SHA-256 of what arrived.
fn receive(plan: &Plan, file: &Path) -> Result<String> {
    let agent = agent();
    let location = match agent.get(&plan.url).call() {
        Ok(response) if (300..400).contains(&response.status()) => response.header("Location").map(str::to_string),
        Err(ureq::Error::Status(code, response)) if (300..400).contains(&code) => {
            response.header("Location").map(str::to_string)
        }
        Ok(_) => bail!("GitHub did not send cloudflared on to its download server as it always does, so nothing was fetched. {NOTHING_KEPT}"),
        Err(ureq::Error::Status(403 | 404 | 410, _)) => bail!(
            "cloudflared {VERSION} is not at GitHub any more. This version of Octet needs an update to publish Connect."
        ),
        Err(ureq::Error::Status(code, _)) => {
            bail!("GitHub refused to send cloudflared (answer {code}). Try again later. {NOTHING_KEPT}")
        }
        Err(ureq::Error::Transport(_)) => return Err(unreachable()),
    };
    let Some(location) = location.filter(|location| location.starts_with(&plan.hop)) else {
        bail!("GitHub sent the download of cloudflared somewhere Octet does not fetch from, so nothing was fetched. {NOTHING_KEPT}");
    };
    let response = match agent.get(&location).call() {
        Ok(response) if response.status() == 200 => response,
        Ok(_) | Err(ureq::Error::Status(300..=399, _)) => bail!(
            "GitHub's download server sent cloudflared on somewhere else, which Octet does not follow. {NOTHING_KEPT}"
        ),
        Err(ureq::Error::Status(code, _)) => {
            bail!("GitHub's download server refused to send cloudflared (answer {code}). Try again later. {NOTHING_KEPT}")
        }
        Err(ureq::Error::Transport(_)) => return Err(unreachable()),
    };
    if let Some(length) =
        response.header("Content-Length").and_then(|length| length.trim().parse::<u64>().ok())
    {
        if length != plan.bytes {
            return Err(not_expected());
        }
    }
    let mut output = File::create(file)?;
    let mut body = response.into_reader();
    let mut hash = Sha256::new();
    let mut chunk = vec![0u8; 256 * 1024];
    let mut have = 0u64;
    loop {
        let read = match body.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => bail!("The download of cloudflared stopped half-way. Try again. {NOTHING_KEPT}"),
        };
        have += read as u64;
        if have > plan.bytes {
            return Err(not_expected());
        }
        hash.update(&chunk[..read]);
        output.write_all(&chunk[..read])?;
    }
    output.flush()?;
    if have < plan.bytes {
        bail!("The download of cloudflared stopped half-way. Try again. {NOTHING_KEPT}");
    }
    Ok(hex(&hash.finalize()))
}

/// A web server on this computer for tests (here and in the crates that
/// build on this one): a release page that redirects, and a download
/// server behind it.
#[cfg(any(test, debug_assertions))]
pub mod testing {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// How the two servers answer.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Serves {
        /// The release page redirects to the download server, which sends
        /// the file.
        Right,
        /// The download server sends more than the file (and says so).
        TooLong,
        /// The download server sends more than the file, without saying a
        /// length.
        TooLongUnsaid,
        /// The release page redirects to another place than the hop.
        OtherHost,
        /// The download server redirects once more.
        TwoHops,
        /// The release page sends the file itself.
        NoHop,
    }

    /// The servers, and the paths they were asked for.
    pub struct Server {
        /// The release page's address of the file.
        pub url: String,
        /// The start of the download server's addresses.
        pub hop: String,
        pub asked: Arc<Mutex<Vec<String>>>,
    }

    /// Serve `content` until the test ends.
    pub fn serve(content: Vec<u8>, serves: Serves) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let server = Server {
            url: format!("{base}/release/cloudflared"),
            hop: format!("{base}/assets/"),
            asked: asked.clone(),
        };
        let hop = server.hop.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (content, hop, asked) = (content.clone(), hop.clone(), asked.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &content, serves, &hop, &asked);
                });
            }
        });
        server
    }

    /// One answer. The request is read through the stream itself, never a
    /// `try_clone` of it: on Windows that copy is a handle every program
    /// the test starts meanwhile inherits, and the end of such a program
    /// (killed or not) resets the connection, half-way through the file.
    fn answer(
        stream: TcpStream,
        content: &[u8],
        serves: Serves,
        hop: &str,
        asked: &Mutex<Vec<String>>,
    ) -> std::io::Result<()> {
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
        }
        let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
        asked.lock().unwrap().push(path.clone());
        let head = |status: &str, length: Option<usize>, extra: &str| {
            let length = length.map(|length| format!("Content-Length: {length}\r\n")).unwrap_or_default();
            format!("HTTP/1.1 {status}\r\n{length}Connection: close\r\n{extra}\r\n")
        };
        let redirect = |to: &str| head("302 Found", Some(0), &format!("Location: {to}\r\n"));
        let file = || -> Vec<u8> {
            let mut out = head("200 OK", Some(content.len()), "").into_bytes();
            out.extend_from_slice(content);
            out
        };
        let reply: Vec<u8> = if path.starts_with("/release/") {
            match serves {
                Serves::OtherHost => redirect("http://127.0.0.1:1/assets/cloudflared").into_bytes(),
                Serves::NoHop => file(),
                _ => redirect(&format!("{hop}cloudflared?sig=x")).into_bytes(),
            }
        } else {
            match serves {
                Serves::TwoHops => redirect(&format!("{hop}again")).into_bytes(),
                Serves::TooLong => {
                    let mut out = head("200 OK", Some(content.len() + 1), "").into_bytes();
                    out.extend_from_slice(content);
                    out.push(0);
                    out
                }
                Serves::TooLongUnsaid => {
                    let mut out = head("200 OK", None, "").into_bytes();
                    out.extend_from_slice(content);
                    out.extend_from_slice(b"more");
                    out
                }
                _ => file(),
            }
        };
        (&stream).write_all(&reply)?;
        (&stream).flush()?;
        // The end, in order: nothing more is sent, and the client closes
        // first (or a moment passes), so nothing it has not read is lost.
        stream.shutdown(Shutdown::Write)?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut rest = [0u8; 1024];
        while matches!((&stream).read(&mut rest), Ok(read) if read > 0) {}
        Ok(())
    }

    /// The SHA-256 of `bytes`, in hex.
    pub fn sha256(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{self, Serves};
    use super::*;

    fn plan_for(server: &testing::Server, content: &[u8]) -> Plan {
        Plan {
            url: server.url.clone(),
            hop: server.hop.clone(),
            bytes: content.len() as u64,
            sha256: testing::sha256(content),
            version: VERSION.into(),
            archive: None,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-cloudflared-{name}-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_computer_octet_runs_on_has_a_pinned_file() {
        for (os, arch) in [
            ("windows", "x86_64"),
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("macos", "aarch64"),
            ("macos", "x86_64"),
        ] {
            assert!(PINNED.iter().any(|pinned| pinned.os == os && pinned.arch == arch), "{os} {arch}");
        }
        for pinned in PINNED {
            assert_eq!(pinned.sha256.len(), 64);
            assert!(pinned.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            if let Some((bin_bytes, bin_sha)) = pinned.archive_binary {
                assert!(bin_bytes > 0);
                assert_eq!(bin_sha.len(), 64);
                assert!(bin_sha.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            }
        }
        assert!(not_here().contains("not available on this kind of computer"));
        assert!(HOP.starts_with("https://"));
    }

    #[test]
    fn macos_tgz_archive_is_verified_and_unpacked() {
        let binary = b"#!/bin/sh\necho cloudflared-mac\n".repeat(40);
        // Build a minimal USTAR tar holding `cloudflared`, gzipped.
        let mut tar = Vec::new();
        let mut header = [0u8; 512];
        header[..11].copy_from_slice(b"cloudflared");
        header[100..107].copy_from_slice(b"0000755");
        let size_oct = format!("{:011o}", binary.len());
        header[124..135].copy_from_slice(size_oct.as_bytes());
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
        let sum_oct = format!("{sum:06o}\0 ");
        header[148..156].copy_from_slice(sum_oct.as_bytes());
        tar.extend_from_slice(&header);
        tar.extend_from_slice(&binary);
        let pad = (512 - (binary.len() % 512)) % 512;
        tar.resize(tar.len() + pad + 1024, 0);

        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&tar).unwrap();
        let tgz = enc.finish().unwrap();

        let server = testing::serve(tgz.clone(), Serves::Right);
        let dir = scratch("tgz");
        let dest = dir.join("cloudflared");
        let plan = Plan {
            url: server.url.clone(),
            hop: server.hop.clone(),
            bytes: tgz.len() as u64,
            sha256: testing::sha256(&tgz),
            version: VERSION.into(),
            archive: Some(Archive {
                binary_bytes: binary.len() as u64,
                binary_sha256: testing::sha256(&binary),
            }),
        };
        fetch(&plan, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), binary);
        assert!(is_pinned(&dest, &plan));

        // Wrong inner binary hash leaves nothing behind.
        let dir_bad = scratch("tgz-bad");
        let bad_plan = Plan {
            archive: Some(Archive { binary_bytes: binary.len() as u64, binary_sha256: "0".repeat(64) }),
            ..plan
        };
        assert!(fetch(&bad_plan, &dir_bad.join("cloudflared")).is_err());
        assert_eq!(std::fs::read_dir(&dir_bad).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir_bad);
    }

    #[test]
    fn the_right_file_through_one_hop_is_kept() {
        let content = b"#!/bin/sh\necho cloudflared\n".repeat(1000);
        let server = testing::serve(content.clone(), Serves::Right);
        let dir = scratch("right");
        let dest = dir.join(program_name());
        let plan = plan_for(&server, &content);
        fetch(&plan, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), content);
        assert!(is_pinned(&dest, &plan));
        assert_eq!(server.asked.lock().unwrap().len(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o755);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn anything_else_leaves_nothing() {
        let content = b"cloudflared".repeat(500);
        for (serves, wrong_hash, says) in [
            (Serves::Right, true, "not the cloudflared"),
            (Serves::TooLong, false, "not the cloudflared"),
            (Serves::TooLongUnsaid, false, "not the cloudflared"),
            (Serves::OtherHost, false, "somewhere Octet does not fetch from"),
            (Serves::TwoHops, false, "which Octet does not follow"),
            (Serves::NoHop, false, "did not send cloudflared on"),
        ] {
            let server = testing::serve(content.clone(), serves);
            let dir = scratch("wrong");
            let dest = dir.join(program_name());
            let mut plan = plan_for(&server, &content);
            if wrong_hash {
                plan.sha256 = testing::sha256(b"something else");
            }
            let err = fetch(&plan, &dest).unwrap_err().to_string();
            assert!(err.contains(says), "{serves:?}: {err}");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "{serves:?} left something");
            if serves == Serves::OtherHost {
                // The other host is never asked.
                assert_eq!(server.asked.lock().unwrap().len(), 1);
            }
            if serves == Serves::TwoHops {
                assert_eq!(server.asked.lock().unwrap().len(), 2);
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Programs the test starts while files are sent take nothing of the
    /// connections along. (On Windows the server's copy of a socket used to
    /// be inherited by every program started meanwhile, and the end of such
    /// a program reset the connection: "stopped half-way", now and then.)
    #[test]
    fn programs_started_meanwhile_do_not_cut_a_download() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        let content: Vec<u8> = (0..4_000_000u32).map(|i| (i % 251) as u8).collect();
        let server = testing::serve(content.clone(), Serves::Right);
        let plan = Arc::new(plan_for(&server, &content));
        let failed = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(AtomicBool::new(false));
        let starter = {
            let done = done.clone();
            std::thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    let mut program = if cfg!(windows) {
                        let mut command = std::process::Command::new("cmd");
                        command.args(["/c", "exit"]);
                        command
                    } else {
                        std::process::Command::new("true")
                    };
                    let _ = program.status();
                }
            })
        };
        let fetchers: Vec<_> = (0..4)
            .map(|t| {
                let (plan, failed) = (plan.clone(), failed.clone());
                std::thread::spawn(move || {
                    for i in 0..20 {
                        let dir = scratch(&format!("meanwhile-{t}-{i}"));
                        if let Err(err) = fetch(&plan, &dir.join(program_name())) {
                            failed.lock().unwrap().push(format!("{err:#}"));
                        }
                        let _ = std::fs::remove_dir_all(dir);
                    }
                })
            })
            .collect();
        for fetcher in fetchers {
            fetcher.join().unwrap();
        }
        done.store(true, Ordering::SeqCst);
        starter.join().unwrap();
        let failed = failed.lock().unwrap();
        assert!(failed.is_empty(), "{} of 80 failed, first: {}", failed.len(), failed[0]);
    }

    #[test]
    fn nothing_answering_is_a_sentence() {
        // Port 1: the system never hands it out, and nothing listens
        // there. (A port bound and let go again may be another test's
        // by the time it is asked.)
        let url = "http://127.0.0.1:1/release/cloudflared".to_string();
        let dir = scratch("nowhere");
        let plan = Plan {
            url,
            hop: "http://127.0.0.1:1/".into(),
            bytes: 1,
            sha256: "0".repeat(64),
            version: VERSION.into(),
            archive: None,
        };
        let err = fetch(&plan, &dir.join(program_name())).unwrap_err().to_string();
        assert!(err.contains("GitHub cannot be reached"), "{err}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_of_another_size_or_content_is_not_the_pinned_one() {
        let dir = scratch("pinned");
        let path = dir.join("cloudflared");
        std::fs::write(&path, b"abc").unwrap();
        let plan = Plan {
            url: String::new(),
            hop: String::new(),
            bytes: 3,
            sha256: testing::sha256(b"abc"),
            version: VERSION.into(),
            archive: None,
        };
        assert!(is_pinned(&path, &plan));
        assert!(!is_pinned(&path, &Plan { bytes: 4, ..plan.clone() }));
        assert!(!is_pinned(&path, &Plan { sha256: testing::sha256(b"abd"), ..plan.clone() }));
        assert!(!is_pinned(&dir.join("none"), &plan));
        let _ = std::fs::remove_dir_all(dir);
    }
}
