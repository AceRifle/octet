//! What a computer lacks for the downloaded browser, said so that a person
//! can fix it, and the version of a browser that is there.
//!
//! On Linux a server may lack libraries the browser needs, fonts, or the
//! permission for its sandbox (Ubuntu 24.04 and later restrict what
//! programs may do with "user namespaces" through AppArmor). Octet never
//! runs `sudo` itself and never turns the sandbox off: it says which command
//! to run, and the person runs it.
//!
//! Everything that reads the computer is in [`check`]; what it reads is
//! turned into help by pure functions, tested with made-up text.

use std::path::Path;

use crate::find::{Found, Kind};

/// What a computer lacks, as said to a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lack {
    pub kind: LackKind,
    /// One or two sentences.
    pub text: String,
    /// The command to run in a terminal, when there is one.
    pub run: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LackKind {
    /// Libraries the browser needs (and fonts).
    Libraries,
    /// The sandbox is not allowed (AppArmor).
    Sandbox,
}

impl LackKind {
    pub fn name(self) -> &'static str {
        match self {
            LackKind::Libraries => "libraries",
            LackKind::Sandbox => "sandbox",
        }
    }
}

/// Said wherever the browser would be used when Octet runs as root.
pub const AS_ROOT: &str = "The browser cannot run as the root user. Run Octet as an ordinary user to use it.";

/// Said when the browser could not turn its sandbox on and AppArmor is not
/// the reason Octet knows of.
pub const NO_SANDBOX: &str =
    "The browser could not turn on its own protection (its sandbox) on this computer, so it \
                              did not start. Octet never runs it without that protection.";

/// What the browser writes when its sandbox cannot be had.
pub const NO_SANDBOX_LOG: &str = "No usable sandbox!";
/// What the browser writes when it is started by root.
pub const AS_ROOT_LOG: &str = "Running as root without --no-sandbox is not supported";

/// Whether Octet runs as the root user (always `false` on Windows).
pub fn as_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

// ───────────────────────── libraries ─────────────────────────

/// The libraries `ldd` says are not found, in its order, each once.
pub fn missing_libraries(ldd: &str) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for line in ldd.lines() {
        let Some((name, rest)) = line.split_once("=>") else { continue };
        if rest.trim() != "not found" {
            continue;
        }
        let name = name.trim().to_string();
        if !name.is_empty() && !missing.contains(&name) {
            missing.push(name);
        }
    }
    missing
}

/// What `/etc/os-release` says, the parts that matter here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub id: String,
    pub id_like: Vec<String>,
    pub version_id: String,
    pub ubuntu_codename: String,
    pub pretty_name: String,
}

/// Read the text of `/etc/os-release`.
pub fn os_release(text: &str) -> OsRelease {
    let mut release = OsRelease::default();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else { continue };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        match key.trim() {
            "ID" => release.id = value.to_ascii_lowercase(),
            "ID_LIKE" => release.id_like = value.split_whitespace().map(str::to_ascii_lowercase).collect(),
            "VERSION_ID" => release.version_id = value,
            "UBUNTU_CODENAME" => release.ubuntu_codename = value.to_ascii_lowercase(),
            "PRETTY_NAME" => release.pretty_name = value,
            _ => {}
        }
    }
    release
}

/// Which package family the system is, for naming packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Ubuntu or Debian before the 64-bit time change (Ubuntu up to 23.10,
    /// Debian up to 12): `libasound2`, `libcups2`…
    Before64BitTime,
    /// Ubuntu 24.04 and later, Debian 13 and later: `libasound2t64`…
    With64BitTime,
}

/// Ubuntu's names for its releases before 24.04 (the ones a derivative
/// such as Linux Mint may name in `UBUNTU_CODENAME`).
const UBUNTU_BEFORE_NOBLE: [&str; 9] =
    ["xenial", "bionic", "cosmic", "disco", "eoan", "focal", "groovy", "hirsute", "impish"];
const UBUNTU_BEFORE_NOBLE_LATER: [&str; 4] = ["jammy", "kinetic", "lunar", "mantic"];

