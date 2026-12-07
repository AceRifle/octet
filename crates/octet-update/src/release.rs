//! Looking up and downloading releases from GitHub.
//!
//! Public releases need no token; an optional token may still be passed when
//! checking a custom or rate-limited endpoint.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};

use crate::{
    asset_name, install, is_newer, DEFAULT_REPO, DESKTOP_ASSET, DESKTOP_TARGET, RELEASE_PUBLIC_KEY, TARGET,
};

const USER_AGENT: &str = "octet-updater";

/// GitHub could not be reached, or a download from it broke off: a failure
/// that may mend by itself in minutes (unlike a refused token or a release
/// without the file). Said as the words it carries.
#[derive(Debug)]
pub struct Unreachable(pub String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreachable {}

/// Whether `err` (from [`Source`]) may mend by itself: [`Unreachable`].
pub fn unreachable(err: &anyhow::Error) -> bool {
    err.downcast_ref::<Unreachable>().is_some()
}

/// A download that did not work: a refusal (4xx) stays; anything else (no
/// connection, GitHub's own trouble) may mend.
fn download_error(name: &str, err: ureq::Error) -> anyhow::Error {
    let said = format!("could not download {name}: {err}");
    match err {
        ureq::Error::Status(code, _) if code < 500 => anyhow!(said),
        _ => Unreachable(said).into(),
    }
}
const CHECK_EVERY_HOURS: i64 = 6;

#[derive(Deserialize, Clone, Debug)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Asset {
    pub name: String,
    /// API address of the file (works for private repositories).
    pub url: String,
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag_name.trim_start_matches('v')
    }
}

pub struct Source {
    pub repo: String,
    pub api: String,
    pub token: Option<String>,
}

impl Source {
    pub fn new(token: Option<String>) -> Self {
        Self {
            repo: std::env::var("OCTET_UPDATE_REPO").unwrap_or_else(|_| DEFAULT_REPO.to_string()),
            api: std::env::var("OCTET_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".to_string()),
            token: token.filter(|t| !t.trim().is_empty()),
        }
    }

    fn get(&self, url: &str, accept: &str) -> ureq::Request {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .build();
        let mut request = agent
            .get(url)
            .set("User-Agent", USER_AGENT)
            .set("Accept", accept)
            .set("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            request = request.set("Authorization", &format!("Bearer {}", token.trim()));
        }
        request
    }

