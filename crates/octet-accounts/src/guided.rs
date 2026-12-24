//! Signing in without a terminal, and from another device.
//!
//! The vendor's own sign-in command is started as it would be in a
//! terminal, only with nobody sitting in front of it: Octet reads the
//! address (and, where there is one, the code) it prints, hands on a code
//! the person pastes, and waits for it to finish. The vendor's program does
//! the whole sign-in and keeps the login in the account's own folder. The
//! address and the code pass through here and go nowhere else: they are
//! not kept, and not written to any log.
//!
//! A program that can sign in without a code at the computer itself
//! (`ProviderSpec::browser_sign_in`: Antigravity over ACP) does that first
//! when the window asked for it (`code_free`): the program opens the browser
//! and receives the answer by itself, and Octet only waits. Where it cannot
//! (another device, no browser there, an older version, a start that fails)
//! the sign-in turns into the code way by itself and says why in one line.
//!
//! What each program prints, and how that was found out, is written down in
//! `docs/protocols.md` ("Signing in without a terminal").

use std::path::Path;
use std::time::{Duration, Instant};

use octet_backend::acp::{self, BrowserEnd, BrowserPlace, Heard, Instead, OwnTemp};
use octet_backend::process::{find_program, kill_tree, provider_env};
use octet_backend::provider::ProviderSpec;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// Set for the vendor's program together with `BROWSER`, which then names
/// the `octet` program itself: started "as the browser", `octet` writes the
/// address it was asked to open into the file named here and leaves (see
/// [`report_address`]). Nothing is opened on the machine.
pub const REPORT_ENV: &str = "OCTET_SIGN_IN_REPORT";

/// What the sign-in ends with when it was given up.
pub const CANCELLED: &str = "The sign-in was called off.";

/// How long a sign-in may take. (Codex's code is good for 15 minutes.)
const LIMIT: Duration = Duration::from_secs(15 * 60);
/// How long something the program says is held back before it is passed
/// on (see `run`).
const HELD_BACK: Duration = Duration::from_millis(600);
/// How long the second address of a program that gives two may take.
const GRACE: Duration = Duration::from_secs(3);
/// How long a sign-in without a code may take: as long as a person needs
/// to sign in in the browser (T3 Code allows five minutes too).
const BROWSER_LIMIT: Duration = Duration::from_secs(300);
/// How long after the program was asked to sign in without a code the
/// person is told that the browser has opened. A program that cannot open
/// one says so at once, and the person then sees the code way straight away.
const QUIET: Duration = Duration::from_secs(2);

/// What the person signing in is shown. The fields are those of
/// `octet_core::proto::SignInStep`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub address: Option<String>,
    pub local_address: Option<String>,
    pub opened: bool,
    pub wants_code: bool,
    pub show_code: Option<String>,
    pub ends_with_code: bool,
    /// The sign-in was to go without a code and turned into the code way:
    /// one sentence saying why.
    pub why_code: Option<String>,
}

/// What the caller is told while the sign-in goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    /// What to show the person (again, when it changed).
    Show(Shown),
    /// Something the vendor's program said to the person after a code was
    /// passed on, while it keeps waiting: that the code was not a whole
    /// one, say.
    Said(String),
}

/// What the person does meanwhile.
pub enum Input {
    /// The one-time code the vendor's page showed.
    Code(String),
    Cancel,
}

/// The only addresses of Antigravity's sign-in that are ever shown: Google's
/// own sign-in page.
pub const GOOGLE_SIGN_IN: &str = "https://accounts.google.com/";

/// Whether `addr` is a safe email address argument to pass to `--email`:
/// non-empty, contains `@`, no whitespace, and does not start with `-`.
fn valid_email(addr: &str) -> bool {
    !addr.is_empty() && addr.contains('@') && !addr.starts_with('-') && !addr.chars().any(char::is_whitespace)
}

/// The arguments of the vendor's sign-in command. `None` for a program
/// whose sign-in cannot be followed this way.
fn arguments(spec: &ProviderSpec, device: bool, email: Option<&str>) -> Option<Vec<String>> {
    if !spec.guided_sign_in {
        return None;
    }
    match spec.id {
        "claude" => {
            let mut args = vec!["auth".into(), "login".into(), "--claudeai".into()];
            if let Some(addr) = email.filter(|addr| valid_email(addr)) {
                args.push("--email".into());
                args.push(addr.to_string());
            }
            Some(args)
        }
        "codex" if device => Some(vec!["login".into(), "--device-auth".into()]),
        "codex" => Some(vec!["login".into()]),
        // Its ACP mode's own sign-in: the program a thread starts, with the
        // same arguments, plus `--login` (`agy acp --help`, 1.5.17).
        "antigravity" => Some(spec.acp_args.iter().copied().chain(["--login"]).map(str::to_string).collect()),
        _ => None,
    }
}

