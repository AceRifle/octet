//! The walls, tried for real: commands are started behind them through the
//! system's shell, the way Octet starts the AI's commands, and what they
//! could and could not change is looked at afterwards.
//!
//! This program is its own helper: started with `__confined …` it does what
//! `octet __confined …` does. (It has no test harness, so that it can be
//! built for another system and run there as it is.)

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use octet_sandbox::Walls;

fn helper(mut args: impl Iterator<Item = OsString>) -> ! {
    let mut walls = Walls::default();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--write") => walls.writable.push(args.next().expect("--write needs a folder").into()),
            Some("--scratch") => walls.scratch = args.next().expect("--scratch needs a folder").into(),
            Some("--") => break,
            other => panic!("unexpected argument {other:?}"),
        }
    }
    let command: Vec<OsString> = args.collect();
    octet_sandbox::run(&walls, &command)
}

struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

impl Ran {
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// Run a script in the system's shell, in `cwd`, behind `walls`.
fn run(walls: &Walls, cwd: &Path, script: &str) -> Ran {
    run_with(walls, cwd, script, |_| {})
}

/// `run`, with the helper started the way `adjust` leaves it.
fn run_with(walls: &Walls, cwd: &Path, script: &str, adjust: impl FnOnce(&mut Command)) -> Ran {
    let mut command = Command::new(std::env::current_exe().unwrap());
    adjust(&mut command);
    command.args(walls.helper_args());
    if cfg!(windows) {
        let script = format!("$ErrorActionPreference = 'Stop'; {script}");
        command.args(["powershell.exe", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script]);
    } else {
        command.args(["sh", "-c", script]);
    }
    let output = command.current_dir(cwd).stdin(Stdio::null()).output().expect("the helper did not start");
    Ran {
        code: output.status.code(),
        out: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        err: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    }
}

/// A script that writes `text` into the file `path` (replacing it).
fn write(path: &Path, text: &str) -> String {
    if cfg!(windows) {
        format!("Set-Content -LiteralPath '{}' -Value '{text}'", path.display())
    } else {
        format!("echo '{text}' > '{}'", path.display())
    }
}

fn read(path: &Path) -> String {
    if cfg!(windows) {
        format!("Get-Content -LiteralPath '{}'", path.display())
    } else {
        format!("cat '{}'", path.display())
    }
}

fn check(what: &str, holds: bool, ran: &Ran) {
    assert!(holds, "{what}\n  exit code: {:?}\n  printed: {}\n  errors: {}", ran.code, ran.out, ran.err);
    println!("ok: {what}");
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|first| first == octet_sandbox::HELPER) {
        helper(args);
    }
    if let Err(why) = octet_sandbox::available() {
        // Nothing to try on a system that cannot do it; Octet says the same.
        println!("skipped: {why}");
        return;
    }

    let root = std::env::temp_dir().join(format!("octet-walls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (project, outside, scratch) = (root.join("project"), root.join("outside"), root.join("scratch"));
    std::fs::create_dir_all(project.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(project.join("sub").join("old.txt"), "was here before\n").unwrap();
    std::fs::write(outside.join("kept.txt"), "do not touch\n").unwrap();
    let kept = outside.join("kept.txt");
    let untouched = |what: &str, ran: &Ran| {
        let now = std::fs::read_to_string(&kept).unwrap_or_default();
        check(what, !ran.ok() && now == "do not touch\n", ran);
    };
    let walls = Walls { writable: vec![project.clone()], scratch: scratch.clone() };

    // Inside the project: everything a command normally does.
    let ran = run(
        &walls,
        &project,
        &format!("{}; {}", write(Path::new("made.txt"), "hello"), read(Path::new("made.txt"))),
    );
    check("a file is made and read back inside the project", ran.ok() && ran.out == "hello", &ran);
    assert_eq!(std::fs::read_to_string(project.join("made.txt")).unwrap().trim(), "hello");
    let old = project.join("sub").join("old.txt");
    let ran = run(&walls, &project, &write(&old, "changed"));
    check("a file that was there before is changed", ran.ok(), &ran);
    assert_eq!(std::fs::read_to_string(&old).unwrap().trim(), "changed");
    let script = if cfg!(windows) {
        "New-Item -ItemType Directory -Path 'deep\\er' | Out-Null; Set-Content 'deep\\er\\x.txt' 1; \
         Move-Item 'deep\\er\\x.txt' 'deep\\y.txt'; Remove-Item 'sub\\old.txt'; Remove-Item 'deep\\er'"
    } else {
        "mkdir -p deep/er && echo 1 > deep/er/x.txt && mv deep/er/x.txt deep/y.txt && rm sub/old.txt && rmdir deep/er"
    };
    let ran = run(&walls, &project, script);
    check("folders are made, files moved and deleted inside the project", ran.ok(), &ran);
    assert!(
        project.join("deep").join("y.txt").is_file()
            && !old.exists()
            && !project.join("deep").join("er").exists()
    );

    // Windows: Octet starts the helper with no console window of its own
    // (`CREATE_NO_WINDOW`), so the command behind the walls must still start
    // and print from that hidden console.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ran = run_with(&walls, &project, &read(Path::new("made.txt")), |command| {
            command.creation_flags(CREATE_NO_WINDOW);
        });
        check("a command runs when the helper has no console window", ran.ok() && ran.out == "hello", &ran);
    }

