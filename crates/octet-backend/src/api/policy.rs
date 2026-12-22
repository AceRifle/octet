//! What the AI may touch, and what it must ask about first.
//!
//! Safety is these checks on every tool call and the user's own yes or no,
//! and, for commands, walls the operating system keeps up where it can
//! (see `octet-sandbox` for what they do and do not hold): a command is
//! held to the project, or to changing nothing at all in a session that
//! may only look.

use std::path::{Component, Path, PathBuf};

use octet_core::model::PermissionMode;

/// A path the AI named, made whole.
#[derive(Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    /// Inside the project folder, links followed.
    pub inside: bool,
    /// Inside one of the thread's linked extra read-context folders, links followed.
    pub in_extra: bool,
}

/// Work out where `given` really points. Relative paths start at `cwd`.
/// Whether it is inside the project is decided on the real location: links
/// are followed, and for something that does not exist yet its nearest
/// existing folder decides, so neither `..` nor a link leads outside unseen.
#[cfg(test)]
pub fn locate(cwd: &Path, given: &str) -> Result<Place, String> {
    locate_with_extras(cwd, &[], given)
}

/// Like [`locate`], also reporting whether the resolved path falls inside any
/// linked extra read-context folder (`in_extra`). `inside` remains strictly
/// whether the path is inside `cwd`.
pub fn locate_with_extras(cwd: &Path, extra_dirs: &[PathBuf], given: &str) -> Result<Place, String> {
    let given = given.trim();
    if given.is_empty() {
        return Err("No path was given.".into());
    }
    let root = cwd.canonicalize().map_err(|err| format!("The project folder cannot be read: {err}"))?;
    let joined = if Path::new(given).is_absolute() { PathBuf::from(given) } else { root.join(given) };

    // The longest front part that exists is resolved by the system (which
    // follows links); what is left does not exist, so `..` in it can simply
    // be worked out.
    let mut existing = joined.clone();
    let mut parts = joined.components().rev();
    let mut rest: Vec<Component> = Vec::new();
    while existing.symlink_metadata().is_err() {
        let Some(name) = parts.next() else { break };
        if !existing.pop() {
            break;
        }
        rest.push(name);
    }
    let mut path = existing.canonicalize().map_err(|err| format!("{given} cannot be resolved: {err}"))?;
    for part in rest.into_iter().rev() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::Normal(name) => path.push(name),
            _ => {}
        }
    }
    let inside = path.starts_with(&root);
    let in_extra =
        extra_dirs.iter().any(|dir| dir.canonicalize().is_ok_and(|extra_root| path.starts_with(&extra_root)));
    Ok(Place { path, inside, in_extra })
}

/// How a path is shown to the model and the user: below the working folder
/// when it is inside it (written with `/`; `.` for the folder itself),
/// otherwise in full, without the `\\?\` Windows puts in front of a
/// resolved path.
pub fn shown(cwd: &Path, path: &Path) -> String {
    let root = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    match path.strip_prefix(&root) {
        Ok(below) if below.as_os_str().is_empty() => ".".into(),
        Ok(below) => below.to_string_lossy().replace('\\', "/"),
        Err(_) => plain(&path.to_string_lossy()),
    }
}

/// A path without Windows' verbatim prefix: `\\?\C:\x` → `C:\x`,
/// `\\?\UNC\server\share` → `\\server\share`.
fn plain(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_string(),
    }
}

/// What a tool call is about to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read {
        inside: bool,
    },
    Write {
        inside: bool,
    },
    /// `harmless`: only programs that look, never change (see
    /// [`is_read_only_command`]).
    Command {
        harmless: bool,
        reach: Reach,
    },
}

/// How far a command reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Nothing holds it back (this computer cannot do that, or it is a tool
    /// of the user's own servers): the user's yes or no is all there is.
    Open,
    /// The system holds it to the project, or to changing nothing in a
    /// session that may only look.
    Held,
    /// The AI asked for it to be let out, to change something elsewhere.
    LetOut,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Ask the user. The text names the kind of action, so that "allow for
    /// the session" covers this tool in this scope and nothing more.
    Ask(&'static str),
    Refuse(String),
}

