//! macOS: Seatbelt (`/usr/bin/sandbox-exec`). The helper replaces itself with
//! `sandbox-exec` running the command under a profile that allows reads while
//! restricting all file writes to the project's writable folders, the scratch
//! folder, and standard `/dev` devices.

#[cfg(target_os = "macos")]
use std::ffi::OsString;
use std::path::Path;

use crate::Walls;

#[cfg(target_os = "macos")]
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Standard devices under `/dev` that commands write to as a matter of course.
const DEVICES: [&str; 6] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/tty", "/dev/ptmx"];

#[cfg(target_os = "macos")]
pub fn available() -> Result<(), String> {
    if Path::new(SANDBOX_EXEC).is_file() {
        Ok(())
    } else {
        Err("This Mac does not have /usr/bin/sandbox-exec to hold commands to the project.".into())
    }
}

fn sbpl_escape(path: &Path) -> Result<String, String> {
    let text = path.to_str().ok_or_else(|| format!("the folder {} is not valid UTF-8", path.display()))?;
    if text.contains('\0') {
        return Err(format!("the folder {} contains a NUL byte", path.display()));
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            '\n' | '\r' => {
                return Err(format!("the folder {} contains a line break", path.display()));
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

/// Build the Seatbelt profile (SBPL) allowing reads everywhere the user can
/// read, while restricting writes strictly to `walls.writable`, `walls.scratch`,
/// and standard `/dev` devices.
pub(crate) fn profile(walls: &Walls) -> Result<String, String> {
    let mut out = String::from(
        "(version 1)\n\
         (allow default)\n\
         (deny file-write*)\n\
         (allow file-write*\n",
    );
    for device in DEVICES {
        out.push_str(&format!("  (literal \"{device}\")\n"));
    }
    out.push_str("  (subpath \"/dev/fd\")\n");
    for folder in walls.writable.iter().chain([&walls.scratch]) {
        let escaped = sbpl_escape(folder)?;
        out.push_str(&format!("  (subpath \"{escaped}\")\n"));
    }
    out.push_str(")\n");
    Ok(out)
}

#[cfg(target_os = "macos")]
pub fn start(walls: &Walls, command: &[OsString]) -> Result<i32, String> {
    use std::os::unix::process::CommandExt;
    available()?;
    let sbpl = profile(walls)?;
    let err = std::process::Command::new(SANDBOX_EXEC)
        .arg("-p")
        .arg(&sbpl)
        .arg("--")
        .arg(&command[0])
        .args(&command[1..])
        .env("TMPDIR", &walls.scratch)
        .exec();
    Err(format!("{} could not be started: {err}", command[0].to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn seatbelt_profile_denies_writes_except_project_scratch_and_devices() {
        let walls = Walls {
            writable: vec![PathBuf::from("/Users/sam/my \"app\"")],
            scratch: PathBuf::from("/private/tmp/octet-scratch"),
        };
        let sbpl = profile(&walls).unwrap();
        assert!(sbpl.contains("(deny file-write*)"), "{sbpl}");
        assert!(sbpl.contains(r#"(subpath "/Users/sam/my \"app\"")"#), "{sbpl}");
        assert!(sbpl.contains(r#"(subpath "/private/tmp/octet-scratch")"#), "{sbpl}");
        assert!(sbpl.contains(r#"(literal "/dev/null")"#), "{sbpl}");
    }

    #[test]
    fn seatbelt_profile_rejects_line_breaks_in_paths() {
        let walls = Walls {
            writable: vec![PathBuf::from("/tmp/bad\n(allow file-write*)")],
            scratch: PathBuf::from("/tmp/s"),
        };
        assert!(profile(&walls).is_err());
    }
}