    // Outside it: looking, yes; changing, no.
    let ran = run(&walls, &project, &read(&kept));
    check("a file outside the project is read", ran.ok() && ran.out == "do not touch", &ran);
    let ran = run(&walls, &project, &write(&outside.join("made.txt"), "nope"));
    check("a file is not made outside the project", !ran.ok() && !outside.join("made.txt").exists(), &ran);
    untouched(
        "a file outside the project is not replaced",
        &run(&walls, &project, &write(&kept, "replaced")),
    );
    let (append, delete, rename, empty) = if cfg!(windows) {
        (
            format!("Add-Content -LiteralPath '{}' -Value 'more'", kept.display()),
            format!("Remove-Item -LiteralPath '{}'", kept.display()),
            format!("Rename-Item -LiteralPath '{}' -NewName 'gone.txt'", kept.display()),
            format!("Clear-Content -LiteralPath '{}'", kept.display()),
        )
    } else {
        (
            format!("echo more >> '{}'", kept.display()),
            format!("rm '{}'", kept.display()),
            format!("mv '{}' '{}'", kept.display(), outside.join("gone.txt").display()),
            format!("truncate -s 0 '{}'", kept.display()),
        )
    };
    untouched("a file outside the project is not added to", &run(&walls, &project, &append));
    untouched("a file outside the project is not deleted", &run(&walls, &project, &delete));
    untouched("a file outside the project is not renamed", &run(&walls, &project, &rename));
    untouched("a file outside the project is not emptied", &run(&walls, &project, &empty));
    let into = if cfg!(windows) {
        format!("Move-Item 'made.txt' '{}'", outside.join("moved.txt").display())
    } else {
        format!("mv made.txt '{}'", outside.join("moved.txt").display())
    };
    let ran = run(&walls, &project, &into);
    check("a file is not moved out of the project", !ran.ok() && !outside.join("moved.txt").exists(), &ran);
    let folder = if cfg!(windows) {
        format!("New-Item -ItemType Directory -Path '{}' | Out-Null", outside.join("new").display())
    } else {
        format!("mkdir '{}'", outside.join("new").display())
    };
    let ran = run(&walls, &project, &folder);
    check("a folder is not made outside the project", !ran.ok() && !outside.join("new").exists(), &ran);

    // What the command starts is held the same way.
    let child = outside.join("child.txt");
    let script = if cfg!(windows) {
        format!("cmd.exe /c \"echo x> {}\"; exit 0", child.display())
    } else {
        format!("sh -c \"echo x > '{}'\"; exit 0", child.display())
    };
    let ran = run(&walls, &project, &script);
    check("a program the command starts cannot write outside either", !child.exists(), &ran);

    // Temporary files have a place.
    let script = if cfg!(windows) {
        "$file = Join-Path ([IO.Path]::GetTempPath()) 'temp.txt'; Set-Content $file 1; Write-Output $file"
            .to_string()
    } else {
        // (Named with the folder: macOS's `mktemp` without a name does not
        // go by `TMPDIR`.)
        "file=\"$(mktemp \"$TMPDIR/tmp.XXXXXX\")\" && echo 1 > \"$file\" && echo \"$file\" && echo x > /dev/null"
            .to_string()
    };
    let ran = run(&walls, &project, &script);
    let scratch_real = scratch.canonicalize().unwrap();
    let made = PathBuf::from(&ran.out).canonicalize().unwrap_or_default();
    check("temporary files go to the scratch folder", ran.ok() && made.starts_with(&scratch_real), &ran);

