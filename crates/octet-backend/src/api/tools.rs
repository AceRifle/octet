//! The tools Octet gives a model it talks to directly: reading, writing and
//! editing files, listing and searching them, and running commands.

use std::path::{Path, PathBuf};

use globset::{Glob, GlobMatcher};
use ignore::WalkBuilder;
use serde_json::{json, Value};

use super::policy::{is_read_only_command, locate_with_extras, shown, Access, Place, Reach};
use super::wire::ToolDef;

pub const READ_FILE: &str = "read_file";
pub const WRITE_FILE: &str = "write_file";
pub const EDIT_FILE: &str = "edit_file";
pub const LIST_FILES: &str = "list_files";
pub const SEARCH: &str = "search";
pub const RUN_COMMAND: &str = "run_command";
/// The setting of `run_command` that asks for the command to be let out of
/// the working folder.
pub const ALLOW_OUTSIDE: &str = "allow_outside_writes";

const READ_MAX_LINES: usize = 2000;
const READ_MAX_BYTES: usize = 100 * 1024;
/// Files larger than this are not read at all.
const READ_MAX_FILE: u64 = 50 * 1024 * 1024;
const LIST_MAX: usize = 500;
const SEARCH_MAX: usize = 200;
/// Files larger than this are not searched.
const SEARCH_MAX_FILE: u64 = 2 * 1024 * 1024;
const LINE_MAX_CHARS: usize = 300;

/// What a tool call came to: the text (and optional inline image, such as a
/// Computer Use screenshot) the model is given.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub output: String,
    pub is_error: bool,
    pub image: Option<octet_core::proto::ToolImage>,
}

impl Outcome {
    pub fn ok(output: impl Into<String>) -> Self {
        Self { output: output.into(), is_error: false, image: None }
    }
    pub fn error(output: impl Into<String>) -> Self {
        Self { output: output.into(), is_error: true, image: None }
    }
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> ToolDef {
    ToolDef {
        name: name.into(),
        description: description.into(),
        schema: json!({ "type": "object", "properties": properties, "required": required }),
        deferred: false,
    }
}

/// The tools on offer. A read-only session is not offered the two that
/// change files at all.
pub fn definitions(read_only: bool, held: bool) -> Vec<ToolDef> {
    let mut tools = vec![tool(
        READ_FILE,
        "Read a text file. The lines come back numbered. At most 2000 lines are returned at a time; use \
         offset and limit to read a long file in parts.",
        json!({
            "path": { "type": "string", "description": "The file, relative to the working folder or absolute." },
            "offset": { "type": "integer", "description": "The first line to read, counting from 1." },
            "limit": { "type": "integer", "description": "How many lines to read." },
        }),
        &["path"],
    )];
    if !read_only {
        tools.push(tool(
            WRITE_FILE,
            "Create a file, or replace everything in an existing one, with the given content. Folders \
             that are missing are made. To change part of a file use edit_file instead.",
            json!({
                "path": { "type": "string", "description": "The file, relative to the working folder or absolute." },
                "content": { "type": "string", "description": "The whole new content of the file." },
            }),
            &["path", "content"],
        ));
        tools.push(tool(
            EDIT_FILE,
            "Replace text in a file. old_text must match the file exactly, including spaces and line \
             breaks, and must match in one place only unless replace_all is true. Read the file first.",
            json!({
                "path": { "type": "string", "description": "The file, relative to the working folder or absolute." },
                "old_text": { "type": "string", "description": "The exact text to replace." },
                "new_text": { "type": "string", "description": "What to put in its place." },
                "replace_all": { "type": "boolean", "description": "Replace every match instead of exactly one." },
            }),
            &["path", "old_text", "new_text"],
        ));
    }
    tools.push(tool(
        LIST_FILES,
        "List the files under a folder, leaving out what .gitignore leaves out. pattern is a glob such \
         as `**/*.rs` or `src/*.ts`, matched against each file's path below the folder.",
        json!({
            "path": { "type": "string", "description": "The folder to list. Default: the working folder." },
            "pattern": { "type": "string", "description": "Only list files whose path matches this glob." },
        }),
        &[],
    ));
    tools.push(tool(
        SEARCH,
        "Search the text files under a folder (or one file) with a regular expression, leaving out what \
         .gitignore leaves out. Matches come back as `path:line: text`.",
        json!({
            "pattern": { "type": "string", "description": "The regular expression to look for." },
            "path": { "type": "string", "description": "The folder or file to search. Default: the working folder." },
            "glob": { "type": "string", "description": "Only search files whose path matches this glob." },
        }),
        &["pattern"],
    ));
    let mut command = json!({
        "command": { "type": "string", "description": "The command line to run." },
        "timeout_seconds": { "type": "integer", "description": "How long it may take. Default 120, at most 600." },
    });
    let mut about =
        "Run a command in the working folder and get back its exit code and what it printed. The \
         command runs in the shell named in your instructions, without a terminal: it cannot ask \
         questions. It is stopped when it takes longer than the timeout."
            .to_string();
    if held {
        about.push_str(
            " The system holds the command to the working folder: it can read anything, but it can only \
             change files inside the working folder, and its temporary files go to a folder of their own.",
        );
        if !read_only {
            about.push_str(
                " A command that fails because it was not allowed to write somewhere else (a shared \
                 package cache, a tool in the home folder) can be run again with allow_outside_writes.",
            );
            command[ALLOW_OUTSIDE] = json!({
                "type": "boolean",
                "description": "Run the command without holding it to the working folder, because it has to \
                    change something elsewhere. The user is asked first. Leave it out unless it is needed.",
            });
        }
    }
    tools.push(tool(RUN_COMMAND, &about, command, &["command"]));
    tools
}

pub fn is_builtin(name: &str) -> bool {
    [READ_FILE, WRITE_FILE, EDIT_FILE, LIST_FILES, SEARCH, RUN_COMMAND].contains(&name)
}

fn text<'a>(input: &'a Value, name: &str) -> Option<&'a str> {
    input.get(name).and_then(Value::as_str)
}