/// The package family of a system, or `None` when it is neither Ubuntu
/// (or a system built on an Ubuntu release) nor Debian.
pub fn family(release: &OsRelease) -> Option<Family> {
    let number = |text: &str| -> Option<(u32, u32)> {
        let mut parts = text.split('.');
        let major = parts.next()?.trim().parse().ok()?;
        let minor = parts.next().map_or(Some(0), |minor| minor.trim().parse().ok())?;
        Some((major, minor))
    };
    if release.id == "ubuntu" {
        return Some(match number(&release.version_id) {
            Some(version) if version < (24, 4) => Family::Before64BitTime,
            _ => Family::With64BitTime,
        });
    }
    if !release.ubuntu_codename.is_empty() {
        let old = UBUNTU_BEFORE_NOBLE
            .iter()
            .chain(&UBUNTU_BEFORE_NOBLE_LATER)
            .any(|name| *name == release.ubuntu_codename);
        return Some(if old { Family::Before64BitTime } else { Family::With64BitTime });
    }
    if release.id == "debian" {
        return Some(match number(&release.version_id) {
            Some((major, _)) if major < 13 => Family::Before64BitTime,
            // 13 and later, and testing or unstable (which name no number).
            _ => Family::With64BitTime,
        });
    }
    None
}

/// The package that has a library, by family; `None` when Octet does not
/// know it.
pub fn package(library: &str, family: Family) -> Option<&'static str> {
    let t64 = family == Family::With64BitTime;
    let pick = |before: &'static str, with: &'static str| if t64 { with } else { before };
    Some(match library {
        "libatk-1.0.so.0" => pick("libatk1.0-0", "libatk1.0-0t64"),
        "libatk-bridge-2.0.so.0" => pick("libatk-bridge2.0-0", "libatk-bridge2.0-0t64"),
        "libatspi.so.0" => pick("libatspi2.0-0", "libatspi2.0-0t64"),
        "libcups.so.2" => pick("libcups2", "libcups2t64"),
        "libasound.so.2" => pick("libasound2", "libasound2t64"),
        "libgtk-3.so.0" | "libgdk-3.so.0" => pick("libgtk-3-0", "libgtk-3-0t64"),
        "libglib-2.0.so.0" | "libgobject-2.0.so.0" | "libgio-2.0.so.0" | "libgmodule-2.0.so.0" => {
            pick("libglib2.0-0", "libglib2.0-0t64")
        }
        "libgbm.so.1" => "libgbm1",
        "libdrm.so.2" => "libdrm2",
        "libcairo.so.2" => "libcairo2",
        "libpango-1.0.so.0" => "libpango-1.0-0",
        "libXcomposite.so.1" => "libxcomposite1",
        "libXdamage.so.1" => "libxdamage1",
        "libXfixes.so.3" => "libxfixes3",
        "libXrandr.so.2" => "libxrandr2",
        "libX11.so.6" => "libx11-6",
        "libXext.so.6" => "libxext6",
        "libxcb.so.1" => "libxcb1",
        "libxkbcommon.so.0" => "libxkbcommon0",
        "libxshmfence.so.1" => "libxshmfence1",
        "libnss3.so" | "libnssutil3.so" | "libsmime3.so" => "libnss3",
        "libnspr4.so" | "libplc4.so" | "libplds4.so" => "libnspr4",
        "libdbus-1.so.3" => "libdbus-1-3",
        "libexpat.so.1" => "libexpat1",
        "libudev.so.1" => "libudev1",
        "libgcc_s.so.1" => "libgcc-s1",
        "libc.so.6" | "libm.so.6" | "libdl.so.2" | "libpthread.so.0" | "librt.so.1" => "libc6",
        _ => return None,
    })
}

/// The package with the fonts a page needs when a computer has none.
pub const FONTS_PACKAGE: &str = "fonts-liberation";

/// Whether the computer has no fonts: `fc-list` printed nothing, or there
/// is no `fc-list` (`None`).
pub fn no_fonts(fc_list: Option<&str>) -> bool {
    fc_list.is_none_or(|listed| listed.trim().is_empty())
}

