//! The words of a command with secrets, and what it printed: the pure part
//! of the AI's `secret_run` (see `secrets`).
//!
//! - [`read`] finds every `$secret(name)` in a command as the shell that
//!   runs it would see it: bare, inside double quotes, or inside single
//!   quotes, where neither shell fills anything in (sh: single quotes hold
//!   everything up to the next one; Windows PowerShell: `''` inside them is
//!   a quote, and the typographic quotes count as quotes). A `$( … )` (and
//!   in sh a backtick) inside double quotes is read as a command of its own.
//! - [`rewrite`] turns each into a reference to the variable that holds the
//!   value for that one command (`${OCTET_SECRET_VALUE_API_TOKEN}` for sh,
//!   `${env:OCTET_SECRET_VALUE_API_TOKEN}` for Windows PowerShell): the value is
//!   never written into the command.
//! - [`clean`] replaces every used value in what the command printed, as it
//!   is and in the common disguises, with `[secret name]`.
//!
//! None of this is a wall: the person's yes to the whole command is.

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine as _;
use zeroize::Zeroizing;

/// What the AI writes where a value belongs.
pub(super) const OPENS: &str = "$secret(";
/// What every variable that carries a value to a command starts with.
pub(super) const VARIABLE_PREFIX: &str = octet_backend::process::SECRET_VAR_PREFIX;
/// The shortest disguise or line of a value that is cleaned: shorter text
/// would be cut out of ordinary output (the shortest value is as long).
const SHORTEST: usize = octet_accounts::secrets::SECRET_VALUE_MIN;
/// How long a name found in a command may be before it is cut, for the
/// sentence that says there is no such secret.
const NAME_SHOWN: usize = 64;

/// The shell a command runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shell {
    Sh,
    PowerShell,
}

impl Shell {
    /// The shell the AI's commands run in on this system (as
    /// `api::command::shell_name` says it).
    pub(super) fn here() -> Shell {
        if cfg!(windows) {
            Shell::PowerShell
        } else {
            Shell::Sh
        }
    }

    fn single_quote(self, c: char) -> bool {
        match self {
            Shell::Sh => c == '\'',
            Shell::PowerShell => matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}'),
        }
    }

    fn double_quote(self, c: char) -> bool {
        match self {
            Shell::Sh => c == '"',
            Shell::PowerShell => matches!(c, '"' | '\u{201C}' | '\u{201D}' | '\u{201E}'),
        }
    }

    fn escape(self) -> char {
        match self {
            Shell::Sh => '\\',
            Shell::PowerShell => '`',
        }
    }
}

/// One `$secret(name)` in a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Named {
    pub name: String,
    /// Where it stands in the command (bytes, `$` to `)` included).
    pub start: usize,
    pub end: usize,
    /// Inside single quotes, where the shell would not fill it in.
    pub quoted: bool,
}

/// Where the reading stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Within {
    /// Bare words, at the top or inside `$( … )`; `parens` counts the
    /// plain parentheses opened inside, so the closing one is found.
    Bare {
        parens: usize,
    },
    Double,
    /// sh: inside backticks.
    Backtick,
}

/// The `$secret(name)` that starts at `at` (which holds [`OPENS`]): its
/// name and where it ends. A name with no `)` on its line ends at the first
/// space or quote.
fn named_at(command: &str, at: usize, quoted: bool) -> Named {
    let inside = at + OPENS.len();
    let rest = &command[inside..];
    let line = rest.split(['\n', '\r']).next().unwrap_or_default();
    let (name, end) = match line.find(')') {
        Some(close) => (rest[..close].trim().to_string(), inside + close + 1),
        None => {
            let stop = line.find(|c: char| c.is_whitespace() || c == '"' || c == '\'').unwrap_or(line.len());
            (line[..stop].to_string(), inside + stop)
        }
    };
    let name = if name.chars().count() > NAME_SHOWN { name.chars().take(NAME_SHOWN).collect() } else { name };
    Named { name, start: at, end, quoted }
}

