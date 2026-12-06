//! Nothing Octet starts on Windows opens a console window.
//!
//! A program without a console (the desktop app, a window's engine) that
//! starts a console program (`taskkill`, `git`, `powershell`, …) gives it a
//! new, visible console window, unless it is started with `CREATE_NO_WINDOW`.
//! Done every few seconds, that is windows flashing on screen (1.4.1).
//!
//! This test reads the shipped sources as text and fails, naming file and
//! line, for every `Command::new(` whose function has no hidden-window call
//! and that is not on the short list below with its reason. It reads text
//! only, so it runs (and must pass) on every system.
//!
//! What it can see, and what not:
//!
//! - The sources read: `crates/*/src/**` and `apps/{desktop,mobile}/src-tauri/src/**`.
//!   Not read: tests (`tests/` folders, `#[cfg(test)]` modules and files,
//!   `#[test]` functions), build scripts, `tests/fake-agent`.
//! - "Its function" is the text from the nearest `fn` line above the call to
//!   the line that closes it at the same indentation (sources are formatted
//!   by rustfmt). A hidden-window call anywhere in that function counts,
//!   also one meant for another program started there.
//! - A hidden-window call is `creation_flags(` or one of the helpers that
//!   set it: `own_group(`, `detach(` (both `octet_core::proc`) and `quiet(`
//!   (`octet_workspace`'s, which calls `own_group`). A command handed to
//!   another function that hides it is not seen: it needs a list entry.
//! - Code not built for Windows is passed over: a file or module declared
//!   under a `cfg` that names unix, Linux, macOS, Android or `not(windows)`,
//!   a function with such an attribute, or a call with such a `cfg` at most
//!   three lines above it.
//! - Only `Command::new(` is looked for: `Command::from(…)`, a raw
//!   `CreateProcessW` or a program started by a library are not seen.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Calls left as they are, with the reason. Each is (file, text on the
/// call's line, why). An entry that matches nothing fails the test too.
const ATTACHED: &[(&str, &str, &str)] = &[
    (
        "apps/desktop/src-tauri/src/bridge.rs",
        "Command::new(program).args([crate::AFTER",
        "opens the installed app: a window program, with no console, that must show its own window",
    ),
    (
        "apps/desktop/src-tauri/src/setup.rs",
        "Command::new(paths.app_exe())",
        "opens the installed app: a window program, with no console, that must show its own window",
    ),
    (
        "crates/octet-cli/src/main.rs",
        "tokio::process::Command::new(program).args(&args).spawn()",
        "the stable launcher hands its own terminal to the installed version: it must share the console",
    ),
    (
        "crates/octet-backend/src/process.rs",
        "std::process::Command::new(&self.exe)",
        "`Program::std_command`: a vendor's sign-in that talks to the person in their own terminal",
    ),
    (
        "crates/octet-backend/src/api/mcp.rs",
        "Command::new(command)",
        "hidden in `McpClient::run`, which every start goes through",
    ),
    (
        "crates/octet-backend/src/api/mcp.rs",
        "Command::new(crate::mcp::program(command))",
        "hidden in `McpClient::run`, which every start goes through",
    ),
];

/// What counts as hiding the window.
const HIDDEN: &[&str] = &["creation_flags(", "own_group(", "detach(", "quiet("];