/// The help for missing libraries (and fonts), or `None` when nothing is
/// missing.
pub fn libraries_lack(missing: &[String], release: &OsRelease, fonts_missing: bool) -> Option<Lack> {
    if missing.is_empty() && !fonts_missing {
        return None;
    }
    let Some(family) = family(release) else {
        let mut needed: Vec<String> = missing.to_vec();
        if fonts_missing {
            needed.push("fonts".into());
        }
        return Some(Lack {
            kind: LackKind::Libraries,
            text: format!(
                "The downloaded browser needs parts this computer does not have: {}. Install the packages that \
                 have them with this system's package manager, then check again.",
                needed.join(", ")
            ),
            run: None,
        });
    };
    let mut packages: Vec<&str> = Vec::new();
    let mut unknown: Vec<&str> = Vec::new();
    for library in missing {
        match package(library, family) {
            Some(name) if !packages.contains(&name) => packages.push(name),
            Some(_) => {}
            None => unknown.push(library),
        }
    }
    if fonts_missing && !packages.contains(&FONTS_PACKAGE) {
        packages.push(FONTS_PACKAGE);
    }
    let mut text = String::new();
    if !packages.is_empty() {
        text.push_str(
            "The downloaded browser needs parts this computer does not have. To add them, run this in a terminal \
             (it asks for your password):",
        );
    }
    if !unknown.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&format!(
            "It also needs {}, which Octet cannot match to a package. Install the package that has {}, then \
             check again.",
            unknown.join(", "),
            if unknown.len() == 1 { "it" } else { "them" }
        ));
    }
    let run = (!packages.is_empty()).then(|| format!("sudo apt-get install -y {}", packages.join(" ")));
    Some(Lack { kind: LackKind::Libraries, text, run })
}

// ───────────────────────── AppArmor ─────────────────────────

/// The file the AppArmor profile goes in, and its name.
pub const APPARMOR_FILE: &str = "/etc/apparmor.d/octet-browser";
const APPARMOR_NAME: &str = "octet-browser";

/// Whether the kernel keeps programs without a profile from using user
/// namespaces (the text of
/// `/proc/sys/kernel/apparmor_restrict_unprivileged_userns`).
pub fn userns_restricted(sysctl: Option<&str>) -> bool {
    sysctl.is_some_and(|value| value.trim() == "1")
}

/// The AppArmor profile that lets exactly the browser at `program` use
/// user namespaces, as Ubuntu's own profile for Chrome does (unconfined
/// otherwise). Refused for a path AppArmor would read as a pattern.
pub fn apparmor_profile(program: &Path) -> Result<String, String> {
    let path = program.to_str().ok_or("The browser's folder has a name AppArmor cannot be given.")?;
    let refused = |c: char| {
        matches!(c, '?' | '*' | '[' | ']' | '{' | '}' | '^' | '"' | '\\' | '@' | '$') || c.is_control()
    };
    if !path.starts_with('/') || path.chars().any(refused) {
        return Err(format!(
            "The browser's folder {path} has a character in its name that AppArmor would read as a pattern. Move \
             Octet's home to a folder whose name has only letters, digits, spaces and . - _ /, then check again."
        ));
    }
    Ok(format!(
        "abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile {APPARMOR_NAME} \"{path}\" flags=(unconfined) {{\n  \
         userns,\n\n  # Site-specific additions and overrides. See local/README for details.\n  include if exists \
         <local/{APPARMOR_NAME}>\n}}\n"
    ))
}

/// Whether a profile already there (the text of [`APPARMOR_FILE`]) names
/// the browser at `program`.
pub fn apparmor_has(existing: Option<&str>, program: &Path) -> bool {
    let Some(existing) = existing else { return false };
    program.to_str().is_some_and(|path| existing.contains(&format!("\"{path}\"")))
}