    /// The newest published release.
    pub fn latest(&self) -> Result<Release> {
        let url = format!("{}/repos/{}/releases/latest", self.api, self.repo);
        match self.get(&url, "application/vnd.github+json").call() {
            Ok(response) => response.into_json().map_err(|err| Unreachable(err.to_string()).into()),
            Err(ureq::Error::Status(404, _)) => bail!("no release has been published yet"),
            Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) if self.token.is_some() => {
                bail!("GitHub refused the access token.")
            }
            Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) => {
                bail!("GitHub refused the request (rate limit reached — try again shortly).")
            }
            Err(err) => Err(Unreachable(format!("could not reach GitHub: {err}")).into()),
        }
    }

    /// Download a file of a release to `dest` (created or replaced).
    pub fn download(&self, asset: &Asset, dest: &Path) -> Result<()> {
        let response = self
            .get(&asset.url, "application/octet-stream")
            .call()
            .map_err(|err| download_error(&asset.name, err))?;
        let mut file = std::fs::File::create(dest)?;
        // (Mostly the line breaking off in the middle.)
        std::io::copy(&mut response.into_reader(), &mut file).map_err(|err| Unreachable(err.to_string()))?;
        Ok(())
    }

    /// A small file of a release (a `.sig`), as text.
    pub fn download_text(&self, asset: &Asset) -> Result<String> {
        let response = self
            .get(&asset.url, "application/octet-stream")
            .call()
            .map_err(|err| download_error(&asset.name, err))?;
        Ok(response.into_string().map_err(|err| Unreachable(err.to_string()))?)
    }

    /// Download `release` for this platform, verify it and install it side by
    /// side. Returns the installed program. Where the desktop app is
    /// installed, the app is brought up to date along with it.
    pub fn download_and_install(&self, paths: &Paths, release: &Release) -> Result<PathBuf> {
        self.download_and_install_with_key(paths, release, &public_key())
    }

    /// As [`Source::download_and_install`], verifying signatures against
    /// `public_key`.
    pub fn download_and_install_with_key(
        &self,
        paths: &Paths,
        release: &Release,
        public_key: &str,
    ) -> Result<PathBuf> {
        let has_desktop = release.assets.iter().any(|asset| asset.name == DESKTOP_ASSET);
        if install::desktop_installed(paths) && has_desktop {
            return self.download_and_run_setup(paths, release, public_key).context("update not installed");
        }
        let name = asset_name(TARGET);
        let find = |wanted: &str| {
            release
                .assets
                .iter()
                .find(|a| a.name == wanted)
                .ok_or_else(|| anyhow!("release {} has no file named {wanted}", release.tag_name))
        };
        let binary = find(&name)?;
        let signature = self.download_text(find(&format!("{name}.sig"))?)?;

        let staging = paths.versions_dir().join(format!("download-{}", octet_core::new_id()));
        std::fs::create_dir_all(paths.versions_dir())?;
        let result = self.download(binary, &staging).and_then(|_| {
            install::install_verified(paths, release.version(), &staging, &signature, public_key, TARGET)
        });
        let _ = std::fs::remove_file(&staging);
        result.context("update not installed")
    }

    /// The desktop app's file installs everything itself (the app and the
    /// `octet` program inside it): download it, check its signature, run it.
    fn download_and_run_setup(&self, paths: &Paths, release: &Release, public_key: &str) -> Result<PathBuf> {
        let find = |wanted: &str| {
            release
                .assets
                .iter()
                .find(|a| a.name == wanted)
                .ok_or_else(|| anyhow!("release {} has no file named {wanted}", release.tag_name))
        };
        let setup = find(DESKTOP_ASSET)?;
        let signature = self.download_text(find(&format!("{DESKTOP_ASSET}.sig"))?)?;
        std::fs::create_dir_all(paths.versions_dir())?;
        let is_tar_gz = DESKTOP_ASSET.ends_with(".tar.gz");
        let staging = paths.versions_dir().join(if is_tar_gz {
            format!("setup-{}.tar.gz", octet_core::new_id())
        } else {
            format!("setup-{}.exe", octet_core::new_id())
        });
        let unpack_dir =
            is_tar_gz.then(|| paths.versions_dir().join(format!("setup-{}", octet_core::new_id())));
        let result = self.download(setup, &staging).and_then(|_| {
            crate::sign::verify_release_file(
                public_key,
                &staging,
                release.version(),
                DESKTOP_TARGET,
                &signature,
            )?;
            if let Some(dir) = &unpack_dir {
                std::fs::create_dir_all(dir)?;
                let mut tar = std::process::Command::new("tar");
                tar.args(["-xzf"]).arg(&staging).arg("-C").arg(dir);
                octet_core::proc::own_group(&mut tar);
                let status = tar.status().context("could not unpack macOS app update")?;
                if !status.success() {
                    bail!("could not unpack macOS app update ({status})");
                }
                let binary = dir.join("Octet.app").join("Contents").join("MacOS").join("octet-desktop");
                run_setup(paths, &binary)
            } else {
                run_setup(paths, &staging)
            }
        });
        let _ = std::fs::remove_file(&staging);
        if let Some(dir) = unpack_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
        result?;
        Ok(paths.version_dir(release.version()).join(octet_core::proc::binary_name()))
    }
}

/// The key release files are checked against. Fixed in a released Octet;
/// only a debug build may be told to trust another key (for automated tests).
pub fn public_key() -> String {
    if cfg!(debug_assertions) {
        if let Ok(key) = std::env::var("OCTET_UPDATE_PUBLIC_KEY") {
            if !key.trim().is_empty() {
                return key;
            }
        }
    }
    RELEASE_PUBLIC_KEY.to_string()
}