/// The folders a sign-in uses.
#[derive(Clone, Copy, Debug)]
pub struct Folders<'a> {
    /// The account's own folder, for a program that keeps one login per
    /// folder (`ProviderSpec::has_profiles`); `None` for one whose one
    /// sign-in is the whole computer's.
    pub profile: Option<&'a Path>,
    /// A folder for this sign-in alone.
    pub scratch: &'a Path,
    /// The `octet` program (see [`REPORT_ENV`]).
    pub helper: &'a Path,
    /// Where a program that wants a folder of its own for temporary files
    /// gets one (`ProviderSpec::own_temp`), as a thread's start does.
    pub temp_root: &'a Path,
    /// Optional known email address for re-authenticating an existing Claude
    /// account (`--email <addr>`). `None` for normal sign-ins.
    pub email: Option<&'a str>,
}

/// Run the vendor's sign-in, from start to finish, for the account whose
/// folder is `folders.profile` (or, for a program without profiles, for
/// the computer). `tell` hears what to show the person, and what the
/// program says to them later. `device`: nobody is sitting at this machine,
/// so nothing is opened on it where that can be helped. `code_free`: the
/// window can follow a sign-in without a code that may turn into the code
/// way (`Update::Show` again, with `why_code`); a program that can sign in
/// without a code does that first, at the computer only.
///
/// `Ok` when the vendor's program said the sign-in went through, with who
/// is signed in when the sign-in found that out itself (`None`: that is for
/// the caller to check). `Err` is one sentence for the person.
pub async fn run(
    spec: &ProviderSpec,
    folders: Folders<'_>,
    device: bool,
    code_free: bool,
    mut input: mpsc::UnboundedReceiver<Input>,
    mut tell: impl FnMut(Update),
) -> Result<Option<String>, String> {
    let mut turned = None;
    if code_free && !device && spec.browser_sign_in.is_some() {
        match in_browser(spec, folders, &mut input, &mut tell).await {
            Ok(ended) => return ended,
            Err(why) => turned = Some(why),
        }
    }
    with_a_code(spec, folders, device, turned, input, tell).await.map(|()| None)
}

/// The one sentence that says why a sign-in that was to go without a code
/// gives a code instead.
pub fn code_instead(name: &str, why: Instead) -> String {
    match why {
        Instead::NoBrowser => format!("{name} could not open a browser here, so it gives a code instead."),
        Instead::NoMethod => {
            format!("This version of {name} cannot sign in without a code, so it gives a code instead.")
        }
        Instead::NotStarted => {
            format!("{name} could not be started to sign in without a code, so it gives a code instead.")
        }
    }
}

/// How long a sign-in without a code may take. A debug build reads
/// `OCTET_SIGN_IN_BROWSER_SECS`, for the tests.
fn browser_limit() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("OCTET_SIGN_IN_BROWSER_SECS").ok().and_then(|secs| secs.parse().ok()) {
        return Duration::from_secs(secs);
    }
    BROWSER_LIMIT
}

/// The sign-in without a code (`ProviderSpec::browser_sign_in`): the
/// program opens the browser and receives the answer itself; Octet waits.
/// `Err` when it cannot be done here, with why: the code way follows.
async fn in_browser(
    spec: &ProviderSpec,
    folders: Folders<'_>,
    input: &mut mpsc::UnboundedReceiver<Input>,
    tell: &mut impl FnMut(Update),
) -> Result<Result<Option<String>, String>, Instead> {
    if let Err(err) = std::fs::create_dir_all(folders.scratch) {
        return Ok(Err(format!("Octet could not make a folder for the sign-in: {err}")));
    }
    let (said, mut heard) = mpsc::unbounded_channel();
    // There is nothing to paste: only giving up counts.
    let stop = async { while let Some(Input::Code(_)) = input.recv().await {} };
    let place = BrowserPlace { cwd: folders.scratch, temp_root: folders.temp_root, limit: browser_limit() };
    let signing_in = acp::sign_in_in_browser(spec, place, said, stop);
    tokio::pin!(signing_in);
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut asked: Option<Instant> = None;
    let mut page: Option<String> = None;
    let mut last: Option<Shown> = None;
    loop {
        tokio::select! {
            ended = &mut signing_in => return match ended {
                BrowserEnd::SignedIn => Ok(Ok(signed_in_as(spec))),
                BrowserEnd::CodeInstead(why) => Err(why),
                BrowserEnd::Failed(why) => Ok(Err(why)),
                BrowserEnd::TimedOut => Ok(Err(format!(
                    "The sign-in to {} was not finished in time. Start it again.",
                    spec.name
                ))),
                BrowserEnd::Stopped => Ok(Err(CANCELLED.to_string())),
            },
            Some(news) = heard.recv() => match news {
                Heard::Asked => asked = Some(Instant::now()),
                Heard::Line(line) => {
                    if page.is_none() {
                        page = google_page(&line);
                    }
                }
            },
            _ = tick.tick() => {}
        }
        // The browser has opened: nothing to paste. The page it opened is
        // offered for this computer only, and only Google's own.
        let ready = asked.is_some_and(|at| page.is_some() || at.elapsed() >= QUIET);
        if ready {
            let now = Shown { local_address: page.clone(), opened: true, ..Shown::default() };
            if last.as_ref() != Some(&now) {
                tell(Update::Show(now.clone()));
                last = Some(now);
            }
        }
    }
}