#[test]
fn nothing_octet_starts_opens_a_console_window() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let mut files = Vec::new();
    for crate_dir in children(&root.join("crates")) {
        collect(&crate_dir.join("src"), &mut files);
    }
    for app in ["desktop", "mobile"] {
        collect(&root.join("apps").join(app).join("src-tauri").join("src"), &mut files);
    }
    let skipped = skipped_modules(&files);
    let mut found = 0;
    let mut used = BTreeSet::new();
    let mut open = Vec::new();
    for file in &files {
        if skipped.iter().any(|skip| file == skip || file.starts_with(skip.with_extension(""))) {
            continue;
        }
        let shown = shown(&root, file);
        let text = std::fs::read_to_string(file).unwrap().replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let left_out = left_out_regions(&lines);
        for (at, line) in lines.iter().enumerate() {
            if !line.contains("Command::new(") || line.trim_start().starts_with("//") || left_out[at] {
                continue;
            }
            found += 1;
            if not_for_windows_above(&lines, at) {
                continue;
            }
            let (start, end) = function_of(&lines, at);
            if start.is_some_and(|start| not_for_windows(&attributes_above(&lines, start))) {
                continue;
            }
            let body = &lines[start.unwrap_or(0)..=end];
            if body.iter().any(|line| HIDDEN.iter().any(|hidden| line.contains(hidden))) {
                continue;
            }
            match ATTACHED.iter().position(|(path, call, _)| shown == *path && line.contains(call)) {
                Some(entry) => {
                    used.insert(entry);
                }
                None => open.push(format!("{shown}:{}: {}", at + 1, line.trim())),
            }
        }
    }
    // (Something is wrong with the reading itself if it sees this little.)
    assert!(found > 30, "only {found} programs started were found: is the scan looking in the right place?");
    assert!(
        open.is_empty(),
        "These start a program that may open a console window on Windows. Hide it \
         (`creation_flags(CREATE_NO_WINDOW)`, or `octet_core::proc::own_group`), or add it to `ATTACHED` \
         with the reason:\n{}",
        open.join("\n")
    );
    let stale: Vec<_> =
        ATTACHED.iter().enumerate().filter(|(at, _)| !used.contains(at)).map(|(_, entry)| entry).collect();
    assert!(stale.is_empty(), "These entries of `ATTACHED` match nothing any more: {stale:?}");
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).collect(),
        Err(_) => Vec::new(),
    };
    found.sort();
    found
}

/// Every `.rs` file under `dir`, but none in a `tests` folder.
fn collect(dir: &Path, into: &mut Vec<PathBuf>) {
    for path in children(dir) {
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                collect(&path, into);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            into.push(path);
        }
    }
}

/// The file's path from the repository's root, with `/`.
fn shown(root: &Path, file: &Path) -> String {
    let relative = file.strip_prefix(root).unwrap_or(file);
    relative.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The files of modules declared under `#[cfg(test)]` or a `cfg` that is
/// not built for Windows (`mod name;`): the file itself, and (as a path
/// without its extension) the folder of its own modules.
fn skipped_modules(files: &[PathBuf]) -> Vec<PathBuf> {
    let mut skipped = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(file).unwrap().replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let Some(name) = declared_module(line) else { continue };
            let attributes = attributes_above(&lines, at);
            if !(for_tests(&attributes) || not_for_windows(&attributes)) {
                continue;
            }
            let dir = file.parent().unwrap();
            let stem = file.file_stem().unwrap().to_string_lossy();
            let base = if ["lib", "main", "mod"].contains(&stem.as_ref()) {
                dir.to_path_buf()
            } else {
                dir.join(&*stem)
            };
            skipped.push(base.join(format!("{name}.rs")));
            skipped.push(base.join(name).join("mod.rs"));
        }
    }
    skipped
}

/// `name` for a line `mod name;` (with any `pub`).
fn declared_module(line: &str) -> Option<&str> {
    let line = line.trim();
    let rest = line.strip_suffix(';')?;
    let rest =
        rest.strip_prefix("pub ").or_else(|| rest.split_once(") ").map(|(_, rest)| rest)).unwrap_or(rest);
    let name = rest.strip_prefix("mod ")?;
    name.chars().all(|c| c.is_alphanumeric() || c == '_').then_some(name)
}

/// The attribute lines right above line `at`.
fn attributes_above(lines: &[&str], at: usize) -> Vec<String> {
    lines[..at]
        .iter()
        .rev()
        .map(|line| line.trim())
        .take_while(|line| line.starts_with("#["))
        .map(String::from)
        .collect()
}

fn for_tests(attributes: &[String]) -> bool {
    attributes.iter().any(|attribute| {
        attribute == "#[cfg(test)]" || attribute == "#[test]" || attribute.starts_with("#[tokio::test")
    })
}

/// Whether one of these attributes keeps the item out of Windows builds.
fn not_for_windows(attributes: &[String]) -> bool {
    attributes.iter().any(|attribute| attribute.starts_with("#[cfg(") && cfg_not_for_windows(attribute))
}

