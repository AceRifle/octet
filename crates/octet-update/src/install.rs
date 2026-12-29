//! Side-by-side installation.
//!
//! ```text
//! ~/.octet/bin/octet            stable launcher (what PATH points at)
//! ~/.octet/versions/0.1.0/octet one folder per installed version
//! ~/.octet/versions/0.2.0/octet
//! ~/.octet/versions/current     text file: "0.2.0"
//! ~/.octet/app/Octet.exe        the desktop app (Windows), one fixed place
//! ```
//!
//! Installing a version only adds a folder and rewrites the pointer. Programs
//! that are running keep using the files they started from.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use octet_core::paths::Paths;
use octet_core::proc::{binary_name, current_version};

use crate::sign;

/// Verify `file` and install it as `version`, making it the current version.
pub fn install_verified(
    paths: &Paths,
    version: &str,
    file: &Path,
    signature: &str,
    public_key: &str,
    target: &str,
) -> Result<PathBuf> {
    sign::verify_release_file(public_key, file, version, target, signature)?;
    install_unchecked(paths, version, file)
}

/// Install without a signature check. Only for a program the user built or
/// obtained themselves (first install, local development).
pub fn install_unchecked(paths: &Paths, version: &str, file: &Path) -> Result<PathBuf> {
    let version = version.trim_start_matches('v');
    let dir = paths.version_dir(version);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(binary_name());
    if !same_file(file, &dest) {
        let staging = dir.join(format!("{}.new", binary_name()));
        std::fs::copy(file, &staging).with_context(|| format!("cannot copy to {}", staging.display()))?;
        make_executable(&staging)?;
        replace(&staging, &dest)?;
    }
    ensure_launcher(paths, &dest)?;
    // Publish the new version only once both the versioned binary and the
    // stable launcher are in place on disk, so watchers (such as `octet __hub`)
    // never race with copying a large binary into `bin/octet`.
    set_current(paths, version)?;
    Ok(dest)
}

/// Point `current` at a version, atomically.
pub fn set_current(paths: &Paths, version: &str) -> Result<()> {
    std::fs::create_dir_all(paths.versions_dir())?;
    let pointer = paths.current_pointer();
    let staging = pointer.with_extension("new");
    std::fs::write(&staging, format!("{version}\n"))?;
    replace(&staging, &pointer)
}

/// Make sure the stable launcher exists. It is created once and afterwards
/// only refreshed when it can be replaced safely.
pub fn ensure_launcher(paths: &Paths, source: &Path) -> Result<()> {
    std::fs::create_dir_all(paths.bin_dir())?;
    let launcher = paths.bin_dir().join(binary_name());
    if launcher.exists() {
        return Ok(());
    }
    std::fs::copy(source, &launcher)?;
    make_executable(&launcher)
}

/// Remove installed versions other than the current one. A version still in
/// use on Windows cannot be deleted and is simply left for next time.
pub fn remove_old_versions(paths: &Paths, keep: &[String]) -> Vec<String> {
    let current = current_version(paths);
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(paths.versions_dir()) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_dir() || Some(&name) == current.as_ref() || keep.contains(&name) {
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            removed.push(name);
        }
    }
    removed
}

/// If this program is the stable launcher and a different version is marked
/// current, return that version's program so the caller can hand over to it.
pub fn launcher_target(paths: &Paths) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let me = me.canonicalize().unwrap_or(me);
    let bin_dir = paths.bin_dir();
    let bin_dir = bin_dir.canonicalize().unwrap_or(bin_dir);
    if me.parent() != Some(bin_dir.as_path()) {
        return None;
    }
    let version = current_version(paths)?;
    let target = paths.version_dir(&version).join(binary_name());
    target.is_file().then_some(target)
}

/// Put `from` in the place of `to`, also when `to` is a program that is
/// running right now.
pub fn replace(from: &Path, to: &Path) -> Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // Windows refuses to rename over a file that is in use; move the old one
    // aside first (allowed even while it runs).
    let aside = to.with_extension(format!("old-{}", octet_core::new_id()));
    let _ = std::fs::rename(to, &aside);
    std::fs::rename(from, to).with_context(|| format!("cannot write {}", to.display()))?;
    let _ = std::fs::remove_file(&aside);
    Ok(())
}

/// Whether the desktop app is installed on this computer.
pub fn desktop_installed(paths: &Paths) -> bool {
    cfg!(any(windows, target_os = "macos")) && paths.app_exe().is_file()
}