/// Who is signed in after a sign-in without a code, said the way the
/// account shows it; `None` for the caller to ask the program.
fn signed_in_as(spec: &ProviderSpec) -> Option<String> {
    (spec.id == "antigravity").then(|| crate::ANTIGRAVITY_SIGNED_IN.to_string())
}

/// Google's sign-in page in a line the program printed, if it names one:
/// "Open the following link to authenticate the ACP server: …" (T3 Code).
/// No other address is ever shown.
fn google_page(line: &str) -> Option<String> {
    if line.len() > 16 * 1024 {
        return None;
    }
    web_addresses(&without_colours(line)).into_iter().find(|address| address.starts_with(GOOGLE_SIGN_IN))
}

/// The code way: the vendor's own sign-in command, its address passed on,
/// and a code the person pastes handed to it. `turned`: it was to go
/// without a code, and this is why it does not.
async fn with_a_code(
    spec: &ProviderSpec,
    folders: Folders<'_>,
    device: bool,
    turned: Option<Instead>,
    mut input: mpsc::UnboundedReceiver<Input>,
    mut tell: impl FnMut(Update),
) -> Result<(), String> {
    let Some(arguments) = arguments(spec, device, folders.email) else {
        return Err(format!("Octet cannot sign in to {} without a terminal yet.", spec.name));
    };
    let program = find_program(spec).map_err(|err| format!("{err:#}"))?;
    let profile = match (spec.has_profiles(), folders.profile) {
        (true, Some(profile)) => Some(profile),
        (true, None) => return Err(format!("Octet has no folder for this {} account.", spec.name)),
        (false, _) => None,
    };
    let made = profile
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::create_dir_all(folders.scratch));
    made.map_err(|err| format!("Octet could not make a folder for the sign-in: {err}"))?;
    let report = folders.scratch.join("address.txt");

    // Scrubbed environment, no window, everything piped.
    let mut command = program.command();
    command.args(arguments).env("NO_COLOR", "1");
    if spec.id == "claude" {
        if let Some(entrypoint) = octet_backend::claude::claude_entrypoint() {
            command.env("CLAUDE_CODE_ENTRYPOINT", entrypoint);
        }
    }
    if let Some(profile) = profile {
        command.env(spec.profile_env, profile);
    }
    // Started as a thread starts it: its own variables, and its own folder
    // for temporary files, kept until it has stopped (dropped last).
    let as_a_thread = spec.id == "antigravity";
    if as_a_thread {
        provider_env(&mut command, spec);
        command.current_dir(folders.scratch);
    }
    let _temp = if as_a_thread && spec.own_temp {
        let temp = OwnTemp::make(folders.temp_root, spec.bin).map_err(|err| {
            format!("Octet could not make a folder for {}'s temporary files: {err}", spec.name)
        })?;
        temp.hand_to(&mut command);
        Some(temp)
    } else {
        None
    };
    if device {
        command.env("BROWSER", folders.helper).env(REPORT_ENV, &report);
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|err| format!("{} could not be started: {err}", spec.name))?;
    let pid = child.id();
    let mut stdin = child.stdin.take();
    let (said, mut hear) = mpsc::unbounded_channel();
    follow(child.stdout.take(), false, said.clone());
    follow(child.stderr.take(), true, said);

    let started = Instant::now();
    let deadline = tokio::time::sleep(LIMIT);
    tokio::pin!(deadline);
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let (mut out, mut err) = (String::new(), String::new());
    let mut hearing = true;
    let mut codes: Vec<String> = Vec::new();
    // How much of the error output has been looked through for something
    // said to the person. (Nothing before the first code is: that is the
    // program finding its feet.)
    let mut heard = 0;
    // What it said, held back for a moment: its parting words are not
    // passed on as something said meanwhile, they are why it ended.
    let mut holding: Vec<(Instant, String)> = Vec::new();
    let mut last: Option<Shown> = None;
    loop {
        tokio::select! {
            piece = hear.recv(), if hearing => match piece {
                Some((true, text)) => err.push_str(&text),
                Some((false, text)) => out.push_str(&text),
                None => hearing = false,
            },
            status = child.wait() => {
                // What it said last may still be on its way.
                while let Ok(Some((is_err, text))) =
                    tokio::time::timeout(Duration::from_millis(300), hear.recv()).await
                {
                    if is_err { err.push_str(&text) } else { out.push_str(&text) }
                }
                return match status {
                    Ok(status) if status.success() => Ok(()),
                    Ok(_) => Err(reason_for(spec.id, spec.name, &out, &err, &codes)),
                    Err(err) => Err(format!("Octet lost track of {}'s sign-in: {err}", spec.name)),
                };
            }
            asked = input.recv() => match asked {
                Some(Input::Code(text)) => {
                    let text = text.trim().to_string();
                    if let Some(pipe) = stdin.as_mut() {
                        let line = format!("{text}\n");
                        let _ = pipe.write_all(line.as_bytes()).await;
                        let _ = pipe.flush().await;
                    }
                    if codes.is_empty() {
                        heard = err.len();
                    }
                    codes.push(text);
                }
                Some(Input::Cancel) | None => {
                    kill_tree(pid, &mut child).await;
                    return Err(CANCELLED.to_string());
                }
            },
            _ = tick.tick() => {}
            _ = &mut deadline => {
                kill_tree(pid, &mut child).await;
                return Err(format!(
                    "The sign-in to {} was not finished in time. Start it again.",
                    spec.name
                ));
            }
        }
        let reported = if device { std::fs::read_to_string(&report).ok() } else { None };
        let text = format!("{out}\n{err}");
        if let Some(mut now) = read_out(spec.id, device, &text, reported.as_deref(), started.elapsed()) {
            if let Some(why) = turned {
                now.why_code = Some(code_instead(spec.name, why));
                // It said it cannot open a browser here: nothing has opened.
                if why == Instead::NoBrowser {
                    now.opened = false;
                }
            }
            if last.as_ref() != Some(&now) {
                tell(Update::Show(now.clone()));
                last = Some(now);
            }
        }
        // Whole lines it has said since a code was passed on.
        if !codes.is_empty() {
            while let Some(end) = err[heard..].find('\n') {
                let line = without_colours(&err[heard..heard + end]);
                heard += end + 1;
                if let Some(line) = for_the_person(&line, &codes) {
                    holding.push((Instant::now(), line));
                }
            }
        }
        while holding.first().is_some_and(|(since, _)| since.elapsed() >= HELD_BACK) {
            tell(Update::Said(holding.remove(0).1));
        }
    }
}