/// Every `$secret(name)` in `command`, in order, as `shell` reads it.
pub(super) fn read(command: &str, shell: Shell) -> Vec<Named> {
    let mut found = Vec::new();
    let mut within = vec![Within::Bare { parens: 0 }];
    let mut at = 0;
    while at < command.len() {
        let rest = &command[at..];
        if rest.starts_with(OPENS) {
            let named = named_at(command, at, false);
            at = named.end.max(at + OPENS.len());
            found.push(named);
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        let next = rest[c.len_utf8()..].chars().next();
        let step = c.len_utf8();
        let top = *within.last().unwrap_or(&Within::Bare { parens: 0 });
        // An escaped character is only itself (sh's backslash, PowerShell's backtick).
        if c == shell.escape() && next.is_some() {
            at += step + next.map_or(0, char::len_utf8);
            continue;
        }
        match top {
            Within::Bare { parens } => {
                if shell.single_quote(c) {
                    at = single_quoted(command, at + step, shell, &mut found);
                    continue;
                }
                if shell.double_quote(c) {
                    within.push(Within::Double);
                } else if shell == Shell::Sh && c == '`' {
                    within.push(Within::Backtick);
                } else if c == '$' && next == Some('(') {
                    within.push(Within::Bare { parens: 0 });
                    at += 2;
                    continue;
                } else if c == '(' {
                    if let Some(Within::Bare { parens }) = within.last_mut() {
                        *parens += 1;
                    }
                } else if c == ')' {
                    if parens > 0 {
                        if let Some(Within::Bare { parens }) = within.last_mut() {
                            *parens -= 1;
                        }
                    } else if within.len() > 1 {
                        within.pop();
                    }
                }
            }
            Within::Backtick => {
                if shell.single_quote(c) {
                    at = single_quoted(command, at + step, shell, &mut found);
                    continue;
                }
                if c == '`' {
                    within.pop();
                } else if shell.double_quote(c) {
                    within.push(Within::Double);
                }
            }
            Within::Double => {
                if shell == Shell::PowerShell
                    && shell.double_quote(c)
                    && next.is_some_and(|n| shell.double_quote(n))
                {
                    // `""` inside double quotes is a quote.
                    at += step + next.map_or(0, char::len_utf8);
                    continue;
                }
                if shell.double_quote(c) {
                    within.pop();
                } else if c == '$' && next == Some('(') {
                    within.push(Within::Bare { parens: 0 });
                    at += 2;
                    continue;
                } else if shell == Shell::Sh && c == '`' {
                    within.push(Within::Backtick);
                }
            }
        }
        at += step;
    }
    found
}

/// Read single-quoted text that starts at `from` (just after its opening
/// quote): every `$secret(` in it is noted as quoted. Where the reading
/// goes on: just after the closing quote, or the end.
fn single_quoted(command: &str, from: usize, shell: Shell, found: &mut Vec<Named>) -> usize {
    let mut at = from;
    while at < command.len() {
        let rest = &command[at..];
        if rest.starts_with(OPENS) {
            let named = named_at(command, at, true);
            at = named.end.max(at + OPENS.len());
            found.push(named);
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        let step = c.len_utf8();
        if shell.single_quote(c) {
            let next = rest[step..].chars().next();
            // PowerShell: `''` inside single quotes is a quote.
            if shell == Shell::PowerShell && next.is_some_and(|n| shell.single_quote(n)) {
                at += step + next.map_or(0, char::len_utf8);
                continue;
            }
            return at + step;
        }
        at += step;
    }
    command.len()
}

/// The names in the order they first stand, each once.
pub(super) fn names(found: &[Named]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for named in found {
        if !names.contains(&named.name) {
            names.push(named.name.clone());
        }
    }
    names
}

/// The variable that carries `name`'s value: `OCTET_SECRET_VALUE_API_TOKEN` for
/// `api-token`. (A name is lower-case letters, digits and dashes, so no two
/// names share one.)
pub(super) fn variable(name: &str) -> String {
    format!("{VARIABLE_PREFIX}{}", name.to_uppercase().replace('-', "_"))
}

/// The command with each `$secret(name)` turned into its variable's
/// reference.
pub(super) fn rewrite(command: &str, found: &[Named], shell: Shell) -> String {
    let mut out = String::with_capacity(command.len() + found.len() * 16);
    let mut at = 0;
    for named in found {
        out.push_str(&command[at..named.start]);
        let variable = variable(&named.name);
        match shell {
            Shell::Sh => out.push_str(&format!("${{{variable}}}")),
            Shell::PowerShell => out.push_str(&format!("${{env:{variable}}}")),
        }
        at = named.end;
    }
    out.push_str(&command[at..]);
    out
}

/// The question's first line: the names, in the order they stand.
pub(super) fn summary(names: &[String]) -> String {
    match names {
        [one] => format!("Run a command with the secret {one}"),
        [first, second] => format!("Run a command with the secrets {first} and {second}"),
        [rest @ .., last] => format!("Run a command with the secrets {} and {last}", rest.join(", ")),
        [] => "Run a command with secrets".to_string(),
    }
}

/// `value` with every byte as two hex digits.
fn hex(bytes: &[u8], upper: bool) -> String {
    bytes.iter().map(|byte| if upper { format!("{byte:02X}") } else { format!("{byte:02x}") }).collect()
}

/// `value` URL-encoded: every byte but the letters, digits and `keep` as
/// `%XX` (in upper or lower case), a space as `+` when `plus`.
fn url_encoded(value: &str, keep: &str, upper: bool, plus: bool) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        let c = byte as char;
        if byte.is_ascii_alphanumeric() || (byte.is_ascii() && keep.contains(c)) {
            out.push(c);
        } else if plus && byte == b' ' {
            out.push('+');
        } else if upper {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push_str(&format!("%{byte:02x}"));
        }
    }
    out
}

