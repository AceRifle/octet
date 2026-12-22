//! Tests of the file tools.

use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("octet-api-tools-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

fn call(cwd: &Path, name: &str, input: Value) -> Outcome {
    match access(cwd, &[], name, &input, false) {
        Ok((_, Some(place))) => run(cwd, name, &input, &place),
        Ok((_, None)) => Outcome::error("not a file tool"),
        Err(problem) => Outcome::error(problem),
    }
}

#[test]
fn edits_match_exactly_once_or_say_why_not() {
    assert_eq!(apply_edit("a b a", "b", "c", false), Ok(("a c a".into(), 1)));
    assert_eq!(apply_edit("a b a", "a", "x", true), Ok(("x b x".into(), 2)));
    let twice = apply_edit("a b a", "a", "x", false).unwrap_err();
    assert!(twice.contains("2 places"), "{twice}");
    assert!(apply_edit("a b a", "z", "x", false).unwrap_err().contains("not found"));
    assert!(apply_edit("a", "", "x", false).unwrap_err().contains("empty"));
    assert!(apply_edit("a", "a", "a", false).unwrap_err().contains("the same"));
    // Line breaks and indentation count.
    assert!(apply_edit("fn a() {\n    1\n}", "fn a() {\n  1\n}", "x", false).is_err());
    assert_eq!(apply_edit("fn a() {\n    1\n}", "{\n    1\n}", "{ 2 }", false).unwrap().0, "fn a() { 2 }");
}

#[test]
fn files_are_read_in_numbered_parts() {
    let text = (1..=5).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    assert_eq!(
        numbered(&text, 1, None),
        "     1\tline 1\n     2\tline 2\n     3\tline 3\n     4\tline 4\n     5\tline 5\n"
    );
    let part = numbered(&text, 2, Some(2));
    assert!(part.starts_with("     2\tline 2\n     3\tline 3\n"), "{part}");
    assert!(part.contains("Showing lines 2–3 of 5. Read on with offset 4."), "{part}");
    assert_eq!(numbered(&text, 9, None), "(the file has only 5 lines)");
    assert_eq!(numbered("", 1, None), "(the file is empty)");
    // The caps: 2000 lines, and about 100 KiB.
    let long = "x\n".repeat(2500);
    assert!(numbered(&long, 1, Some(100_000)).contains("Showing lines 1–2000 of 2500."));
    let wide = format!("{}\n", "y".repeat(1000)).repeat(500);
    let capped = numbered(&wide, 1, None);
    assert!(capped.len() <= READ_MAX_BYTES + 200, "{}", capped.len());
    assert!(capped.contains("Read on with offset"));
}

#[test]
fn the_file_tools_work_on_a_folder() {
    let dir = scratch("files");
    std::fs::write(dir.join(".gitignore"), "ignored/\n*.log\n").unwrap();
    std::fs::create_dir_all(dir.join("ignored")).unwrap();
    std::fs::write(dir.join("ignored").join("secret.rs"), "fn needle() {}\n").unwrap();
    std::fs::write(dir.join("debug.log"), "needle\n").unwrap();
    std::fs::write(dir.join("picture.bin"), [1u8, 0, 2, 0]).unwrap();

    let made = call(
        &dir,
        WRITE_FILE,
        json!({ "path": "src/deep/a.rs", "content": "fn needle() {}\nfn other() {}\n" }),
    );
    assert!(!made.is_error && made.output.starts_with("Created"), "{made:?}");
    std::fs::write(dir.join("src").join("b.txt"), "no match here\nNeedle with a capital\n").unwrap();

    let read = call(&dir, READ_FILE, json!({ "path": "src/deep/a.rs" }));
    assert_eq!(read.output, "     1\tfn needle() {}\n     2\tfn other() {}\n");
    assert!(call(&dir, READ_FILE, json!({ "path": "picture.bin" })).output.contains("not a text file"));
    assert!(call(&dir, READ_FILE, json!({ "path": "nope.txt" })).is_error);
    assert!(call(&dir, READ_FILE, json!({})).output.contains("needs a `path`"));

    let edited =
        call(&dir, EDIT_FILE, json!({ "path": "src/deep/a.rs", "old_text": "other", "new_text": "another" }));
    assert!(!edited.is_error, "{edited:?}");
    assert_eq!(
        std::fs::read_to_string(dir.join("src/deep/a.rs")).unwrap(),
        "fn needle() {}\nfn another() {}\n"
    );
    let missing =
        call(&dir, EDIT_FILE, json!({ "path": "src/deep/a.rs", "old_text": "gone", "new_text": "x" }));
    assert!(missing.is_error && missing.output.contains("not found"));

    let listed = call(&dir, LIST_FILES, json!({}));
    assert_eq!(
        listed.output, ".gitignore\npicture.bin\nsrc/b.txt\nsrc/deep/a.rs\n",
        "ignored files are left out"
    );
    assert_eq!(call(&dir, LIST_FILES, json!({ "pattern": "*.rs" })).output, "src/deep/a.rs\n");
    assert_eq!(
        call(&dir, LIST_FILES, json!({ "path": "src", "pattern": "deep/*" })).output,
        "src/deep/a.rs\n"
    );
    assert_eq!(call(&dir, LIST_FILES, json!({ "pattern": "*.md" })).output, "(no files)");

    let found = call(&dir, SEARCH, json!({ "pattern": "[Nn]eedle" }));
    assert_eq!(found.output, "src/b.txt:2: Needle with a capital\nsrc/deep/a.rs:1: fn needle() {}\n");
    assert_eq!(call(&dir, SEARCH, json!({ "pattern": "needle", "glob": "*.txt" })).output, "(no matches)");
    assert_eq!(
        call(&dir, SEARCH, json!({ "pattern": "fn", "path": "src/deep/a.rs" })).output,
        "src/deep/a.rs:1: fn needle() {}\nsrc/deep/a.rs:2: fn another() {}\n"
    );
    assert!(call(&dir, SEARCH, json!({ "pattern": "(" })).output.contains("not a regular expression"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_huge_file_is_refused_before_it_is_read() {
    let dir = scratch("huge");
    // Given its size without writing it, so the test stays quick.
    std::fs::File::create(dir.join("huge.log")).unwrap().set_len(READ_MAX_FILE + 1024 * 1024).unwrap();
    let refused = call(&dir, READ_FILE, json!({ "path": "huge.log" }));
    assert!(refused.is_error);
    assert_eq!(
        refused.output,
        "huge.log is 51 MiB, which is too large to read this way. Use search, or a command, to look into it."
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tools_name_files_the_way_a_person_would() {
    let dir = scratch("names");
    let made = call(&dir, WRITE_FILE, json!({ "path": "docs/notes.md", "content": "a\nb\nc\n" }));
    assert_eq!(made.output, "Created docs/notes.md (3 lines).");
    let again =
        call(&dir, WRITE_FILE, json!({ "path": dir.join("docs").join("notes.md"), "content": "a\n" }));
    assert_eq!(again.output, "Replaced docs/notes.md (1 lines).");
    let edited = call(&dir, EDIT_FILE, json!({ "path": "docs/notes.md", "old_text": "a", "new_text": "b" }));
    assert_eq!(edited.output, "Changed docs/notes.md (1 place).");
    assert_eq!(
        call(&dir, READ_FILE, json!({ "path": "docs" })).output,
        "docs is a folder. Use list_files to see what is in it."
    );
    let missing = call(&dir, READ_FILE, json!({ "path": "docs/none.md" })).output;
    assert!(missing.starts_with("Cannot read docs/none.md:"), "{missing}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_read_only_session_is_not_offered_the_changing_tools() {
    let names =
        |read_only| definitions(read_only, false).into_iter().map(|tool| tool.name).collect::<Vec<_>>();
    assert_eq!(names(false), [READ_FILE, WRITE_FILE, EDIT_FILE, LIST_FILES, SEARCH, RUN_COMMAND]);
    assert_eq!(names(true), [READ_FILE, LIST_FILES, SEARCH, RUN_COMMAND]);
}

#[test]
fn a_command_can_only_ask_to_be_let_out_where_it_is_held() {
    let run_command = |read_only, held| {
        let tool = definitions(read_only, held).into_iter().find(|tool| tool.name == RUN_COMMAND).unwrap();
        (
            tool.description.contains("holds the command"),
            tool.schema["properties"].get(ALLOW_OUTSIDE).is_some(),
        )
    };
    // Not held: nothing is said about walls that are not there.
    assert_eq!(run_command(false, false), (false, false));
    assert_eq!(run_command(false, true), (true, true));
    // A session that only looks is held, and has no way out to ask for.
    assert_eq!(run_command(true, true), (true, false));

    let dir = scratch("reach");
    let reach = |input: Value, held| match access(&dir, &[], RUN_COMMAND, &input, held).unwrap().0 {
        Access::Command { reach, .. } => reach,
        other => panic!("{other:?}"),
    };
    assert_eq!(reach(json!({ "command": "npm test" }), true), Reach::Held);
    assert_eq!(reach(json!({ "command": "npm install", "allow_outside_writes": true }), true), Reach::LetOut);
    assert_eq!(reach(json!({ "command": "npm install", "allow_outside_writes": false }), true), Reach::Held);
    // Only a plain yes counts.
    assert_eq!(reach(json!({ "command": "npm install", "allow_outside_writes": "yes" }), true), Reach::Held);
    // Where nothing holds a command, asking changes nothing.
    assert_eq!(reach(json!({ "command": "npm install", "allow_outside_writes": true }), false), Reach::Open);
    let _ = std::fs::remove_dir_all(&dir);
}