fn cfg_not_for_windows(cfg: &str) -> bool {
    if cfg.contains("not(windows)") {
        return true;
    }
    if cfg.contains("windows") {
        return false;
    }
    ["unix", "linux", "macos", "android", "\"ios\""].iter().any(|word| cfg.contains(word))
}

/// A `cfg` that is not for Windows at most three lines above line `at`.
fn not_for_windows_above(lines: &[&str], at: usize) -> bool {
    lines[at.saturating_sub(3)..at].iter().any(|line| {
        let line = line.trim();
        line.starts_with("#[cfg(") && cfg_not_for_windows(line)
    })
}

/// Which lines are test code or code not built for Windows: an item
/// (`mod … {`, `fn`) under such attributes, to the line that closes it at
/// its indentation.
fn left_out_regions(lines: &[&str]) -> Vec<bool> {
    let mut left_out = vec![false; lines.len()];
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#[") || !(trimmed.contains("mod ") || is_fn_line(trimmed)) {
            continue;
        }
        let attributes = attributes_above(lines, at);
        if !(for_tests(&attributes) || not_for_windows(&attributes)) || !trimmed.trim_end().ends_with('{') {
            continue;
        }
        let end = closing(lines, at);
        for flag in &mut left_out[at..=end] {
            *flag = true;
        }
    }
    left_out
}

fn is_fn_line(trimmed: &str) -> bool {
    let mut rest = trimmed;
    for word in [
        "pub(crate) ",
        "pub(super) ",
        "pub ",
        "const ",
        "async ",
        "unsafe ",
        "extern \"system\" ",
        "extern \"C\" ",
    ] {
        rest = rest.strip_prefix(word).unwrap_or(rest);
    }
    rest.starts_with("fn ")
}

/// The line that closes the item opened on line `at`: the first `}` at the
/// same indentation (the end of the file when there is none).
fn closing(lines: &[&str], at: usize) -> usize {
    let indent = lines[at].len() - lines[at].trim_start().len();
    let close = format!("{}}}", " ".repeat(indent));
    lines
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|(_, line)| line.trim_end() == close)
        .map_or(lines.len() - 1, |(end, _)| end)
}

/// The function line `at` is in: its first line (`None` outside any) and
/// its last.
fn function_of(lines: &[&str], at: usize) -> (Option<usize>, usize) {
    match (0..=at).rev().find(|&start| is_fn_line(lines[start].trim_start()) && closing(lines, start) >= at) {
        Some(start) => (Some(start), closing(lines, start)),
        None => (None, lines.len() - 1),
    }
}

#[test]
fn the_scan_reads_what_it_says_it_reads() {
    assert!(cfg_not_for_windows("#[cfg(unix)]"));
    assert!(cfg_not_for_windows("#[cfg(not(windows))]"));
    assert!(cfg_not_for_windows("#[cfg(any(target_os = \"linux\", test))]"));
    assert!(!cfg_not_for_windows("#[cfg(windows)]"));
    assert!(!cfg_not_for_windows("#[cfg(any(unix, windows))]"));
    assert!(!cfg_not_for_windows("#[cfg(feature = \"speech\")]"));
    assert_eq!(declared_module("#[cfg(unix)] mod unix;"), None);
    assert_eq!(declared_module("mod unix;"), Some("unix"));
    assert_eq!(declared_module("pub(crate) mod linux;"), Some("linux"));
    assert_eq!(declared_module("mod tests {"), None);
    assert!(is_fn_line("pub(super) async fn tool(program: &str) {"));
    assert!(!is_fn_line("let fn_name = 1;"));

    let source = [
        "fn hidden() {",
        "    let mut command = Command::new(\"git\");",
        "    command.creation_flags(CREATE_NO_WINDOW);",
        "}",
        "",
        "fn bare() {",
        "    let _ = Command::new(\"taskkill\").status();",
        "}",
        "",
        "#[cfg(test)]",
        "mod tests {",
        "    fn helper() {",
        "        Command::new(\"cmd\");",
        "    }",
        "}",
    ];
    let left_out = left_out_regions(&source);
    assert!(!left_out[6] && left_out[12]);
    assert_eq!(function_of(&source, 1), (Some(0), 3));
    assert_eq!(function_of(&source, 6), (Some(5), 7));
}