const PLAN_REFUSAL: &str = "Nothing can be changed yet: you are in plan mode. Look at what you need to, \
    then present your plan to the user instead of making this change.";
const OUTSIDE_REFUSAL: &str = "That is outside the project folder. In full-auto mode Octet does not change \
    anything outside the project; tell the user what you wanted to do there.";
const READ_ONLY_REFUSAL: &str = "You are here to look, not to change anything: this session is read-only.";
const LET_OUT_REFUSAL: &str =
    "In full-auto mode a command cannot change anything outside the project folder. \
    Run it without allow_outside_writes if it can do its work inside the project; otherwise tell the user \
    what you wanted to do, so that they can do it themselves or switch this thread to a mode that asks.";

/// The table of what each permission mode lets through. `read_only` is the
/// stricter setting used for reviewing sub-agents.
pub fn decide(mode: PermissionMode, read_only: bool, access: Access) -> Verdict {
    use PermissionMode::*;
    match access {
        Access::Read { inside: true } => Verdict::Allow,
        Access::Read { inside: false } => match mode {
            FullAuto => Verdict::Allow,
            _ => Verdict::Ask("read:outside"),
        },
        Access::Write { .. } if read_only => Verdict::Refuse(READ_ONLY_REFUSAL.into()),
        Access::Write { inside } => match (mode, inside) {
            (Plan, _) => Verdict::Refuse(PLAN_REFUSAL.into()),
            (FullAuto, true) | (AcceptEdits, true) => Verdict::Allow,
            (FullAuto, false) => Verdict::Refuse(OUTSIDE_REFUSAL.into()),
            (Ask, true) => Verdict::Ask("write:inside"),
            (Ask, false) | (AcceptEdits, false) => Verdict::Ask("write:outside"),
        },
        // Let out of the project: never without the user's yes, and never
        // where nothing may be changed.
        Access::Command { reach: Reach::LetOut, .. } if read_only => Verdict::Refuse(READ_ONLY_REFUSAL.into()),
        Access::Command { reach: Reach::LetOut, .. } => match mode {
            Plan => Verdict::Refuse(PLAN_REFUSAL.into()),
            FullAuto => Verdict::Refuse(LET_OUT_REFUSAL.into()),
            Ask | AcceptEdits => Verdict::Ask("command:outside"),
        },
        Access::Command { harmless: true, .. } if read_only => Verdict::Allow,
        // Held to changing nothing, a command can be anything.
        Access::Command { reach: Reach::Held, .. } if read_only => match mode {
            FullAuto => Verdict::Allow,
            _ => Verdict::Ask("command"),
        },
        Access::Command { .. } if read_only => match mode {
            FullAuto => Verdict::Refuse(format!(
                "{READ_ONLY_REFUSAL} Only commands that look are allowed here (git status, git diff, ls, cat, rg and the like)."
            )),
            _ => Verdict::Ask("command"),
        },
        Access::Command { .. } => match mode {
            FullAuto => Verdict::Allow,
            _ => Verdict::Ask("command"),
        },
    }
}

/// Programs that only look.
const LOOKERS: [&str; 13] = [
    "ls",
    "dir",
    "cat",
    "type",
    "rg",
    "grep",
    "find",
    "head",
    "tail",
    "wc",
    "get-content",
    "get-childitem",
    "select-string",
];
const GIT_LOOKERS: [&str; 6] = ["status", "diff", "log", "show", "branch", "rev-parse"];
/// Arguments that make a looking program write, delete or run something.
const NOT_JUST_LOOKING: [&str; 14] = [
    "-delete",
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "-fprint",
    "-fprint0",
    "-fprintf",
    "-fls",
    "--output",
    "--pre",
    "--hostname-bin",
    "-o",
    "--ext-diff",
];