/// A line the vendor's program printed, as it may be passed on to the
/// person: never one with an address or a code in it, and not its prompt.
fn for_the_person(line: &str, codes: &[String]) -> Option<String> {
    let line = line.trim();
    let passed = !line.is_empty()
        && !line.contains("http")
        && !line.ends_with('>')
        && !codes.iter().any(|code| !code.is_empty() && line.contains(code.as_str()));
    passed.then(|| line.chars().take(300).collect())
}

/// Decode a chunk of streamed UTF-8 bytes, holding back up to 3 trailing
/// bytes of an incomplete multi-byte character in `pending` until the next
/// chunk arrives.
fn decode_stream_chunk(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    pending.extend_from_slice(chunk);
    let complete_len = octet_core::text::trim_trailing_incomplete_utf8(pending).len();
    let text = String::from_utf8_lossy(&pending[..complete_len]).into_owned();
    pending.drain(..complete_len);
    text
}

/// Pass on what the program prints, in pieces as they come: a prompt has
/// no line end.
fn follow<R>(pipe: Option<R>, is_err: bool, said: mpsc::UnboundedSender<(bool, String)>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let Some(mut pipe) = pipe else { return };
    tokio::spawn(async move {
        let mut buffer = [0u8; 4096];
        let mut pending = Vec::new();
        while let Ok(count) = pipe.read(&mut buffer).await {
            if count == 0 {
                if !pending.is_empty() {
                    let _ = said.send((is_err, String::from_utf8_lossy(&pending).into_owned()));
                }
                break;
            }
            let text = decode_stream_chunk(&mut pending, &buffer[..count]);
            if !text.is_empty() && said.send((is_err, text)).is_err() {
                break;
            }
        }
    });
}