/// The help for a sandbox AppArmor does not allow.
pub fn apparmor_lack(program: &Path) -> Lack {
    match apparmor_profile(program) {
        Ok(profile) => Lack {
            kind: LackKind::Sandbox,
            text: "This computer's security settings (AppArmor) keep the downloaded browser from turning on its own \
                   protection (its sandbox), so it cannot start. To allow it for this browser only, run these \
                   lines in a terminal (they ask for your password):"
                .into(),
            run: Some(format!(
                "sudo tee {APPARMOR_FILE} > /dev/null <<'EOF'\n{profile}EOF\nsudo apparmor_parser -r {APPARMOR_FILE}"
            )),
        },
        Err(text) => Lack { kind: LackKind::Sandbox, text, run: None },
    }
}

/// What the browser's own words at a failed start mean: the sentence for
/// a person, when Octet knows it. `restricted`: [`userns_restricted`].
pub fn start_failure(log: &str, restricted: bool) -> Option<String> {
    if log.contains(AS_ROOT_LOG) {
        return Some(AS_ROOT.into());
    }
    if log.contains(NO_SANDBOX_LOG) {
        if restricted {
            return Some(
                "This computer's security settings (AppArmor) keep the browser from turning on its own protection \
                 (its sandbox), so it did not start. `octet browser status` shows the lines that allow it for this \
                 browser only."
                    .into(),
            );
        }
        return Some(NO_SANDBOX.into());
    }
    if let Some(at) = log.find("error while loading shared libraries:") {
        let library = log[at..].split(':').nth(1).map(str::trim).unwrap_or_default();
        return Some(format!(
            "The browser cannot start: this computer lacks {library}, which it needs. `octet browser status` says \
             what to install."
        ));
    }
    None
}

// ───────────────────────── reading the computer ─────────────────────────

/// Run a program and return what it printed, if it ran and ended within
/// `seconds`.
#[cfg(target_os = "linux")]
fn output(program: &str, args: &[&std::ffi::OsStr], seconds: u64) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut text);
        text
    });
    let began = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if began.elapsed() < std::time::Duration::from_secs(seconds) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

/// What this computer lacks for the downloaded browser at `program`
/// (Linux only; nothing elsewhere).
pub fn check(program: &Path) -> Vec<Lack> {
    #[cfg(target_os = "linux")]
    {
        let mut lacks = Vec::new();
        let ldd = output("ldd", &[program.as_os_str()], 15).unwrap_or_default();
        let missing = missing_libraries(&ldd);
        let fc_list = output("fc-list", &[], 15);
        let release = os_release(&std::fs::read_to_string("/etc/os-release").unwrap_or_default());
        if let Some(lack) = libraries_lack(&missing, &release, no_fonts(fc_list.as_deref())) {
            lacks.push(lack);
        }
        let sysctl = std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").ok();
        let existing = std::fs::read_to_string(APPARMOR_FILE).ok();
        let canonical = std::fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
        if userns_restricted(sysctl.as_deref()) && !apparmor_has(existing.as_deref(), &canonical) {
            lacks.push(apparmor_lack(&canonical));
        }
        lacks
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = program;
        Vec::new()
    }
}

/// Whether AppArmor keeps programs without a profile from user namespaces
/// on this computer (Linux only).
pub fn restricted_here() -> bool {
    if cfg!(target_os = "linux") {
        userns_restricted(
            std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").ok().as_deref(),
        )
    } else {
        false
    }
}

/// The name of this kind of system for a person ("Ubuntu 24.04.1 LTS"),
/// when it says.
pub fn system_name() -> Option<String> {
    if cfg!(target_os = "linux") {
        let release = os_release(&std::fs::read_to_string("/etc/os-release").ok()?);
        (!release.pretty_name.is_empty()).then_some(release.pretty_name)
    } else {
        None
    }
}