/// Whether a command line can be run in a read-only session without asking:
/// every program on it is one of a short list that only looks, joined by
/// nothing but `|`. Brackets and braces are out altogether: the shell runs
/// what is inside them (`ls (Remove-Item a)`, `… | Select-String { … }`).
pub fn is_read_only_command(command: &str) -> bool {
    let command = command.trim();
    if command.is_empty() || command.chars().any(|c| ";&><`\n\r(){}".contains(c)) || command.contains("$(") {
        return false;
    }
    command.split('|').all(|part| {
        let mut words = part.split_whitespace();
        let Some(program) = words.next().map(str::to_ascii_lowercase) else { return false };
        let args: Vec<String> = words.map(str::to_ascii_lowercase).collect();
        let writes = |arg: &String| {
            NOT_JUST_LOOKING.iter().any(|bad| arg == bad || arg.starts_with(&format!("{bad}=")))
        };
        if program == "git" {
            // `git branch` with a name makes a branch; only its bare form looks.
            return match args.first().map(String::as_str) {
                Some("branch") => args[1..].iter().all(|arg| {
                    ["-a", "--all", "-r", "--remotes", "-v", "-vv", "--list", "--show-current"]
                        .contains(&arg.as_str())
                }),
                Some(sub) => GIT_LOOKERS.contains(&sub) && !args.iter().any(writes),
                None => false,
            };
        }
        // `grep -o` only prints; for the others `-o` names a file to write.
        let harmless_o = matches!(program.as_str(), "grep" | "rg");
        LOOKERS.contains(&program.as_str())
            && !args.iter().any(|arg| writes(arg) && !(harmless_o && arg == "-o"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionMode::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-api-policy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("project").join("src")).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        dir
    }

    #[test]
    fn paths_are_judged_by_where_they_really_point() {
        let dir = scratch("paths");
        let project = dir.join("project");
        std::fs::write(project.join("src").join("a.rs"), "").unwrap();
        let root = project.canonicalize().unwrap();

        let existing = locate(&project, "src/a.rs").unwrap();
        assert!(existing.inside);
        assert_eq!(existing.path, root.join("src").join("a.rs"));
        // A file that is not there yet, in a folder that is not there yet.
        let new = locate(&project, "docs/new/notes.md").unwrap();
        assert!(new.inside);
        assert_eq!(new.path, root.join("docs").join("new").join("notes.md"));
        // `..` cannot be used to climb out, however it is dressed up.
        assert!(!locate(&project, "../elsewhere/x.txt").unwrap().inside);
        assert!(!locate(&project, "src/../../elsewhere/x.txt").unwrap().inside);
        assert!(!locate(&project, "nothing/here/../../../elsewhere/x.txt").unwrap().inside);
        assert!(locate(&project, "nothing/../src/a.rs").unwrap().inside);
        // An absolute path is judged the same way.
        assert!(locate(&project, &project.join("src").join("a.rs").to_string_lossy()).unwrap().inside);
        assert!(!locate(&project, &dir.join("elsewhere").to_string_lossy()).unwrap().inside);
        assert!(locate(&project, "  ").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_are_shown_short_and_without_the_windows_prefix() {
        let dir = scratch("shown");
        let project = dir.join("project");
        std::fs::write(project.join("src").join("a.rs"), "").unwrap();
        // Inside the working folder: what is below it, with `/`.
        assert_eq!(shown(&project, &locate(&project, "src/a.rs").unwrap().path), "src/a.rs");
        assert_eq!(shown(&project, &locate(&project, "new/deep/b.rs").unwrap().path), "new/deep/b.rs");
        assert_eq!(shown(&project, &locate(&project, ".").unwrap().path), ".");
        // Outside it: the whole path, as a person would write it.
        let outside = shown(&project, &locate(&project, "../elsewhere/x.txt").unwrap().path);
        assert!(Path::new(&outside).is_absolute() && outside.ends_with("x.txt"), "{outside}");
        assert!(!outside.starts_with(r"\\?\"), "{outside}");
        assert_eq!(plain(r"\\?\C:\Users\me\notes.md"), r"C:\Users\me\notes.md");
        assert_eq!(plain(r"\\?\UNC\server\share\notes.md"), r"\\server\share\notes.md");
        assert_eq!(plain("/home/me/notes.md"), "/home/me/notes.md");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_out_of_the_project_is_outside() {
        let dir = scratch("links");
        let project = dir.join("project");
        let link = project.join("way-out");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(dir.join("elsewhere"), &link);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(dir.join("elsewhere"), &link);
        // Windows only lets some users make links; nothing to check without one.
        if made.is_ok() {
            assert!(!locate(&project, "way-out/secret.txt").unwrap().inside);
            assert!(!locate(&project, "way-out/new/deeper.txt").unwrap().inside);
            assert!(locate(&project, "way-out/../src/a.rs").is_ok());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_permission_table() {
        let read_in = Access::Read { inside: true };
        let read_out = Access::Read { inside: false };
        let write_in = Access::Write { inside: true };
        let write_out = Access::Write { inside: false };
        let command = Access::Command { harmless: false, reach: Reach::Open };
        let asks = |verdict: Verdict| matches!(verdict, Verdict::Ask(_));
        let refuses = |verdict: Verdict| matches!(verdict, Verdict::Refuse(_));
        for mode in PermissionMode::ALL {
            assert_eq!(decide(mode, false, read_in), Verdict::Allow);
        }
        // Ask every time.
        assert!(asks(decide(Ask, false, read_out)));
        assert!(asks(decide(Ask, false, write_in)));
        assert!(asks(decide(Ask, false, write_out)));
        assert!(asks(decide(Ask, false, command)));
        // Auto-accept edits.
        assert!(asks(decide(AcceptEdits, false, read_out)));
        assert_eq!(decide(AcceptEdits, false, write_in), Verdict::Allow);
        assert!(asks(decide(AcceptEdits, false, write_out)));
        assert!(asks(decide(AcceptEdits, false, command)));
        // Plan first.
        assert!(asks(decide(Plan, false, read_out)));
        assert!(refuses(decide(Plan, false, write_in)));
        assert!(refuses(decide(Plan, false, write_out)));
        assert!(asks(decide(Plan, false, command)));
        // Full auto.
        assert_eq!(decide(FullAuto, false, read_out), Verdict::Allow);
        assert_eq!(decide(FullAuto, false, write_in), Verdict::Allow);
        assert!(refuses(decide(FullAuto, false, write_out)));
        assert_eq!(decide(FullAuto, false, command), Verdict::Allow);
        // "Allow for the session" is per kind of action.
        assert_ne!(decide(Ask, false, write_in), decide(Ask, false, write_out));

        // Read-only sessions.
        let harmless = Access::Command { harmless: true, reach: Reach::Open };
        for mode in PermissionMode::ALL {
            assert!(refuses(decide(mode, true, write_in)));
            assert_eq!(decide(mode, true, harmless), Verdict::Allow);
        }
        assert!(asks(decide(Ask, true, command)));
        assert!(asks(decide(Plan, true, command)));
        assert!(refuses(decide(FullAuto, true, command)));
    }

    #[test]
    fn the_permission_table_for_commands_the_system_holds() {
        let held = Access::Command { harmless: false, reach: Reach::Held };
        let held_harmless = Access::Command { harmless: true, reach: Reach::Held };
        let let_out = Access::Command { harmless: false, reach: Reach::LetOut };
        let asks = |verdict: Verdict| matches!(verdict, Verdict::Ask(_));
        let refuses = |verdict: Verdict| matches!(verdict, Verdict::Refuse(_));
        // Held to the project, a command is asked about as before.
        assert!(asks(decide(Ask, false, held)));
        assert!(asks(decide(AcceptEdits, false, held)));
        assert!(asks(decide(Plan, false, held)));
        assert_eq!(decide(FullAuto, false, held), Verdict::Allow);
        // Let out of it: only with the user's yes, which full auto never asks for...
        assert!(asks(decide(Ask, false, let_out)));
        assert!(asks(decide(AcceptEdits, false, let_out)));
        assert!(refuses(decide(Plan, false, let_out)));
        assert!(refuses(decide(FullAuto, false, let_out)));
        // ...and a yes "for the session" to held commands does not cover it.
        assert_ne!(decide(Ask, false, held), decide(Ask, false, let_out));
        // Where nothing may be changed, nothing is let out, whatever it is.
        let let_out_harmless = Access::Command { harmless: true, reach: Reach::LetOut };
        for mode in PermissionMode::ALL {
            assert!(refuses(decide(mode, true, let_out)));
            assert!(refuses(decide(mode, true, let_out_harmless)));
            assert_eq!(decide(mode, true, held_harmless), Verdict::Allow);
        }
        // A command that is held to changing nothing can be any command.
        assert_eq!(decide(FullAuto, true, held), Verdict::Allow);
        assert!(asks(decide(Ask, true, held)));
    }

    #[test]
    fn only_commands_that_look_pass_in_a_read_only_session() {
        for command in [
            "git status",
            "git diff --stat HEAD~1",
            "git log --oneline -5",
            "git show HEAD:src/main.rs",
            "git branch",
            "git branch -a",
            "git rev-parse HEAD",
            "ls -la src",
            "cat Cargo.toml | head -20",
            "rg -n TODO src | wc -l",
            "grep -o foo a.txt",
            "Get-ChildItem -Recurse | Select-String todo",
            "Get-Content README.md",
            "find . -name '*.rs'",
            "type a.txt",
            "dir",
        ] {
            assert!(is_read_only_command(command), "{command}");
        }
        for command in [
            "",
            "rm -rf .",
            "git push",
            "git commit -m x",
            "git branch new-one",
            "git branch -D old",
            "git diff --output=patch.txt",
            "git",
            "ls; rm a",
            "ls && rm a",
            "cat a > b",
            "cat < a",
            "ls | xargs rm",
            "ls |",
            "echo $(rm a)",
            "ls `rm a`",
            "find . -delete",
            "find . -exec rm {} +",
            "rg --pre ./evil x",
            "rg --hostname-bin ./evil x",
            "rg --hostname-bin=./evil x",
            "find . -fprint0 out",
            // PowerShell runs what is in brackets and braces.
            "ls (Remove-Item a)",
            "Get-Content (Remove-Item a)",
            "ls @(Remove-Item a)",
            "Get-ChildItem | Select-String { Remove-Item a }",
            "ls\nrm a",
            "cargo test",
            "Remove-Item a",
        ] {
            assert!(!is_read_only_command(command), "{command}");
        }
    }

    #[test]
    fn extra_dirs_allow_reads_but_keep_writes_outside_project() {
        let root = scratch("extra_dirs_policy");
        let project = root.join("project");
        let extra = root.join("extra_docs");
        let outside = root.join("elsewhere");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let extra_file = extra.join("spec.md");
        std::fs::write(&extra_file, "hello").unwrap();
        let outside_file = outside.join("secret.txt");
        std::fs::write(&outside_file, "nope").unwrap();

        let place_extra =
            locate_with_extras(&project, std::slice::from_ref(&extra), extra_file.to_str().unwrap()).unwrap();
        assert!(!place_extra.inside, "extra dir is not inside the project folder");
        assert!(place_extra.in_extra, "extra dir must be recognized as in_extra");

        // Read in extra dir is treated as inside-allowed across all modes.
        let read_access = Access::Read { inside: place_extra.inside || place_extra.in_extra };
        for mode in [Ask, AcceptEdits, Plan, FullAuto] {
            assert_eq!(decide(mode, false, read_access), Verdict::Allow);
            assert_eq!(decide(mode, true, read_access), Verdict::Allow);
        }

        // Write in extra dir MUST still use `place.inside` only (outside-project!).
        let write_access = Access::Write { inside: place_extra.inside };
        assert!(matches!(decide(FullAuto, false, write_access), Verdict::Refuse(_)));
        assert_eq!(decide(Ask, false, write_access), Verdict::Ask("write:outside"));
        assert_eq!(decide(AcceptEdits, false, write_access), Verdict::Ask("write:outside"));
        assert!(matches!(decide(Plan, false, write_access), Verdict::Refuse(_)));

        // Unlinked outside folder is neither inside nor in_extra.
        let place_out = locate_with_extras(&project, &[extra], outside_file.to_str().unwrap()).unwrap();
        assert!(!place_out.inside);
        assert!(!place_out.in_extra);

        let _ = std::fs::remove_dir_all(&root);
    }
}