/// What to show the person, from what the vendor's program has printed so
/// far and the address it wanted opened (`reported`). `None` while there is
/// nothing to show yet.
fn read_out(
    provider: &str,
    device: bool,
    text: &str,
    reported: Option<&str>,
    waited: Duration,
) -> Option<Shown> {
    let text = without_colours(text);
    let addresses = web_addresses(&text);
    match provider {
        // Claude Code gives two addresses: the one it wants opened in a
        // browser on the machine itself (it listens there for the answer),
        // and the one it prints, which ends in a code to paste back.
        "claude" => {
            let local = reported.and_then(|said| web_addresses(said).into_iter().next());
            let address = addresses.into_iter().find(|address| Some(address) != local.as_ref());
            if address.is_none() && local.is_none() {
                return None;
            }
            // With `octet` standing in for the browser both are on their way.
            if device && (address.is_none() || local.is_none()) && waited < GRACE {
                return None;
            }
            Some(Shown {
                wants_code: address.is_some(),
                address,
                local_address: local,
                // Left to itself, it opens the machine's browser.
                opened: !device,
                ..Shown::default()
            })
        }
        // Codex's sign-in from another device: a page and a code to type there.
        "codex" if device => {
            let address = addresses.into_iter().next()?;
            let after = &text[text.find(&address)? + address.len()..];
            let code = after.split_whitespace().find(|word| is_code(word))?;
            Some(Shown { address: Some(address), show_code: Some(code.to_string()), ..Shown::default() })
        }
        // Codex's usual sign-in: it opens the machine's browser itself and
        // listens on the machine for the answer.
        "codex" => {
            let local = addresses.iter().find(|address| address.contains("/oauth/")).or(addresses.first())?;
            Some(Shown { local_address: Some(local.clone()), opened: true, ..Shown::default() })
        }
        // Antigravity (`agy acp --login`) prints Google's sign-in page on its
        // standard output and waits for the code that page's last step shows
        // (or the address it ended at). Nothing on the machine listens for
        // the answer, so the code is pasted wherever the page was opened.
        // On Windows it opens the machine's browser by itself (`BROWSER` is
        // not asked); elsewhere that was not seen, so the page is offered to
        // open. Only Google's own page is ever shown, and only once its line
        // is whole.
        "antigravity" => {
            let whole = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
            let address =
                web_addresses(whole).into_iter().find(|address| address.starts_with(GOOGLE_SIGN_IN))?;
            Some(Shown {
                address: Some(address),
                opened: !device && cfg!(windows),
                wants_code: true,
                ends_with_code: true,
                ..Shown::default()
            })
        }
        _ => None,
    }
}

/// The `https://` addresses in a text, in order. (A program may also name
/// plain `http://localhost` ports of its own; those are not for the person.)
fn web_addresses(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| word.trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '.' | ',')))
        .filter(|word| word.starts_with("https://") && word.len() > "https://".len())
        .map(str::to_string)
        .collect()
}

/// Whether a word looks like a code to type in: capitals and digits in two
/// groups with a dash between them (`NJ2W-3MV9V`).
fn is_code(word: &str) -> bool {
    let groups: Vec<&str> = word.split('-').collect();
    groups.len() == 2
        && (7..=12).contains(&word.len())
        && groups.iter().all(|group| {
            group.len() >= 3 && group.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
}

/// A text without the sequences that colour it in a terminal.
fn without_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            // Up to the letter that ends the sequence.
            for end in chars.by_ref() {
                if ('@'..='~').contains(&end) {
                    break;
                }
            }
        }
    }
    out
}

const AGY_UNIFIED_SESSION: &str = "Antigravity is already using a unified Google session on this computer. Sign in or switch accounts in Antigravity directly, then try again.";

/// Provider-aware sign-in failure message.
fn reason_for(provider_id: &str, name: &str, out: &str, err: &str, codes: &[String]) -> String {
    if provider_id == "antigravity" {
        let combined = without_colours(&format!("{out}\n{err}")).to_ascii_lowercase();
        if combined.contains("unified google session") {
            return AGY_UNIFIED_SESSION.to_string();
        }
    }
    reason(name, out, err, codes)
}

/// One sentence saying why the sign-in did not go through: what the
/// program said last. Never a line with an address or the code in it.
fn reason(name: &str, out: &str, err: &str, codes: &[String]) -> String {
    let last = |text: &str| -> Option<String> {
        without_colours(text).lines().filter_map(|line| for_the_person(line, codes)).next_back()
    };
    match last(err).or_else(|| last(out)) {
        Some(said) => format!("{name} did not finish signing in. It said: {said}"),
        None => format!("{name} did not finish signing in."),
    }
}