/// Run a desktop app file that has been checked, telling it to install
/// itself without opening a window.
fn run_setup(paths: &Paths, setup: &Path) -> Result<()> {
    let mut command = std::process::Command::new(setup);
    command.args(["__setup", "--quiet"]).env("OCTET_HOME", paths.root());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let status = command.status().with_context(|| format!("could not run {}", setup.display()))?;
    if !status.success() {
        bail!("the new version could not set itself up ({status})");
    }
    Ok(())
}

/// Result of the periodic background check, remembered between runs.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CheckState {
    #[serde(default)]
    pub checked_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub latest: Option<String>,
}

fn check_file(paths: &Paths) -> PathBuf {
    paths.root().join("update-check.json")
}

pub fn load_check(paths: &Paths) -> CheckState {
    std::fs::read(check_file(paths))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// A newer version than the running one, if the last check found one.
pub fn known_update(paths: &Paths) -> Option<String> {
    load_check(paths).latest.filter(|latest| is_newer(latest, octet_core::version()))
}

/// Record the outcome of an update check in `update-check.json`.
pub fn save_check(paths: &Paths, latest: &str) {
    let fresh = CheckState { checked_at: Some(Utc::now()), latest: Some(latest.to_string()) };
    if let Ok(bytes) = serde_json::to_vec(&fresh) {
        let _ = std::fs::write(check_file(paths), bytes);
    }
}

/// Ask GitHub at most every few hours; otherwise answer from the last check.
/// Never fails loudly: an update check must not get in the way of work.
pub fn check_if_due(paths: &Paths, source: &Source) -> Option<String> {
    let state = load_check(paths);
    let due = state
        .checked_at
        .map(|at| Utc::now() - at > chrono::Duration::hours(CHECK_EVERY_HOURS))
        .unwrap_or(true);
    if due {
        if let Ok(release) = source.latest() {
            save_check(paths, release.version());
        }
    }
    known_update(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn serve_files(files: Vec<(String, Vec<u8>)>) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("");
                let body = files.iter().find(|(p, _)| p == path).map(|(_, b)| b.as_slice());
                match body {
                    Some(bytes) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(bytes);
                    }
                    None => {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    }
                }
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn downloads_verifies_and_refuses_bad_signature_against_stand_in() {
        let root = std::env::temp_dir().join(format!("octet-rel-{}", octet_core::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths::at(root.clone());
        let (secret, public) = sign::generate_keypair();
        let (_, other_public) = sign::generate_keypair();

        let payload = b"new-octet-binary".to_vec();
        let tmp = root.join("payload");
        std::fs::write(&tmp, &payload).unwrap();
        let sig = sign::sign_release_file(&secret, &tmp, "9.9.9", TARGET).unwrap();
        let _ = std::fs::remove_file(&tmp);

        let name = asset_name(TARGET);
        let (base, _server) = serve_files(vec![
            (format!("/files/{name}"), payload.clone()),
            (format!("/files/{name}.sig"), sig.into_bytes()),
        ]);
        let release = Release {
            tag_name: "v9.9.9".into(),
            body: None,
            assets: vec![
                Asset { name: name.clone(), url: format!("{base}/files/{name}") },
                Asset { name: format!("{name}.sig"), url: format!("{base}/files/{name}.sig") },
            ],
        };
        let source = Source { repo: "octet/test".into(), api: base, token: None };

        // Wrong key is refused and nothing is installed.
        assert!(source.download_and_install_with_key(&paths, &release, &other_public).is_err());
        assert_eq!(octet_core::proc::current_version(&paths), None);

        // Matching key verifies and installs side-by-side.
        let installed = source.download_and_install_with_key(&paths, &release, &public).unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), payload);
        assert_eq!(octet_core::proc::current_version(&paths).as_deref(), Some("9.9.9"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