/// What a call to one of Octet's own tools is about to do, and where. An
/// `Err` is told to the model as it is (a missing path, say).
pub fn access(
    cwd: &Path,
    extra_dirs: &[PathBuf],
    name: &str,
    input: &Value,
    held: bool,
) -> Result<(Access, Option<Place>), String> {
    let place = |default: Option<&str>| -> Result<Place, String> {
        let given = text(input, "path").filter(|path| !path.trim().is_empty()).or(default);
        locate_with_extras(cwd, extra_dirs, given.ok_or("This tool needs a `path`.")?)
    };
    match name {
        READ_FILE => {
            place(None).map(|place| (Access::Read { inside: place.inside || place.in_extra }, Some(place)))
        }
        LIST_FILES | SEARCH => place(Some("."))
            .map(|place| (Access::Read { inside: place.inside || place.in_extra }, Some(place))),
        WRITE_FILE | EDIT_FILE => {
            place(None).map(|place| (Access::Write { inside: place.inside }, Some(place)))
        }
        RUN_COMMAND => {
            let command = text(input, "command").filter(|command| !command.trim().is_empty());
            let command = command.ok_or("This tool needs a `command`.")?;
            let reach = match (held, wants_out(input)) {
                (false, _) => Reach::Open,
                (true, false) => Reach::Held,
                (true, true) => Reach::LetOut,
            };
            Ok((Access::Command { harmless: is_read_only_command(command), reach }, None))
        }
        other => Err(format!("There is no tool called `{other}`.")),
    }
}

/// Whether a call to `run_command` asks to be let out of the working folder.
pub fn wants_out(input: &Value) -> bool {
    input.get(ALLOW_OUTSIDE).and_then(Value::as_bool).unwrap_or(false)
}

/// Carry out a file tool. (Commands are run by `command::run`.) Blocking.
pub fn run(cwd: &Path, name: &str, input: &Value, place: &Place) -> Outcome {
    let result = match name {
        READ_FILE => read_file(cwd, &place.path, input),
        WRITE_FILE => write_file(cwd, &place.path, input),
        EDIT_FILE => edit_file(cwd, &place.path, input),
        LIST_FILES => list_files(cwd, &place.path, text(input, "pattern")),
        SEARCH => search(cwd, &place.path, input),
        other => Err(format!("There is no tool called `{other}`.")),
    };
    match result {
        Ok(output) => Outcome::ok(output),
        Err(problem) => Outcome::error(problem),
    }
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|byte| *byte == 0)
}