/// `text` with a line end after every `width` characters (as `base64` and
/// `xxd -p` print a long one).
fn wrapped(text: &str, width: usize, end: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / width * end.len());
    for (n, c) in text.chars().enumerate() {
        if n > 0 && n % width == 0 {
            out.push_str(end);
        }
        out.push(c);
    }
    out
}

/// Every form of `value` that is cleaned out of what a command printed:
/// as it is, with its line ends either way, each of its lines (of at least
/// eight characters, trimmed or not), and, of the value as it is and with
/// the line end `echo` adds, base64 (standard and URL-safe, with and
/// without padding, standard also wrapped at 76 as `base64` prints it, and
/// of its UTF-16 as Windows PowerShell's `Unicode` gives it), hex (both
/// cases, also wrapped at 60 as `xxd -p` prints it, and with dashes as
/// .NET's `BitConverter` prints it) and URL-encoded (as the usual tools
/// do it). Longest first; none shorter than eight characters.
pub(super) fn disguises(value: &str) -> Vec<Zeroizing<String>> {
    let mut forms: Vec<Zeroizing<String>> = Vec::new();
    let mut add = |form: String| {
        if form.chars().count() >= SHORTEST && !forms.iter().any(|kept| kept.as_str() == form) {
            forms.push(Zeroizing::new(form));
        } else {
            drop(Zeroizing::new(form));
        }
    };
    let unix = Zeroizing::new(value.replace("\r\n", "\n"));
    let trimmed = Zeroizing::new(value.trim_end_matches(['\n', '\r']).to_string());
    // As it is: the value itself (with either line end inside it, and
    // without the line ends at its end). A line end a command prints after
    // it stays where it is.
    let mut bases: Vec<Zeroizing<String>> = vec![
        Zeroizing::new(value.to_string()),
        unix.clone(),
        Zeroizing::new(unix.replace('\n', "\r\n")),
        trimmed.clone(),
    ];
    for base in &bases {
        add(base.to_string());
    }
    // Encoded, the line end `echo` adds is a part of the value's code.
    bases.push(Zeroizing::new(format!("{}\n", trimmed.as_str())));
    bases.push(Zeroizing::new(format!("{}\r\n", trimmed.as_str())));
    bases.dedup();
    if unix.trim_end_matches('\n').contains('\n') {
        for line in unix.lines() {
            add(line.to_string());
            add(line.trim().to_string());
        }
    }
    for base in &bases {
        let bytes = base.as_bytes();
        for engine in [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD] {
            add(engine.encode(bytes));
        }
        let standard = Zeroizing::new(STANDARD.encode(bytes));
        if standard.len() > 76 {
            add(wrapped(&standard, 76, "\n"));
            add(wrapped(&standard, 76, "\r\n"));
        }
        let wide: Zeroizing<Vec<u8>> =
            Zeroizing::new(base.encode_utf16().flat_map(u16::to_le_bytes).collect());
        add(STANDARD.encode(wide.as_slice()));
        add(STANDARD_NO_PAD.encode(wide.as_slice()));
        let lower = Zeroizing::new(hex(bytes, false));
        if lower.len() > 60 {
            add(wrapped(&lower, 60, "\n"));
            add(wrapped(&lower, 60, "\r\n"));
        }
        add(lower.to_string());
        add(hex(bytes, true));
        let dashed: Vec<Zeroizing<String>> =
            bytes.iter().map(|byte| Zeroizing::new(format!("{byte:02X}"))).collect();
        add(dashed.iter().map(|pair| pair.as_str()).collect::<Vec<&str>>().join("-"));
        add(url_encoded(base, "-._~", true, false));
        add(url_encoded(base, "-._~", false, false));
        add(url_encoded(base, "-._~/", true, false));
        add(url_encoded(base, "-._~!'()*", true, false));
        add(url_encoded(base, "-._~", true, true));
    }
    drop(add);
    forms.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.as_str().cmp(b.as_str())));
    forms
}

