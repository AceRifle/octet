//! The one-off runs Octet starts to have a small model write a thread's
//! name or suggest a commit message (`octet_backend::one_answer`).
//!
//! - Claude Code: `-p --input-format text … --output-format json
//!   --no-session-persistence …`, the question on standard input, answered
//!   with one JSON result.
//! - Codex: `exec --ephemeral … --output-last-message <file> -`, the
//!   question on standard input (`-`), the answer written to that file.
//! - The services reached with an API key: a request whose system prompt is
//!   Octet's for these texts (see `api_server`).
//!
//! Each start is written to the record as `{ who: "claude-one-shot" |
//! "codex-one-shot", args, profile, settings, cwd, stdin, in_args }` (never
//! as `claude` or `codex`, which are the conversations' starts): `stdin` is
//! the question as it arrived on standard input, `in_args` whether any of
//! the arguments held it or a piece of it (it must not).
//!
//! What is answered (see [`answer`]): a thread's name only when the
//! person's first message carries `[name:<text>]` (then `Title: "<text>."`,
//! as a model might put it); a commit message and a pull request from the
//! changed files they are asked about. Anything else is refused, so a
//! thread whose first message has no such cue keeps the name it had.
//!
//! Two files in Octet's home folder change how the fake Claude Code and
//! Codex answer: `fake-one-answer-slow` makes them take a minute (Octet
//! gives up long before), `fake-one-answer-fail` makes them fail.

use std::time::Duration;

use serde_json::{json, Value};

use crate::{arg_value, octet_home, record};

/// What the question asks for, answered; `Err` with why not.
pub fn answer(question: &str) -> Result<String, String> {
    if question.contains("Write a short name for this conversation") {
        let message = between(question, "The person's first message:\n<<<\n", "\n>>>").unwrap_or_default();
        let Some(start) = message.find("[name:") else {
            return Err("The stand-in names a thread only when its first message says [name:…].".into());
        };
        let rest = &message[start + "[name:".len()..];
        let name = rest.split(']').next().unwrap_or_default();
        return Ok(format!("Title: \"{name}.\""));
    }
    let files = between(question, "The changed files:\n<<<\n", "\n>>>").unwrap_or_default();
    let first = files.lines().next().unwrap_or("nothing").split(" (").next().unwrap_or("nothing").to_string();
    let count = files.lines().filter(|line| !line.trim().is_empty()).count();
    if question.contains("Write a git commit message") {
        return Ok(format!("Change {first}.\n\nWritten from the changes of {count} file(s)."));
    }
    if question.contains("Write the title and the description of a pull request") {
        let commits = between(question, "The messages of its commits:\n<<<\n", "\n>>>").unwrap_or_default();
        let commits = commits.split("\n---\n").filter(|commit| !commit.trim().is_empty()).count();
        return Ok(format!(
            "Change {first}\n\nThis changes {count} file(s), after {commits} commit(s) of the thread's."
        ));
    }
    Err("The stand-in does not know what is asked.".into())
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let to = text[from..].find(end)? + from;
    Some(&text[from..to])
}

/// How the cues in Octet's home folder say to answer.
enum Cue {
    Answer,
    Slow,
    Fail,
}

fn cue() -> Cue {
    let has = |name: &str| octet_home().is_some_and(|home| home.join(name).is_file());
    if has("fake-one-answer-slow") {
        Cue::Slow
    } else if has("fake-one-answer-fail") {
        Cue::Fail
    } else {
        Cue::Answer
    }
}

/// The question, as the real programs read it here: all of standard input.
fn question_on_stdin() -> String {
    let mut text = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text);
    text
}

/// Whether an argument holds the question or a piece of it (more than a
/// word: the model's name or a flag may well appear in a diff).
fn held_by_args(args: &[String], question: &str) -> bool {
    let question = question.trim();
    !question.is_empty()
        && args.iter().any(|arg| {
            let arg = arg.trim();
            arg.contains(question) || (arg.chars().count() >= 24 && question.contains(arg))
        })
}

fn start_record(who: &str, args: &[String], profile_env: &str, settings: Option<Value>, question: &str) {
    record(json!({
        "who": who,
        "args": args,
        "profile": std::env::var(profile_env).ok(),
        "settings": settings,
        "cwd": std::env::current_dir().ok().map(|dir| dir.to_string_lossy().into_owned()),
        "stdin": question,
        "in_args": held_by_args(args, question),
        "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
    }));
}

/// Claude Code's `-p --input-format text … --output-format json`, the
/// question on standard input.
pub fn claude(args: &[String]) -> i32 {
    let question = question_on_stdin();
    let settings = arg_value(args, "--settings")
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    start_record("claude-one-shot", args, "CLAUDE_CONFIG_DIR", settings, &question);
    let said = match cue() {
        Cue::Slow => {
            std::thread::sleep(Duration::from_secs(60));
            answer(&question)
        }
        Cue::Fail => Err("API Error: 500 the stand-in was told to fail".to_string()),
        Cue::Answer => answer(&question),
    };
    let (text, is_error) = match &said {
        Ok(text) => (text.clone(), false),
        Err(why) => (why.clone(), true),
    };
    println!(
        "{}",
        json!({ "type": "result", "subtype": "success", "is_error": is_error, "result": text,
                "session_id": crate::new_session_id(), "num_turns": 1,
                "usage": { "input_tokens": 10, "output_tokens": 5 } })
    );
    i32::from(is_error)
}

/// Codex's `exec --ephemeral … --output-last-message <file> -`, the
/// question on standard input.
pub fn codex(args: &[String]) -> i32 {
    // As Codex: the prompt `-` (or none) is read from standard input.
    let from_stdin = args.last().map(String::as_str) == Some("-");
    let question = if from_stdin { question_on_stdin() } else { String::new() };
    start_record("codex-one-shot", args, "CODEX_HOME", None, &question);
    if !args.iter().any(|arg| arg == "--ephemeral") || !from_stdin {
        eprintln!("the stand-in's Codex runs only throw-away runs, the prompt on standard input");
        return 2;
    }
    let said = match cue() {
        Cue::Slow => {
            std::thread::sleep(Duration::from_secs(60));
            answer(&question)
        }
        Cue::Fail => Err("stream error: the stand-in was told to fail".to_string()),
        Cue::Answer => answer(&question),
    };
    match said {
        Ok(text) => {
            if let Some(file) = arg_value(args, "--output-last-message") {
                if std::fs::write(file, &text).is_err() {
                    return 1;
                }
            }
            println!("{text}");
            0
        }
        Err(why) => {
            eprintln!("ERROR: {why}");
            1
        }
    }
}