/// The highest dotted version among `names` (folder names).
pub fn highest_version<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
    names
        .into_iter()
        .filter(|name| {
            name.split('.').count() >= 3
                && name.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
        .fold(None::<&str>, |best, name| match best {
            Some(best) if !crate::download::newer(name, best) => Some(best),
            _ => Some(name),
        })
        .map(str::to_string)
}

/// The version a browser's `--version` printed ("Google Chrome
/// 142.0.7444.59 " gives "142.0.7444.59").
pub fn version_in(text: &str) -> Option<String> {
    highest_version(text.split_whitespace())
}

/// The version of a browser that is there, when it can be told without
/// starting it as a browser: the downloaded one's note; on Windows the
/// version folder beside the program; on Linux what `--version` prints.
pub fn version_of(found: &Found, home: &Path) -> Option<String> {
    if found.kind == Kind::Downloaded {
        return crate::download::installed(home).map(|installed| installed.version).filter(|v| !v.is_empty());
    }
    if cfg!(windows) {
        let folder = found.path.parent()?;
        let names: Vec<String> = std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        return highest_version(names.iter().map(String::as_str));
    }
    #[cfg(target_os = "linux")]
    {
        version_in(&output(found.path.to_str()?, &[std::ffi::OsStr::new("--version")], 10)?)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU_2204: &str = "PRETTY_NAME=\"Ubuntu 22.04.4 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"22.04\"\nVERSION=\"22.04.4 LTS (Jammy Jellyfish)\"\nID=ubuntu\nID_LIKE=debian\nUBUNTU_CODENAME=jammy\n";
    const UBUNTU_2404: &str = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\nID_LIKE=debian\nUBUNTU_CODENAME=noble\n";
    const MINT_21: &str = "NAME=\"Linux Mint\"\nVERSION_ID=\"21.3\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=jammy\n";
    const DEBIAN_12: &str = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nVERSION_ID=\"12\"\nID=debian\n";
    const DEBIAN_13: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nVERSION_ID=\"13\"\nID=debian\n";
    const FEDORA: &str = "NAME=\"Fedora Linux\"\nVERSION_ID=41\nID=fedora\n";

    /// What `ldd` prints for the downloaded browser on a server without a
    /// desktop (made up from the libraries Chrome links to).
    const LDD: &str = "\tlinux-vdso.so.1 (0x00007ffd5a1f2000)
\tlibdl.so.2 => /lib/x86_64-linux-gnu/libdl.so.2 (0x00007f0a2c0a0000)
\tlibpthread.so.0 => /lib/x86_64-linux-gnu/libpthread.so.0 (0x00007f0a2c09b000)
\tlibglib-2.0.so.0 => not found
\tlibgobject-2.0.so.0 => not found
\tlibnss3.so => not found
\tlibnssutil3.so => not found
\tlibsmime3.so => not found
\tlibnspr4.so => not found
\tlibatk-1.0.so.0 => not found
\tlibatk-bridge-2.0.so.0 => not found
\tlibcups.so.2 => not found
\tlibdbus-1.so.3 => /lib/x86_64-linux-gnu/libdbus-1.so.3 (0x00007f0a2c04a000)
\tlibXcomposite.so.1 => not found
\tlibXdamage.so.1 => not found
\tlibXfixes.so.3 => not found
\tlibXrandr.so.2 => not found
\tlibgbm.so.1 => not found
\tlibxkbcommon.so.0 => not found
\tlibpango-1.0.so.0 => not found
\tlibcairo.so.2 => not found
\tlibasound.so.2 => not found
\tlibatspi.so.0 => not found
\tlibmadeup.so.7 => not found
\tlibnss3.so => not found
\tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x00007f0a2be00000)
\t/lib64/ld-linux-x86-64.so.2 (0x00007f0a2c0c5000)
";

    #[test]
    fn the_libraries_ldd_cannot_find_are_read_each_once() {
        let missing = missing_libraries(LDD);
        assert_eq!(missing.len(), 20);
        assert_eq!(missing[0], "libglib-2.0.so.0");
        assert_eq!(missing.last().unwrap(), "libmadeup.so.7");
        assert!(
            missing_libraries("\tlinux-vdso.so.1 (0x1)\n\tlibc.so.6 => /lib/libc.so.6 (0x2)\n").is_empty()
        );
        assert!(missing_libraries("not a dynamic executable\n").is_empty());
    }

    #[test]
    fn ubuntu_22_04_gets_the_old_package_names_in_one_line() {
        let lack = libraries_lack(&missing_libraries(LDD), &os_release(UBUNTU_2204), false).unwrap();
        assert_eq!(
            lack.run.as_deref(),
            Some(
                "sudo apt-get install -y libglib2.0-0 libnss3 libnspr4 libatk1.0-0 libatk-bridge2.0-0 libcups2 \
                 libxcomposite1 libxdamage1 libxfixes3 libxrandr2 libgbm1 libxkbcommon0 libpango-1.0-0 libcairo2 \
                 libasound2 libatspi2.0-0"
            )
        );
        assert!(
            lack.text.contains("It also needs libmadeup.so.7, which Octet cannot match to a package"),
            "{}",
            lack.text
        );
        // A system built on 22.04 is the same.
        let mint = libraries_lack(&missing_libraries(LDD), &os_release(MINT_21), false).unwrap();
        assert_eq!(mint.run, lack.run);
    }

    #[test]
    fn ubuntu_24_04_and_debian_13_get_the_64_bit_time_names_and_fonts_when_there_are_none() {
        let lack = libraries_lack(&missing_libraries(LDD), &os_release(UBUNTU_2404), true).unwrap();
        assert_eq!(
            lack.run.as_deref(),
            Some(
                "sudo apt-get install -y libglib2.0-0t64 libnss3 libnspr4 libatk1.0-0t64 libatk-bridge2.0-0t64 \
                 libcups2t64 libxcomposite1 libxdamage1 libxfixes3 libxrandr2 libgbm1 libxkbcommon0 libpango-1.0-0 \
                 libcairo2 libasound2t64 libatspi2.0-0t64 fonts-liberation"
            )
        );
        let debian = libraries_lack(&missing_libraries(LDD), &os_release(DEBIAN_13), true).unwrap();
        assert_eq!(debian.run, lack.run);
        let old = libraries_lack(&["libasound.so.2".into()], &os_release(DEBIAN_12), false).unwrap();
        assert_eq!(old.run.as_deref(), Some("sudo apt-get install -y libasound2"));
        // Only fonts missing.
        let fonts = libraries_lack(&[], &os_release(UBUNTU_2404), true).unwrap();
        assert_eq!(fonts.run.as_deref(), Some("sudo apt-get install -y fonts-liberation"));
        assert!(libraries_lack(&[], &os_release(UBUNTU_2404), false).is_none());
        assert!(no_fonts(None) && no_fonts(Some("  \n")));
        assert!(!no_fonts(Some("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf: DejaVu Sans:style=Book\n")));
    }

    #[test]
    fn another_system_gets_the_list_and_no_guessed_command() {
        let lack = libraries_lack(&["libnss3.so".into(), "libasound.so.2".into()], &os_release(FEDORA), true)
            .unwrap();
        assert_eq!(lack.run, None);
        assert_eq!(
            lack.text,
            "The downloaded browser needs parts this computer does not have: libnss3.so, libasound.so.2, fonts. \
             Install the packages that have them with this system's package manager, then check again."
        );
        // Only unknown libraries on Ubuntu: no command either.
        let unknown = libraries_lack(&["libmadeup.so.7".into()], &os_release(UBUNTU_2404), false).unwrap();
        assert_eq!(unknown.run, None);
        assert!(unknown.text.starts_with("It also needs libmadeup.so.7"));
    }

    #[test]
    fn os_release_is_read_with_or_without_quotes() {
        let release = os_release(UBUNTU_2404);
        assert_eq!(release.id, "ubuntu");
        assert_eq!(release.version_id, "24.04");
        assert_eq!(release.pretty_name, "Ubuntu 24.04.1 LTS");
        assert_eq!(family(&release), Some(Family::With64BitTime));
        assert_eq!(family(&os_release(UBUNTU_2204)), Some(Family::Before64BitTime));
        assert_eq!(family(&os_release("ID=ubuntu\nVERSION_ID=\"23.10\"\n")), Some(Family::Before64BitTime));
        assert_eq!(family(&os_release("ID=ubuntu\nVERSION_ID=\"26.04\"\n")), Some(Family::With64BitTime));
        assert_eq!(
            family(&os_release("ID=debian\n")),
            Some(Family::With64BitTime),
            "testing names no number"
        );
        assert_eq!(family(&os_release(FEDORA)), None);
        assert_eq!(os_release(MINT_21).id_like, ["ubuntu", "debian"]);
    }

    #[test]
    fn the_apparmor_profile_names_exactly_the_browser_even_with_a_space_in_its_path() {
        let program = Path::new("/home/sam lee/.octet/browser/chrome-linux64/chrome");
        let profile = apparmor_profile(program).unwrap();
        assert_eq!(
            profile,
            "abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile octet-browser \"/home/sam \
             lee/.octet/browser/chrome-linux64/chrome\" flags=(unconfined) {\n  userns,\n\n  # Site-specific \
             additions and overrides. See local/README for details.\n  include if exists <local/octet-browser>\n}\n"
        );
        let lack = apparmor_lack(program);
        assert_eq!(lack.kind, LackKind::Sandbox);
        let run = lack.run.unwrap();
        assert!(
            run.starts_with("sudo tee /etc/apparmor.d/octet-browser > /dev/null <<'EOF'\nabi <abi/4.0>,\n")
        );
        assert!(run.ends_with("}\nEOF\nsudo apparmor_parser -r /etc/apparmor.d/octet-browser"), "{run}");
        assert!(apparmor_has(Some(&profile), program));
        assert!(!apparmor_has(Some(&profile), Path::new("/home/sam/.octet/browser/chrome-linux64/chrome")));
        assert!(!apparmor_has(None, program));
        // A name AppArmor would read as a pattern is refused, with no lines.
        for bad in [
            "/home/a*b/chrome",
            "/home/x/{a,b}/chrome",
            "/home/x\"y/chrome",
            "/home/@{HOME}/chrome",
            "relative/chrome",
        ] {
            assert!(apparmor_profile(Path::new(bad)).is_err(), "{bad}");
            assert_eq!(apparmor_lack(Path::new(bad)).run, None);
        }
        assert!(userns_restricted(Some("1\n")));
        assert!(!userns_restricted(Some("0\n")) && !userns_restricted(None));
    }

    #[test]
    fn the_browsers_words_at_a_failed_start_are_recognised() {
        let sandbox = "[1119/101010.1:FATAL:zygote_host_impl_linux.cc(128)] No usable sandbox! If you are running on Ubuntu 23.10+ or another Linux distro that has disabled unprivileged user namespaces with AppArmor, see https://chromium.googlesource.com/chromium/src/+/main/docs/security/apparmor-userns-restrictions.md.";
        assert!(start_failure(sandbox, true).unwrap().contains("AppArmor"));
        assert_eq!(start_failure(sandbox, false).as_deref(), Some(NO_SANDBOX));
        let root = "[1119/1:ERROR:zygote_host_impl_linux.cc(100)] Running as root without --no-sandbox is not supported. See https://crbug.com/638180.";
        assert_eq!(start_failure(root, false).as_deref(), Some(AS_ROOT));
        let library = "/home/sam/.octet/browser/chrome-linux64/chrome: error while loading shared libraries: libnss3.so: cannot open shared object file: No such file or directory";
        assert!(start_failure(library, false).unwrap().contains("lacks libnss3.so"));
        assert_eq!(start_failure("anything else", true), None);
    }

    #[test]
    fn a_version_is_read_from_folder_names_or_from_what_the_browser_prints() {
        assert_eq!(
            highest_version(["Locales", "142.0.3595.53", "141.0.3537.99", "SetupMetrics", "1.2"]),
            Some("142.0.3595.53".into())
        );
        assert_eq!(highest_version(["Locales"]), None);
        assert_eq!(version_in("Google Chrome 142.0.7444.59 \n"), Some("142.0.7444.59".into()));
        assert_eq!(version_in("Chromium 141.0.7390.122 built on Debian"), Some("141.0.7390.122".into()));
    }
}