/// What `octet` does when it is started in place of a browser (see
/// [`REPORT_ENV`]): write the address it was asked to open into `file`.
/// Returns whether there was an address among `arguments`.
pub fn report_address(file: &Path, arguments: impl Iterator<Item = String>) -> bool {
    let Some(address) = arguments
        .map(|argument| argument.trim().trim_matches('"').to_string())
        .find(|argument| argument.starts_with("https://") || argument.starts_with("http://"))
    else {
        return false;
    };
    octet_core::paths::write_private(file, address.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_millis(100);

    /// What Claude Code 2.1.326 printed (the long values shortened).
    const CLAUDE_SAID: &str = "Opening browser to sign in…\n\
        If the browser didn't open, visit: https://claude.com/cai/oauth/authorize?code=true&client_id=9d1c&response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback&scope=org%3Acreate_api_key+user%3Aprofile&state=Lc\n\
        Paste code here if prompted > ";
    const CLAUDE_OPENED: &str = "\"https://claude.com/cai/oauth/authorize?code=true&client_id=9d1c&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A59308%2Fcallback&scope=org%3Acreate_api_key+user%3Aprofile&state=Lc\" \r\n";

    #[test]
    fn claude_code_gives_an_address_for_anywhere_and_one_for_the_machine() {
        // Nobody at the machine: `octet` stood in for the browser.
        let shown = read_out("claude", true, CLAUDE_SAID, Some(CLAUDE_OPENED), SOON).unwrap();
        let address = shown.address.as_deref().unwrap();
        assert!(address.starts_with("https://claude.com/cai/oauth/authorize?code=true"), "{address}");
        assert!(address.contains("platform.claude.com") && address.ends_with("state=Lc"), "{address}");
        let local = shown.local_address.as_deref().unwrap();
        assert!(local.contains("localhost%3A59308") && !local.contains('"'), "{local}");
        assert!(shown.wants_code && !shown.opened && shown.show_code.is_none());

        // It waits a moment for the second address, then goes with what there is.
        assert_eq!(read_out("claude", true, CLAUDE_SAID, None, SOON), None);
        let alone = read_out("claude", true, CLAUDE_SAID, None, GRACE).unwrap();
        assert!(alone.address.is_some() && alone.local_address.is_none() && alone.wants_code);
        assert_eq!(read_out("claude", true, "Opening browser to sign in…\n", None, GRACE), None);

        // Somebody at the machine: Claude Code opens the browser itself.
        let at_it = read_out("claude", false, CLAUDE_SAID, None, SOON).unwrap();
        assert!(at_it.opened && at_it.wants_code && at_it.local_address.is_none());
        assert_eq!(at_it.address, shown.address);
    }

    /// What codex-cli 0.169.0 printed for `codex login --device-auth`.
    const CODEX_DEVICE_SAID: &str = "\nWelcome to Codex [v\u{1b}[90m0.169.0\u{1b}[0m]\n\
        \u{1b}[90mOpenAI's command-line coding agent\u{1b}[0m\n\n\
        Follow these steps to sign in with ChatGPT using device code authorization:\n\n\
        1. Open this link in your browser and sign in to your account\n   \
        \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m\n\n\
        2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n   \
        \u{1b}[94mNJ2W-3MV9V\u{1b}[0m\n\n\
        \u{1b}[90mContinue only if you started this login in Codex.\u{1b}[0m\n";

    /// And for `codex login` (on its error output).
    const CODEX_SAID: &str = "Starting local login server on http://localhost:1455.\n\
        If your browser did not open, navigate to this URL to authenticate:\n\n\
        https://auth.openai.com/oauth/authorize?response_type=code&client_id=app_E&redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback&state=x\n\n\
        On a remote or headless machine? Use `codex login --device-auth` instead.\n";

    #[test]
    fn codex_gives_a_page_and_a_code_or_opens_the_browser_itself() {
        let shown = read_out("codex", true, CODEX_DEVICE_SAID, None, SOON).unwrap();
        assert_eq!(shown.address.as_deref(), Some("https://auth.openai.com/codex/device"));
        assert_eq!(shown.show_code.as_deref(), Some("NJ2W-3MV9V"));
        assert!(!shown.wants_code && !shown.opened && shown.local_address.is_none());
        // Not before the code is there.
        let half = CODEX_DEVICE_SAID.split("2. Enter").next().unwrap();
        assert_eq!(read_out("codex", true, half, None, GRACE), None);

        let shown = read_out("codex", false, CODEX_SAID, None, SOON).unwrap();
        let local = shown.local_address.as_deref().unwrap();
        assert!(local.starts_with("https://auth.openai.com/oauth/authorize?"), "{local}");
        assert!(shown.opened && shown.address.is_none() && shown.show_code.is_none() && !shown.wants_code);

        assert_eq!(read_out("antigravity", false, CODEX_SAID, None, GRACE), None);
    }

    /// What `agy acp --login` 1.5.17 printed on its standard output (the
    /// long values shortened).
    const AGY_SAID: &str = "Open this link in a browser to log in with Google:\n\n  \
        https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1a2b&code_challenge=Xy&code_challenge_method=S256&prompt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=openid&state=St\n\n\
        Then paste the authorization code, or the full URL of the page you land on, and press Enter:\n\n";

    #[test]
    fn antigravity_shows_googles_page_and_waits_for_the_code_it_gives() {
        let shown = read_out("antigravity", false, AGY_SAID, None, SOON).unwrap();
        let address = shown.address.as_deref().unwrap();
        assert!(
            address.starts_with("https://accounts.google.com/o/oauth2/auth?")
                && address.ends_with("state=St")
        );
        assert!(shown.wants_code && shown.ends_with_code && shown.local_address.is_none());
        assert!(shown.show_code.is_none());
        // It opens the browser itself on Windows (seen); elsewhere the page is offered.
        assert_eq!(shown.opened, cfg!(windows));
        // From another device nothing is said to have opened.
        let away = read_out("antigravity", true, AGY_SAID, None, SOON).unwrap();
        assert!(!away.opened && away.wants_code && away.address == shown.address);

        // Not before the address's line is whole.
        let cut = &AGY_SAID[..AGY_SAID.find("&scope").unwrap()];
        assert_eq!(read_out("antigravity", false, cut, None, GRACE), None);
        // An address that is not Google's own sign-in page is never shown.
        for elsewhere in [
            "Open this link:\n  https://accounts.google.com.example.net/o/oauth2/auth?x=1\n",
            "Open this link:\n  https://example.com/https://accounts.google.com/\n",
            "Open this link:\n  http://accounts.google.com/o/oauth2/auth?x=1\n",
        ] {
            assert_eq!(read_out("antigravity", false, elsewhere, None, GRACE), None, "{elsewhere}");
            assert_eq!(read_out("antigravity", true, elsewhere, None, GRACE), None, "{elsewhere}");
        }
        // What it says when it gives up is passed on, the address never.
        let said = reason(
            "Antigravity",
            &format!("{AGY_SAID}couldn't log in: token exchange failed: oauth2: \"invalid_grant\" \"Malformed auth code.\"\n"),
            "",
            &["4/0Ab-made-up".to_string()],
        );
        assert_eq!(
            said,
            "Antigravity did not finish signing in. It said: couldn't log in: token exchange failed: oauth2: \
             \"invalid_grant\" \"Malformed auth code.\""
        );
    }

    #[test]
    fn without_a_code_only_googles_own_page_is_offered_and_a_turn_says_why() {
        // As T3 Code saw agy print it (the long values shortened).
        let line = "Open the following link to authenticate the ACP server: \
            https://accounts.google.com/o/oauth2/v2/auth?client_id=1a&redirect_uri=http%3A%2F%2F127.0.0.1%3A50123%2F\
            &response_type=code&state=St";
        let page = google_page(line).unwrap();
        assert!(
            page.starts_with("https://accounts.google.com/o/oauth2/v2/auth?") && page.ends_with("state=St")
        );
        for elsewhere in [
            "Open the following link to authenticate the ACP server: https://accounts.google.com.example.net/x",
            "Open the following link to authenticate the ACP server: http://accounts.google.com/o/oauth2/v2/auth",
            "Open the following link to authenticate the ACP server: http://127.0.0.1:50123/?code=x",
            "Signing in…",
        ] {
            assert_eq!(google_page(elsewhere), None, "{elsewhere}");
        }
        assert_eq!(google_page(&format!("https://accounts.google.com/{}", "a".repeat(20_000))), None);
        assert_eq!(
            code_instead("Antigravity", Instead::NoBrowser),
            "Antigravity could not open a browser here, so it gives a code instead."
        );
        for why in [Instead::NoMethod, Instead::NotStarted] {
            let said = code_instead("Antigravity", why);
            assert!(said.contains("Antigravity") && said.ends_with("so it gives a code instead."), "{said}");
        }
    }

    #[test]
    fn antigravity_signs_in_with_its_acp_programs_own_command() {
        let spec = octet_backend::provider::provider("antigravity").unwrap();
        assert_eq!(arguments(spec, false, None), Some(vec!["acp".into(), "--login".into()]));
        assert_eq!(arguments(spec, true, Some("me@example.com")), Some(vec!["acp".into(), "--login".into()]));
    }

    #[test]
    fn claude_arguments_append_email_only_when_valid() {
        let claude = octet_backend::provider::provider("claude").unwrap();
        let codex = octet_backend::provider::provider("codex").unwrap();

        assert_eq!(
            arguments(claude, false, None),
            Some(vec!["auth".into(), "login".into(), "--claudeai".into()])
        );
        assert_eq!(
            arguments(claude, false, Some("me@example.com")),
            Some(vec![
                "auth".into(),
                "login".into(),
                "--claudeai".into(),
                "--email".into(),
                "me@example.com".into(),
            ])
        );
        // Invalid emails are ignored rather than passed as flags.
        for bad in ["", "not-an-email", "-bad@example.com", "me@example.com (max)", "a b@example.com"] {
            assert_eq!(
                arguments(claude, false, Some(bad)),
                Some(vec!["auth".into(), "login".into(), "--claudeai".into()]),
                "bad={bad:?}"
            );
        }
        // Non-Claude providers ignore email.
        assert_eq!(arguments(codex, false, Some("me@example.com")), Some(vec!["login".into()]));
    }

    #[test]
    fn codes_and_addresses_are_told_from_ordinary_words() {
        for code in ["NJ2W-3MV9V", "ABCD-1234", "K7QM-2XFD"] {
            assert!(is_code(code), "{code}");
        }
        for word in ["one-time", "command-line", "ONE-TIME-CODE", "AB-CD", "NJ2W3MV9V", "https://x-y"] {
            assert!(!is_code(word), "{word}");
        }
        assert_eq!(
            web_addresses("see <https://a.example/x>, or \"https://b.example\". Not http://localhost:1455."),
            ["https://a.example/x", "https://b.example"]
        );
        assert_eq!(without_colours("\u{1b}[94mblue\u{1b}[0m and plain"), "blue and plain");
    }

    #[test]
    fn why_it_failed_is_what_the_program_said_last_without_address_or_code() {
        let said = reason(
            "Claude Code",
            CLAUDE_SAID,
            "Couldn't log in: That code wasn't accepted. Sign in again to get a new code.\n",
            &["abc#def".to_string()],
        );
        assert_eq!(
            said,
            "Claude Code did not finish signing in. It said: Couldn't log in: That code wasn't accepted. \
             Sign in again to get a new code."
        );
        // A line with the address or the code in it is never passed on.
        let said = reason(
            "Codex",
            "",
            "failed for https://auth.example/x\nbad code abc#def\n",
            &["first".to_string(), "abc#def".to_string()],
        );
        assert_eq!(said, "Codex did not finish signing in.");
        // Nothing on the error output: the last thing it printed, but not its prompt.
        assert_eq!(
            reason("Claude Code", CLAUDE_SAID, "", &[]),
            "Claude Code did not finish signing in. It said: Opening browser to sign in…"
        );
    }

    #[test]
    fn standing_in_for_the_browser_writes_the_address_down() {
        let dir = std::env::temp_dir().join(format!("octet-guided-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("address.txt");
        assert!(report_address(&file, ["\"https://vendor.example/a?b=c\" ".to_string()].into_iter()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "https://vendor.example/a?b=c");
        assert!(!report_address(&dir.join("none.txt"), ["--version".to_string()].into_iter()));
        assert!(!dir.join("none.txt").exists());
    }

    #[test]
    fn decode_stream_chunk_preserves_multibyte_chars_across_boundaries() {
        let full = "café 你好 🚀 done";
        for chunk_size in 1..=5 {
            let mut pending = Vec::new();
            let mut out = String::new();
            for chunk in full.as_bytes().chunks(chunk_size) {
                out.push_str(&decode_stream_chunk(&mut pending, chunk));
            }
            assert!(pending.is_empty());
            assert!(!out.contains('\u{FFFD}'), "chunk_size={chunk_size} out={out:?}");
            assert_eq!(out, full);
        }
    }

    #[test]
    fn antigravity_unified_google_session_returns_plain_message() {
        let msg = reason_for(
            "antigravity",
            "Antigravity",
            "",
            "Error: cannot login while a unified Google session is active on this machine.\n",
            &[],
        );
        assert_eq!(
            msg,
            "Antigravity is already using a unified Google session on this computer. Sign in or switch accounts in Antigravity directly, then try again."
        );
        // Non-antigravity providers keep their regular failure reason.
        let other = reason_for("claude", "Claude Code", "", "unified Google session is active\n", &[]);
        assert!(other.starts_with("Claude Code did not finish signing in."));
    }
}