fn read_file(cwd: &Path, path: &Path, input: &Value) -> Result<String, String> {
    let name = shown(cwd, path);
    if path.is_dir() {
        return Err(format!("{name} is a folder. Use list_files to see what is in it."));
    }
    // A huge file is not taken into memory to show 2000 lines of it.
    let size = path.metadata().map(|meta| meta.len()).unwrap_or(0);
    if size > READ_MAX_FILE {
        return Err(format!(
            "{name} is {} MiB, which is too large to read this way. Use search, or a command, to look \
             into it.",
            size / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("Cannot read {name}: {err}"))?;
    if looks_binary(&bytes) {
        return Err(format!("{name} is not a text file, so it cannot be read this way."));
    }
    let content = String::from_utf8_lossy(&bytes);
    let number = |name: &str| input.get(name).and_then(Value::as_u64).map(|n| n as usize);
    Ok(numbered(&content, number("offset").unwrap_or(1), number("limit")))
}

/// Lines `offset…` of `content`, numbered, within the caps.
pub fn numbered(content: &str, offset: usize, limit: Option<usize>) -> String {
    let total = content.lines().count();
    if total == 0 {
        return "(the file is empty)".into();
    }
    let first = offset.max(1);
    if first > total {
        return format!("(the file has only {total} lines)");
    }
    let wanted = limit.unwrap_or(READ_MAX_LINES).clamp(1, READ_MAX_LINES);
    let mut out = String::new();
    let mut last = first - 1;
    for (index, line) in content.lines().enumerate().skip(first - 1).take(wanted) {
        let entry = format!("{:>6}\t{line}\n", index + 1);
        if !out.is_empty() && out.len() + entry.len() > READ_MAX_BYTES {
            break;
        }
        // One enormous line is cut rather than left out.
        if entry.len() > READ_MAX_BYTES {
            let cut: String = entry.chars().take(READ_MAX_BYTES / 4).collect();
            out.push_str(&cut);
            out.push_str("… (line cut short)\n");
        } else {
            out.push_str(&entry);
        }
        last = index + 1;
    }
    if last < total {
        out.push_str(&format!(
            "\n(Showing lines {first}–{last} of {total}. Read on with offset {}.)\n",
            last + 1
        ));
    }
    out
}

fn write_file(cwd: &Path, path: &Path, input: &Value) -> Result<String, String> {
    let content = text(input, "content").ok_or("This tool needs `content`.")?;
    let name = shown(cwd, path);
    if path.is_dir() {
        return Err(format!("{name} is a folder."));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot make the folder {}: {err}", shown(cwd, parent)))?;
    }
    let existed = path.exists();
    std::fs::write(path, content).map_err(|err| format!("Cannot write {name}: {err}"))?;
    let lines = content.lines().count();
    Ok(format!("{} {name} ({lines} lines).", if existed { "Replaced" } else { "Created" }))
}

/// `content` with `old` replaced by `new`, and how many places changed.
pub fn apply_edit(content: &str, old: &str, new: &str, replace_all: bool) -> Result<(String, usize), String> {
    if old.is_empty() {
        return Err("old_text is empty. Give the exact text to replace.".into());
    }
    if old == new {
        return Err("old_text and new_text are the same, so nothing would change.".into());
    }
    match content.matches(old).count() {
        0 => Err("old_text was not found in the file. It must match exactly, including spaces and line \
                  breaks. Read the file again and copy the text from it."
            .into()),
        1 => Ok((content.replacen(old, new, 1), 1)),
        places if replace_all => Ok((content.replace(old, new), places)),
        places => Err(format!(
            "old_text matches in {places} places. Add more of the surrounding text so that it matches \
             one place only, or set replace_all to change them all."
        )),
    }
}

fn edit_file(cwd: &Path, path: &Path, input: &Value) -> Result<String, String> {
    let name = shown(cwd, path);
    let old = text(input, "old_text").ok_or("This tool needs `old_text`.")?;
    let new = text(input, "new_text").ok_or("This tool needs `new_text`.")?;
    let replace_all = input.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
    let bytes = std::fs::read(path).map_err(|err| format!("Cannot read {name}: {err}"))?;
    if looks_binary(&bytes) {
        return Err(format!("{name} is not a text file."));
    }
    let content = String::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text."))?;
    let (changed, places) = apply_edit(&content, old, new, replace_all)?;
    std::fs::write(path, changed).map_err(|err| format!("Cannot write {name}: {err}"))?;
    Ok(format!("Changed {name} ({places} {}).", if places == 1 { "place" } else { "places" }))
}

fn glob(pattern: Option<&str>) -> Result<Option<GlobMatcher>, String> {
    let Some(pattern) = pattern.map(str::trim).filter(|pattern| !pattern.is_empty()) else { return Ok(None) };
    // `*.rs` is meant anywhere below the folder, as in a shell with globstar.
    let pattern = if pattern.contains('/') { pattern.to_string() } else { format!("**/{pattern}") };
    Glob::new(&pattern)
        .map(|glob| Some(glob.compile_matcher()))
        .map_err(|err| format!("`{pattern}` is not a pattern Octet understands: {err}"))
}

/// The files under `base` that git would not ignore, with their paths below
/// `base` written with `/`.
fn files(base: &Path) -> impl Iterator<Item = (PathBuf, String)> + '_ {
    WalkBuilder::new(base)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .sort_by_file_path(|a, b| a.cmp(b))
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(move |entry| {
            let below = entry.path().strip_prefix(base).unwrap_or(entry.path());
            let shown = below.to_string_lossy().replace('\\', "/");
            (entry.into_path(), shown)
        })
}

/// What goes in front of the files found under `base`, so that each is
/// shown the way `shown` shows a path.
fn shown_base(cwd: &Path, base: &Path) -> String {
    match shown(cwd, base).as_str() {
        "." => String::new(),
        folder => format!("{}/", folder.trim_end_matches(['/', '\\'])),
    }
}

fn list_files(cwd: &Path, base: &Path, pattern: Option<&str>) -> Result<String, String> {
    if !base.is_dir() {
        return Err(format!("{} is not a folder.", shown(cwd, base)));
    }
    let matcher = glob(pattern)?;
    let prefix = shown_base(cwd, base);
    let mut out = String::new();
    let mut count = 0;
    for (_, below) in files(base) {
        if matcher.as_ref().is_some_and(|matcher| !matcher.is_match(&below)) {
            continue;
        }
        if count == LIST_MAX {
            out.push_str(&format!(
                "\n(Only the first {LIST_MAX} are shown. Narrow it down with path or pattern.)\n"
            ));
            return Ok(out);
        }
        out.push_str(&prefix);
        out.push_str(&below);
        out.push('\n');
        count += 1;
    }
    Ok(if count == 0 { "(no files)".into() } else { out })
}

fn search(cwd: &Path, base: &Path, input: &Value) -> Result<String, String> {
    let pattern =
        text(input, "pattern").filter(|pattern| !pattern.is_empty()).ok_or("This tool needs a `pattern`.")?;
    let regex = regex::RegexBuilder::new(pattern)
        .size_limit(10 * 1024 * 1024)
        .build()
        .map_err(|err| format!("`{pattern}` is not a regular expression Octet understands: {err}"))?;
    let matcher = glob(text(input, "glob"))?;
    let prefix = shown_base(cwd, base);
    // One file can be searched as well as a folder.
    let candidates: Box<dyn Iterator<Item = (PathBuf, String)>> = if base.is_file() {
        let shown = prefix.trim_end_matches('/').to_string();
        Box::new(std::iter::once((base.to_path_buf(), shown)))
    } else if base.is_dir() {
        Box::new(files(base).map(|(path, below)| (path, format!("{prefix}{below}"))))
    } else {
        return Err(format!("{} does not exist.", shown(cwd, base)));
    };
    let mut out = String::new();
    let mut count = 0;
    for (path, shown) in candidates {
        if matcher.as_ref().is_some_and(|matcher| !matcher.is_match(&shown) && !matcher.is_match(&path)) {
            continue;
        }
        if path.metadata().map(|meta| meta.len() > SEARCH_MAX_FILE).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if looks_binary(&bytes) {
            continue;
        }
        for (index, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            if !regex.is_match(line) {
                continue;
            }
            if count == SEARCH_MAX {
                out.push_str(&format!(
                    "\n(Only the first {SEARCH_MAX} matches are shown. Narrow the search down.)\n"
                ));
                return Ok(out);
            }
            let line = line.trim_end();
            let clipped: String = line.chars().take(LINE_MAX_CHARS).collect();
            let more = if line.chars().count() > LINE_MAX_CHARS { "…" } else { "" };
            out.push_str(&format!("{shown}:{}: {clipped}{more}\n", index + 1));
            count += 1;
        }
    }
    Ok(if count == 0 { "(no matches)".into() } else { out })
}

#[cfg(test)]
mod tests;