/// Put a copy of the desktop app (`file`) in its fixed place. Works while
/// the app is open: the open window keeps running from the file moved aside.
pub fn install_desktop(paths: &Paths, file: &Path) -> Result<PathBuf> {
    let dest = paths.app_exe();
    std::fs::create_dir_all(paths.app_dir())?;
    clear_leftovers(paths);
    if !same_file(file, &dest) {
        let staging = dest.with_extension("new");
        std::fs::copy(file, &staging).with_context(|| format!("cannot copy to {}", staging.display()))?;
        make_executable(&staging)?;
        replace(&staging, &dest)?;
    }
    Ok(dest)
}

/// Delete app files an earlier update moved aside, once nothing runs from
/// them any more.
pub fn clear_leftovers(paths: &Paths) {
    let Ok(entries) = std::fs::read_dir(paths.app_dir()) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().contains(".old-") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn on_path(dir: &Path) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    let wanted = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    std::env::split_paths(&path).any(|entry| entry.canonicalize().unwrap_or(entry) == wanted)
}

/// PowerShell that adds the folder named by `OCTET_BIN_DIR` to this user's
/// PATH, the supported way (no admin rights needed).
pub const ADD_TO_PATH_SCRIPT: &str = "$dir = $env:OCTET_BIN_DIR; \
    $path = [Environment]::GetEnvironmentVariable('Path', 'User'); \
    if (-not $path) { $path = '' }; \
    if (($path -split ';') -notcontains $dir) { \
      [Environment]::SetEnvironmentVariable('Path', ($path.TrimEnd(';') + ';' + $dir).TrimStart(';'), 'User') }";

/// Add a folder to this user's PATH, so `octet` works in any new terminal.
#[cfg(windows)]
pub fn add_to_path(dir: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ADD_TO_PATH_SCRIPT])
        .env("OCTET_BIN_DIR", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .context("could not run PowerShell")?;
    if !status.success() {
        anyhow::bail!("could not change your PATH; add {} to it by hand", dir.display());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn add_to_path(dir: &Path) -> Result<()> {
    use std::io::Write;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("cannot find your home folder"))?;
    let line = format!("\n# Octet\nexport PATH=\"{}:$PATH\"\n", dir.display());
    let mut changed = false;
    for name in [".bashrc", ".zshrc", ".profile"] {
        let file = home.join(name);
        // On macOS, zsh is the default shell; create `.zshrc` when missing.
        let create_if_missing = name == ".profile" || (cfg!(target_os = "macos") && name == ".zshrc");
        if !file.exists() && !create_if_missing {
            continue;
        }
        let already = std::fs::read_to_string(&file).unwrap_or_default().contains(&dir.display().to_string());
        if !already {
            std::fs::OpenOptions::new().create(true).append(true).open(&file)?.write_all(line.as_bytes())?;
        }
        changed = true;
    }
    if !changed {
        anyhow::bail!("could not find a shell profile; add {} to your PATH by hand", dir.display());
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Paths {
        let dir = std::env::temp_dir().join(format!("octet-install-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        Paths::at(dir)
    }

    #[test]
    fn installs_side_by_side_and_refuses_tampered() {
        let paths = home();
        let (secret, public) = sign::generate_keypair();
        let download = paths.root().join("download.bin");

        std::fs::write(&download, b"version one").unwrap();
        let sig = sign::sign_release_file(&secret, &download, "0.1.0", "t").unwrap();
        install_verified(&paths, "0.1.0", &download, &sig, &public, "t").unwrap();
        assert_eq!(current_version(&paths).as_deref(), Some("0.1.0"));

        std::fs::write(&download, b"version two").unwrap();
        let sig2 = sign::sign_release_file(&secret, &download, "0.2.0", "t").unwrap();
        install_verified(&paths, "v0.2.0", &download, &sig2, &public, "t").unwrap();
        assert_eq!(current_version(&paths).as_deref(), Some("0.2.0"));
        // The old version is untouched, so anything running from it carries on.
        assert_eq!(std::fs::read(paths.version_dir("0.1.0").join(binary_name())).unwrap(), b"version one");

        std::fs::write(&download, b"version three, modified in transit").unwrap();
        assert!(install_verified(&paths, "0.3.0", &download, &sig2, &public, "t").is_err());
        assert_eq!(current_version(&paths).as_deref(), Some("0.2.0"));
        assert!(!paths.version_dir("0.3.0").exists());

        assert_eq!(remove_old_versions(&paths, &[]), vec!["0.1.0".to_string()]);
        assert!(paths.bin_dir().join(binary_name()).is_file());
    }
}