/// The longest form [`disguises`] can make of a value of `len` bytes: how
/// much more of a long output is kept before it is cleaned, so that a value
/// that stands across a cut is either whole there (and cleaned) or left out.
pub(super) fn longest_form(len: usize) -> usize {
    // URL-encoding (three for one) and the line end `echo` adds, with the
    // wrapped forms' line ends besides.
    3 * (len + 2) + 3 * (len + 2) / 60 + 16
}

/// `text` with every form of each used value replaced by `[secret name]`.
pub(super) fn clean(text: &str, used: &[(String, Zeroizing<String>)]) -> String {
    let mut needles: Vec<(Zeroizing<String>, &str)> = Vec::new();
    for (name, value) in used {
        for form in disguises(value) {
            needles.push((form, name.as_str()));
        }
    }
    needles.sort_by_key(|needle| std::cmp::Reverse(needle.0.len()));
    let mut out = text.to_string();
    for (needle, name) in &needles {
        if out.contains(needle.as_str()) {
            out = out.replace(needle.as_str(), &format!("[secret {name}]"));
        }
    }
    out
}

/// Of a cleaned text that was cut after it (`more` bytes of it were kept to
/// make sure of that), the start: at most `keep` bytes, without the last
/// `more` (where a value cut in two would stand).
pub(super) fn cleaned_start(cleaned: &str, more: usize, keep: usize) -> String {
    let without = floor(cleaned, cleaned.len().saturating_sub(more));
    floor(without, keep.min(without.len())).to_string()
}

/// Of a cleaned text that was cut before it, the end: at most `keep` bytes,
/// without the first `more`.
pub(super) fn cleaned_end(cleaned: &str, more: usize, keep: usize) -> String {
    let without = ceil(cleaned, more.min(cleaned.len()));
    ceil(without, without.len().saturating_sub(keep)).to_string()
}

/// `text` up to `at`, or the character boundary before it.
fn floor(text: &str, mut at: usize) -> &str {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    &text[..at]
}