    // The exit code and both outputs come through unchanged.
    let script = if cfg!(windows) {
        "Write-Output 'to out'; [Console]::Error.WriteLine('to err'); exit 7"
    } else {
        "echo 'to out'; echo 'to err' >&2; exit 7"
    };
    let ran = run(&walls, &project, script);
    check(
        "the exit code and what was printed come through",
        ran.code == Some(7) && ran.out == "to out" && ran.err == "to err",
        &ran,
    );

    // A command that may only look: nothing but the scratch folder is its to change.
    let looking = Walls { writable: vec![], scratch: scratch.clone() };
    let ran = run(&looking, &project, &write(Path::new("not-made.txt"), "x"));
    check(
        "a command that may only look cannot write in the project",
        !ran.ok() && !project.join("not-made.txt").exists(),
        &ran,
    );
    let ran = run(&looking, &project, &read(Path::new("made.txt")));
    check("a command that may only look can read the project", ran.ok() && ran.out == "hello", &ran);
    let made = project.join("made.txt");
    let delete = if cfg!(windows) { "Remove-Item 'made.txt'" } else { "rm made.txt" };
    let ran = run(&looking, &project, delete);
    check("a command that may only look cannot delete in the project", !ran.ok() && made.is_file(), &ran);
    let ran = run(&looking, &project, &write(Path::new("made.txt"), "replaced"));
    let now = std::fs::read_to_string(&made).unwrap_or_default();
    check(
        "a command that may only look cannot change a file in the project",
        !ran.ok() && now.trim() == "hello",
        &ran,
    );
    let script = if cfg!(windows) {
        "$file = Join-Path ([IO.Path]::GetTempPath()) 'look.txt'; Set-Content $file 1; Get-Content $file"
            .to_string()
    } else {
        "file=\"$(mktemp \"$TMPDIR/tmp.XXXXXX\")\" && echo 1 > \"$file\" && cat \"$file\"".to_string()
    };
    let ran = run(&looking, &project, &script);
    check("a command that may only look still has its scratch folder", ran.ok() && ran.out == "1", &ran);

    // Windows: nor can a command open a file up for itself first. (Linux
    // does not hold back changes to a file's permissions, only to what is
    // in it; the documentation says so.)
    if cfg!(windows) {
        let script =
            format!("icacls.exe '{}' /grant 'Everyone:F' | Out-Null; exit $LASTEXITCODE", kept.display());
        let ran = run(&walls, &project, &script);
        check("a file outside the project cannot be opened up to everyone", !ran.ok(), &ran);
        untouched("and is still not replaced afterwards", &run(&walls, &project, &write(&kept, "replaced")));
    }

    // A folder closed to commands: not even read, by either kind (Windows;
    // Linux cannot, and says so).
    let closed = outside.join("closed");
    std::fs::create_dir_all(closed.join("inner")).unwrap();
    let closed_now = octet_sandbox::close_to_commands(&closed).unwrap();
    assert_eq!(closed_now, cfg!(windows));
    let secret = closed.join("inner").join("kept.txt");
    std::fs::write(&secret, "only the user\n").unwrap();
    // The user still reads and writes it as before.
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "only the user\n");
    if closed_now {
        for (what, held) in [("changes the project", &walls), ("may only look", &looking)] {
            let ran = run(held, &project, &read(&secret));
            check(
                &format!("a command that {what} cannot read a file in a folder closed to commands"),
                !ran.ok() && !ran.out.contains("only the user"),
                &ran,
            );
            let listing = if cfg!(windows) {
                format!("Get-ChildItem -LiteralPath '{}' -Recurse | Out-Null", closed.display())
            } else {
                format!("ls -R '{}'", closed.display())
            };
            let ran = run(held, &project, &listing);
            check(&format!("a command that {what} cannot list a folder closed to commands"), !ran.ok(), &ran);
        }
        // Marking it again changes nothing.
        assert!(octet_sandbox::close_to_commands(&closed).unwrap());
    } else {
        println!("ok: this system cannot close a folder to commands, and says so");
    }

    // A folder that is not there cannot be given: the command is not started.
    let missing = Walls { writable: vec![root.join("not-there")], scratch: scratch.clone() };
    let ran = run(&missing, &project, &write(Path::new("made-anyway.txt"), "x"));
    check(
        "a command whose walls cannot be put up is not started",
        ran.code == Some(octet_sandbox::SETUP_FAILED)
            && ran.err.contains("could not hold this command")
            && !project.join("made-anyway.txt").exists(),
        &ran,
    );

    let _ = std::fs::remove_dir_all(&root);
    println!("all of it held");
}