/// `text` from `at`, or the character boundary after it.
fn ceil(text: &str, mut at: usize) -> &str {
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[at..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names_in(command: &str, shell: Shell) -> Vec<(String, bool)> {
        read(command, shell).into_iter().map(|named| (named.name, named.quoted)).collect()
    }

    fn bare(name: &str) -> (String, bool) {
        (name.to_string(), false)
    }

    fn quoted(name: &str) -> (String, bool) {
        (name.to_string(), true)
    }

    #[test]
    fn sh_reads_bare_double_and_single_quotes() {
        let sh = Shell::Sh;
        assert_eq!(names_in("echo hi", sh), vec![]);
        assert_eq!(
            names_in("curl -H \"Authorization: Bearer $secret(api-token)\" x", sh),
            vec![bare("api-token")]
        );
        assert_eq!(
            names_in("login --password=$secret(db) --user $secret(user-1)", sh),
            vec![bare("db"), bare("user-1")]
        );
        assert_eq!(names_in("echo 'Bearer $secret(api-token)'", sh), vec![quoted("api-token")]);
        // A single quote inside double quotes is only a letter.
        assert_eq!(names_in("echo \"it's $secret(a)\"", sh), vec![bare("a")]);
        // A double quote inside single quotes too; the quote ends at the next single one.
        assert_eq!(names_in("echo '\"$secret(a)\"' \"$secret(b)\"", sh), vec![quoted("a"), bare("b")]);
        // In sh a backslash does not escape inside single quotes: the quote ends there.
        assert_eq!(names_in("echo 'a\\' $secret(b)", sh), vec![bare("b")]);
        // An escaped quote is no quote.
        assert_eq!(names_in("echo \\' $secret(b) \\'", sh), vec![bare("b")]);
        assert_eq!(names_in("echo \"a \\\" $secret(b)\"", sh), vec![bare("b")]);
        // A command inside double quotes is read as one: its single quotes count.
        assert_eq!(
            names_in("echo \"$(printf '%s' '$secret(a)')\" $secret(b)", sh),
            vec![quoted("a"), bare("b")]
        );
        assert_eq!(names_in("echo \"`echo '$secret(a)'`\"", sh), vec![quoted("a")]);
        assert_eq!(names_in("echo $(echo \"$secret(a)\") '$secret(b)'", sh), vec![bare("a"), quoted("b")]);
        // `''` in sh is two quotes: nothing in between.
        assert_eq!(names_in("echo ''$secret(a)''", sh), vec![bare("a")]);
        // PowerShell's backtick is only a letter in sh.
        assert_eq!(names_in("echo `x` $secret(a)", sh), vec![bare("a")]);
    }

    #[test]
    fn powershell_reads_its_own_quoting() {
        let ps = Shell::PowerShell;
        assert_eq!(names_in("Write-Output \"Bearer $secret(api-token)\"", ps), vec![bare("api-token")]);
        assert_eq!(names_in("Write-Output 'Bearer $secret(api-token)'", ps), vec![quoted("api-token")]);
        // `''` inside single quotes is a quote: the text goes on.
        assert_eq!(names_in("echo 'it''s $secret(a)'", ps), vec![quoted("a")]);
        assert_eq!(names_in("echo 'it''s' $secret(a)", ps), vec![bare("a")]);
        // `""` inside double quotes is a quote, and the backtick escapes.
        assert_eq!(
            names_in("echo \"say \"\"hi\"\" $secret(a)\" '$secret(b)'", ps),
            vec![bare("a"), quoted("b")]
        );
        assert_eq!(names_in("echo `' $secret(a) `'", ps), vec![bare("a")]);
        assert_eq!(names_in("echo \"`\" $secret(a)\"", ps), vec![bare("a")]);
        // The typographic quotes are quotes to PowerShell.
        assert_eq!(names_in("echo \u{2018}$secret(a)\u{2019}", ps), vec![quoted("a")]);
        assert_eq!(names_in("echo \u{201C}$secret(a)\u{201D}", ps), vec![bare("a")]);
        // A sub-expression inside double quotes is a command of its own.
        assert_eq!(names_in("echo \"$('$secret(a)') $secret(b)\"", ps), vec![quoted("a"), bare("b")]);
        // A here-string in single quotes holds it as text.
        assert_eq!(names_in("@'\n$secret(a)\n'@", ps), vec![quoted("a")]);
        // A backslash is only a letter in PowerShell.
        assert_eq!(names_in("echo 'a\\' $secret(b)", ps), vec![bare("b")]);
    }

    #[test]
    fn a_name_is_read_up_to_its_parenthesis() {
        let sh = Shell::Sh;
        assert_eq!(names_in("echo $secret( a-b )x", sh), vec![bare("a-b")]);
        assert_eq!(names_in("echo $secret(open and on", sh), vec![bare("open")]);
        assert_eq!(names_in("echo $secret()", sh), vec![bare("")]);
        let long = format!("echo $secret({})", "x".repeat(500));
        assert_eq!(read(&long, sh)[0].name.len(), NAME_SHOWN);
        // A name on a line of its own: the parenthesis must be on that line.
        assert_eq!(names_in("echo $secret(a\n)", sh), vec![bare("a")]);
    }

    #[test]
    fn names_are_listed_once_in_the_order_they_stand() {
        let found = read("x $secret(b) $secret(a) \"$secret(b)\" $secret(c)", Shell::Sh);
        assert_eq!(names(&found), vec!["b", "a", "c"]);
    }

    #[test]
    fn each_name_becomes_its_variables_reference() {
        assert_eq!(variable("api-token"), "OCTET_SECRET_VALUE_API_TOKEN");
        assert_eq!(variable("db2"), "OCTET_SECRET_VALUE_DB2");
        // A secret called `store` is not Octet's own setting of where the
        // key store is, and its variable is taken out of every other program.
        assert_eq!(variable("store"), "OCTET_SECRET_VALUE_STORE");
        assert_ne!(variable("store"), "OCTET_SECRET_STORE");
        assert!(octet_backend::process::is_secret_var(&variable("store")));
        assert!(!octet_backend::process::is_secret_var("OCTET_SECRET_STORE"));
        let command =
            "curl -H \"Authorization: Bearer $secret(api-token)\" --user me:$secret(db2) $secret(api-token)";
        let found = read(command, Shell::Sh);
        assert_eq!(
            rewrite(command, &found, Shell::Sh),
            "curl -H \"Authorization: Bearer ${OCTET_SECRET_VALUE_API_TOKEN}\" --user me:${OCTET_SECRET_VALUE_DB2} ${OCTET_SECRET_VALUE_API_TOKEN}"
        );
        let found = read(command, Shell::PowerShell);
        assert_eq!(
            rewrite(command, &found, Shell::PowerShell),
            "curl -H \"Authorization: Bearer ${env:OCTET_SECRET_VALUE_API_TOKEN}\" --user me:${env:OCTET_SECRET_VALUE_DB2} ${env:OCTET_SECRET_VALUE_API_TOKEN}"
        );
        // Letters outside ASCII around it stay as they are.
        let command = "echo \"é $secret(a) ü\"";
        assert_eq!(
            rewrite(command, &read(command, Shell::Sh), Shell::Sh),
            "echo \"é ${OCTET_SECRET_VALUE_A} ü\""
        );
    }

    #[test]
    fn the_summary_names_one_two_or_more() {
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|name| name.to_string()).collect() };
        assert_eq!(summary(&names(&["api-token"])), "Run a command with the secret api-token");
        assert_eq!(
            summary(&names(&["api-token", "db-password"])),
            "Run a command with the secrets api-token and db-password"
        );
        assert_eq!(summary(&names(&["a", "b", "c"])), "Run a command with the secrets a, b and c");
        assert_eq!(summary(&names(&["a", "b", "c", "d"])), "Run a command with the secrets a, b, c and d");
    }

    fn used(name: &str, value: &str) -> Vec<(String, Zeroizing<String>)> {
        vec![(name.to_string(), Zeroizing::new(value.to_string()))]
    }

    #[test]
    fn a_value_is_cleaned_as_it_is_and_in_its_disguises() {
        let value = "not-a-real-secret/token+42?";
        let used = used("api-token", value);
        let marker = "[secret api-token]";
        let shown = |text: &str| clean(text, &used);
        assert_eq!(shown(&format!("token={value}.")), format!("token={marker}."));
        // The line ends printed after it stay.
        assert_eq!(shown(&format!("{value}\r\n{value}\nend")), format!("{marker}\r\n{marker}\nend"));
        let bytes = value.as_bytes();
        for form in [
            STANDARD.encode(bytes),
            STANDARD_NO_PAD.encode(bytes),
            URL_SAFE.encode(bytes),
            URL_SAFE_NO_PAD.encode(bytes),
            STANDARD.encode(format!("{value}\n")),
            hex(bytes, false),
            hex(bytes, true),
            "not-a-real-secret%2Ftoken%2B42%3F".to_string(),
            "not-a-real-secret%2ftoken%2b42%3f".to_string(),
            "not-a-real-secret/token%2B42%3F".to_string(),
        ] {
            let cleaned = shown(&format!("before {form} after"));
            assert_eq!(cleaned, format!("before {marker} after"), "{form}");
        }
        // Nothing else is touched.
        assert_eq!(shown("not-a-real and token"), "not-a-real and token");
        // Several values, each by its own name.
        let two = vec![
            ("a".to_string(), Zeroizing::new("not-a-real-secret-aaaa".to_string())),
            ("b".to_string(), Zeroizing::new("not-a-real-secret-bbbb".to_string())),
        ];
        assert_eq!(clean("not-a-real-secret-aaaa:not-a-real-secret-bbbb", &two), "[secret a]:[secret b]");
    }

    #[test]
    fn each_line_of_a_value_of_many_lines_is_cleaned() {
        let value = "not-a-real-key-first-line\r\nnot-a-real-key-second-line\nshort\n  indented-part  \n";
        let used = used("key", value);
        let printed = "x not-a-real-key-second-line y\nshort\nindented-part\nnot-a-real-key-first-line";
        assert_eq!(clean(printed, &used), "x [secret key] y\nshort\n[secret key]\n[secret key]");
        // The whole of it, with either line end, is one.
        assert_eq!(clean(&format!("<{value}>"), &used), "<[secret key]>");
        assert_eq!(clean(&format!("<{}>", value.replace("\r\n", "\n")), &used), "<[secret key]>");
        let lines: String = value.replace("\r\n", "\n").replace('\n', "\r\n");
        assert_eq!(clean(&format!("<{lines}>"), &used), "<[secret key]>");
        // A long value in base64 as `base64` wraps it.
        let wrapped_form = wrapped(&STANDARD.encode(value.as_bytes()), 76, "\n");
        assert!(wrapped_form.contains('\n'));
        assert_eq!(clean(&format!("[{wrapped_form}]"), &used), "[[secret key]]");
        // And in hex as `xxd -p` wraps it.
        let xxd = wrapped(&hex(value.as_bytes(), false), 60, "\n");
        assert_eq!(clean(&format!("[{xxd}]"), &used), "[[secret key]]");
    }

    #[test]
    fn powershell_disguises_are_cleaned_too() {
        let value = "not-a-real-secret-wide";
        let used = used("w", value);
        let wide: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(clean(&STANDARD.encode(&wide), &used), "[secret w]");
        let dashed: Vec<String> = value.bytes().map(|byte| format!("{byte:02X}")).collect();
        assert_eq!(clean(&dashed.join("-"), &used), "[secret w]");
    }

    #[test]
    fn every_disguise_fits_the_longest_form() {
        for value in ["not-a-real-secret", &"x/".repeat(7000), "line one is long\nline two is long\n"] {
            let longest = disguises(value).iter().map(|form| form.len()).max().unwrap();
            assert!(longest <= longest_form(value.len()), "{} > {}", longest, longest_form(value.len()));
        }
    }

    /// A value that stands across a cut: what is kept beyond the cut
    /// (`more`) holds it whole, so it is cleaned, and the edge where a
    /// piece of one might stand is left out.
    #[test]
    fn a_value_across_a_cut_is_cleaned_or_left_out() {
        let value = "not-a-real-secret-across";
        let used = used("x", value);
        let more = longest_form(value.len());
        let keep = 40;
        // The start of a long output, cut at `keep + more` bytes while the
        // command ran; the value stands across `keep`.
        let printed = format!("{}{value}{}", "a".repeat(keep - 5), "b".repeat(more));
        let head = &printed[..keep + more];
        let start = cleaned_start(&clean(head, &used), more, keep);
        assert!(!start.contains("not-a-real") && start.len() <= keep, "{start}");
        // A piece of a value at the very edge of what was kept is left out.
        let edge = format!("{}{}", "a".repeat(keep + more - 10), &value[..10]);
        let start = cleaned_start(&clean(&edge, &used), more, keep);
        assert!(!start.contains("not-a-real"), "{start}");
        // The end, likewise.
        let printed = format!("{}{value}{}", "a".repeat(more), "b".repeat(keep - 5));
        let tail = &printed[printed.len() - keep - more..];
        let end = cleaned_end(&clean(tail, &used), more, keep);
        assert!(!end.contains("across") && end.len() <= keep, "{end}");
        let edge = format!("{}{}", &value[value.len() - 10..], "b".repeat(keep + more - 10));
        let end = cleaned_end(&clean(&edge, &used), more, keep);
        assert!(!end.contains("t-across"), "{end}");
        // Character boundaries are kept.
        assert_eq!(cleaned_start("ééé", 1, 10), "éé");
        assert_eq!(cleaned_start("ééé", 1, 3), "é");
        assert_eq!(cleaned_end("ééé", 1, 10), "éé");
    }
}
