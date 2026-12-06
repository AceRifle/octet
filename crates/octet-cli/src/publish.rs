//! `octet connect publish <name>` and `octet connect unpublish`: Connect on
//! a name of the user's own domain, through a tunnel run by Cloudflare's
//! own program (`cloudflared`, Octet's pinned copy: [`crate::cloudflared`]),
//! with nothing opened on the router.
//!
//! Publishing, step by step: the sign-in to Cloudflare (in a browser on any
//! device), a new tunnel, the name routed to it, `config.yml`, the hub told
//! (it runs the tunnel from then on), the tunnel connected, the name tried
//! from outside the way a device would, and the sign-in deleted again. A
//! step that fails takes back what was made, as far as `cloudflared` can,
//! and says what is left at Cloudflare.

use std::io::IsTerminal;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use octet_connect::admin::{self, Question, Reply, Status};
use octet_connect::files::{self, Cloudflare};
use octet_connect::outside::{self, Outside};
use octet_core::paths::Paths;
use octet_update::cloudflared as pinned;
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

use crate::cloudflared::{self, said_lines, Place, Step};
use crate::ctrl_c::Presses;

/// How publishing is asked for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Asked {
    /// Every question is answered yes (except replacing a DNS record).
    pub yes: bool,
    /// The sign-in's address without the QR code.
    pub no_qr: bool,
    /// From `octet connect setup`, which says the next step itself.
    pub in_setup: bool,
}

/// What a name must look like, said with an example.
fn name_example(text: &str) -> anyhow::Error {
    anyhow!(
        "\"{text}\" is not a name Connect can be published at. Give a name on a domain of your own, alone \
         (without https://, a path or a port), for example: octet.example.com"
    )
}

/// The name Connect is to have (D9 of stage 6): a host name of at least
/// two labels, of letters, digits and hyphens, lower-cased, at most 253
/// characters; no scheme, no path, no port.
pub fn check_name(text: &str) -> Result<String> {
    let trimmed = text.trim();
    let name = trimmed.strip_suffix('.').unwrap_or(trimmed).to_ascii_lowercase();
    if name.is_empty() || name.len() > 253 || !name.is_ascii() {
        return Err(name_example(trimmed));
    }
    let labels: Vec<&str> = name.split('.').collect();
    let label_ok = |label: &&str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    if labels.len() < 2 || !labels.iter().all(label_ok) {
        return Err(name_example(trimmed));
    }
    // (Not an address of numbers: the last label of a name has a letter.)
    if labels.last().is_some_and(|last| last.chars().all(|c| c.is_ascii_digit())) {
        return Err(name_example(trimmed));
    }
    Ok(name)
}

/// A debug build's stand-ins for times and for the public address.
fn debug_secs(name: &str, usual: u64) -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var(name).ok().and_then(|text| text.trim().parse::<f64>().ok()) {
        return Duration::from_secs_f64(secs.max(0.1));
    }
    let _ = name;
    Duration::from_secs(usual)
}

/// The address devices use: `wss://<name>`, or in a development build the
/// stand-in edge's (`OCTET_CLOUDFLARE_EDGE`).
fn public_address(name: &str) -> (String, bool) {
    #[cfg(debug_assertions)]
    if let Some(edge) = std::env::var("OCTET_CLOUDFLARE_EDGE").ok().filter(|edge| !edge.trim().is_empty()) {
        return (edge.trim().to_string(), true);
    }
    (format!("wss://{name}"), false)
}

/// One line typed at the terminal.
fn typed(question: &str) -> Result<String> {
    use std::io::{BufRead, Write};
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(answer.trim().to_string())
}

fn yes_typed(answer: &str) -> bool {
    matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes")
}

/// A yes to `question` (`[Y/n]`): `--yes`, or typed at a terminal.
fn agreed(question: &str, asked: Asked, without: &str) -> Result<bool> {
    if asked.yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!("{without}");
    }
    let answer = typed(question)?;
    Ok(answer.is_empty() || yes_typed(&answer))
}

/// What was made so far, for taking it back.
#[derive(Clone, Debug, Default)]
struct Made {
    /// The program was asked to sign in (Cloudflare may have made a token).
    signed_in: bool,
    tunnel: Option<(String, String)>,
    routed: bool,
    told_hub: bool,
}

/// `octet connect publish <name>`.
pub async fn publish(paths: &Paths, name: &str, asked: Asked) -> Result<()> {
    let name = check_name(name)?;
    let Some(hub) = files::read_hub(paths)? else {
        bail!("Connect is not set up on this computer yet. Set it up and publish it in one go: octet connect setup --public {name}");
    };
    let status = match admin::ask(paths, &Question::Status).await {
        Ok(Reply::Status(status)) => status,
        Ok(_) => bail!("Connect on this computer gave an answer Octet did not expect."),
        Err(err) if err.to_string() == admin::NOT_RUNNING => {
            bail!("Connect is not running on this computer. Start it first with: octet connect start")
        }
        Err(err) => return Err(err),
    };
    if let Some(published) = &status.published {
        if published.name != name {
            bail!(
                "Connect is already published at {}. To publish it at {name} instead, unpublish it first: octet \
                 connect unpublish",
                published.name
            );
        }
        return check_again(&hub.public_key, &status).await;
    }
    if files::read_cloudflare(paths)?.is_some() {
        bail!("Connect was started without its tunnel. Start it again (octet connect stop, then octet connect start), then publish.");
    }
    // A computer Octet has no `cloudflared` for is told so before anything.
    let plan = match cloudflared::stood_in() {
        true => None,
        false => Some(pinned::plan()?),
    };

    // What happens, what is needed, and a yes.
    println!("Publishing Connect at {name}:");
    println!(
        "  Octet makes a tunnel at Cloudflare that carries {name} to Connect on this computer. Nothing is opened \
         on your router."
    );
    println!(
        "  You need a domain whose DNS is managed at Cloudflare (the free plan will do), and to sign in to \
         Cloudflare once, in a browser on any device."
    );
    println!(
        "  Cloudflare will see who connects and how much, but not your conversations: Octet seals those itself."
    );
    println!("  From then on, every new device has to be let in, here or on a device that is already in.");
    let without = format!(
        "Nobody is here to say yes. To publish without being asked: octet connect publish {name} --yes"
    );
    if !agreed("Go ahead? [Y/n] ", asked, &without)? {
        println!("Nothing was changed.");
        return Ok(());
    }
    // From here on Ctrl+C stops publishing (and what was made is taken
    // back), also when whatever started Octet had it ignored.
    crate::ctrl_c::heed();

    let place = Place::of(paths);
    let program = cloudflared::program(paths);
    if let Some(plan) = &plan {
        get_program(&program, plan, &name, asked).await?;
    }
    place.prepare()?;
    // (A sign-in left from a try that was stopped is not used: the user
    // chooses the domain again.)
    place.forget_sign_in();

    let made = Arc::new(Mutex::new(Made::default()));
    let presses = Presses::listen();
    let flow = steps(paths, &place, &program, &name, &hub.public_key, status.port, asked, made.clone());
    let outcome = tokio::select! {
        outcome = flow => outcome,
        _ = presses.press() => Err(Stop::Stopped),
    };
    match decided(outcome, &presses, moment()).await {
        Ok(found) => {
            place.forget_sign_in();
            println!(
                "Octet deleted its sign-in to Cloudflare (cert.pem): the tunnel does not need it, and a server \
                 should not keep it. The API token it stood for can be deleted in the Cloudflare dashboard → My \
                 Profile → API Tokens."
            );
            let (address, _) = public_address(&name);
            if found == Outside::Works {
                println!("\nConnect is published: your devices reach it at {address}.");
            } else {
                println!(
                    "\nConnect is published at {address}, but it does not work from outside yet (see above)."
                );
            }
            println!(
                "Devices that joined through another address do not know this one: to reach Connect here, each \
                 has to join again, with a link from: octet connect pair"
            );
            if !asked.in_setup {
                println!("Next, add a device with: octet connect pair (it then has to be let in).");
            }
            match found {
                Outside::Works => Ok(()),
                _ => Err(anyhow!("{name} does not reach Connect from outside yet.")),
            }
        }
        Err(stop) => {
            let made = made.lock().unwrap().clone();
            match &stop {
                Stop::Stopped => println!("\nPublishing was stopped."),
                Stop::Failed(why) => println!("{why}"),
            }
            undo(paths, &place, &program, &name, &made).await;
            bail!("Connect was not published at {name}.")
        }
    }
}

/// Why publishing did not go through.
enum Stop {
    /// Ctrl+C.
    Stopped,
    /// A step failed: what to say.
    Failed(String),
}

impl From<anyhow::Error> for Stop {
    fn from(err: anyhow::Error) -> Self {
        Stop::Failed(format!("{err:#}"))
    }
}

fn failed(why: impl Into<String>) -> Stop {
    Stop::Failed(why.into())
}

/// How long a step that failed waits for a Ctrl+C that may be on its way.
const MOMENT: Duration = Duration::from_millis(500);

/// [`MOMENT`], or in a development build the one a test names.
fn moment() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) =
        std::env::var("OCTET_CTRL_C_MOMENT_SECS").ok().and_then(|text| text.trim().parse::<f64>().ok())
    {
        return Duration::from_secs_f64(secs.max(0.0));
    }
    MOMENT
}

/// What publishing that ended comes to. At a terminal Ctrl+C reaches every
/// program in the foreground: Octet, and Cloudflare's program for the step
/// that runs, which may end of it (and the step fail) before Octet sees its
/// own Ctrl+C. So a step that failed when Ctrl+C was pressed, or is within
/// `moment`, was stopped: whichever of the two was seen first, every wait
/// of publishing says so. What was made is taken back the same way.
async fn decided(
    outcome: Result<Outside, Stop>,
    presses: &Presses,
    moment: Duration,
) -> Result<Outside, Stop> {
    match outcome {
        Err(Stop::Failed(_)) if presses.within(moment).await => Err(Stop::Stopped),
        outcome => outcome,
    }
}

/// Octet's own copy of `cloudflared`, fetched after a yes when it is not
/// there (or not the pinned one).
async fn get_program(program: &Path, plan: &pinned::Plan, name: &str, asked: Asked) -> Result<()> {
    let (check, check_plan) = (program.to_path_buf(), plan.clone());
    let have =
        tokio::task::spawn_blocking(move || pinned::is_pinned(&check, &check_plan)).await.unwrap_or(false);
    if have {
        return Ok(());
    }
    let megabytes = plan.bytes.div_ceil(1024 * 1024);
    println!(
        "\nOctet needs its own copy of Cloudflare's program cloudflared (version {}, {megabytes} MB), from GitHub:\n  {}",
        plan.version, plan.url
    );
    let without =
        format!("Nobody is here to say yes. To fetch it and publish without being asked: octet connect publish {name} --yes");
    if !agreed("Fetch it now? [Y/n] ", asked, &without)? {
        bail!("Connect was not published: it needs Cloudflare's program.");
    }
    println!("Fetching cloudflared…");
    let (dest, plan) = (program.to_path_buf(), plan.clone());
    tokio::task::spawn_blocking(move || pinned::fetch(&plan, &dest))
        .await
        .map_err(|_| anyhow!("The download of cloudflared stopped."))??;
    println!("cloudflared {} is fetched and checked.", pinned::VERSION);
    Ok(())
}

/// A tunnel name of Octet's own: `octet-` and 8 lowercase letters and digits.
fn tunnel_name() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let random = format!("{}{}", octet_core::new_id(), octet_core::new_id());
    // (The last 16 hex digits of a v7 id are random.)
    let hex: Vec<u8> = random[16..32].bytes().chain(random[48..64].bytes()).collect();
    let suffix: String = hex
        .chunks(2)
        .take(8)
        .map(|pair| {
            let value = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("00"), 16).unwrap_or(0);
            ALPHABET[usize::from(value) % ALPHABET.len()] as char
        })
        .collect();
    format!("octet-{suffix}")
}

/// What one run of `cloudflared` did.
struct Ran {
    ok: bool,
    out: String,
    err: String,
}

/// Run one step and collect what it says. `wait`: how long it may take.
async fn ran(place: &Place, program: &Path, step: &Step, wait: Duration) -> Result<Ran> {
    let mut command = tokio::process::Command::from(cloudflared::command(place, program, step));
    command.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn().map_err(|err| cloudflared::not_started(program, &err))?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let reading = async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let read_out = async {
            if let Some(pipe) = stdout.as_mut() {
                let _ = pipe.read_to_end(&mut out).await;
            }
        };
        let read_err = async {
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.read_to_end(&mut err).await;
            }
        };
        tokio::join!(read_out, read_err);
        let status = child.wait().await;
        (status, out, err)
    };
    match tokio::time::timeout(wait, reading).await {
        Ok((status, out, err)) => Ok(Ran {
            ok: status.is_ok_and(|status| status.success()),
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
        }),
        Err(_) => Err(anyhow!("Cloudflare's program did not finish in time.")),
    }
}

const STEP_WAIT: Duration = Duration::from_secs(120);

#[allow(clippy::too_many_arguments)]
async fn steps(
    paths: &Paths,
    place: &Place,
    program: &Path,
    name: &str,
    hub_key: &str,
    port: u16,
    asked: Asked,
    made: Arc<Mutex<Made>>,
) -> Result<Outside, Stop> {
    // 1. The sign-in.
    made.lock().unwrap().signed_in = true;
    sign_in(place, program, name, asked).await?;

    // 2. The tunnel.
    let tunnel_name = tunnel_name();
    let created = ran(place, program, &Step::Create { name: tunnel_name.clone() }, STEP_WAIT).await?;
    let id = serde_json::from_str::<serde_json::Value>(created.out.trim())
        .ok()
        .and_then(|tunnel| tunnel["id"].as_str().map(str::to_string))
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    let id = match (created.ok, id) {
        (true, Some(id)) => id,
        _ if created.err.contains("tunnel with name already exists") => {
            return Err(failed(format!(
            "Cloudflare already has a tunnel called {tunnel_name}. Try again: octet connect publish {name}"
        )))
        }
        _ => {
            return Err(failed(format!(
                "Cloudflare did not make the tunnel. What its program said:{}",
                said_lines(&created.err)
            )))
        }
    };
    cloudflared::owner_only(&place.credentials);
    made.lock().unwrap().tunnel = Some((id.clone(), tunnel_name.clone()));
    println!("The tunnel {tunnel_name} is made.");

    // 3. The name.
    route(place, program, &id, name).await?;
    made.lock().unwrap().routed = true;
    println!("{name} now points at the tunnel.");

    // 4. What the tunnel passes on, and to where.
    let text = cloudflared::config_text(Some((&id, &place.credentials, name, port)));
    cloudflared::write_owner_only(&place.config, &text)?;

    // 5. The hub runs it.
    let (address, stood_in) = public_address(name);
    let question = Question::Publish {
        name: name.to_string(),
        tunnel: id.clone(),
        tunnel_name: Some(tunnel_name.clone()),
        address: stood_in.then(|| address.clone()),
    };
    admin::ask(paths, &question).await?;
    made.lock().unwrap().told_hub = true;
    println!("Connect runs the tunnel now. Waiting for it to connect to Cloudflare…");
    let wait = debug_secs("OCTET_CLOUDFLARE_CONNECT_SECS", 60);
    let started = Instant::now();
    loop {
        let state = match admin::ask(paths, &Question::Status).await {
            Ok(Reply::Status(status)) => status.published.and_then(|published| published.state),
            _ => None,
        };
        if state.as_ref().is_some_and(|state| state.connected) {
            break;
        }
        if started.elapsed() >= wait {
            let why = state.and_then(|state| state.why).map(|why| format!(" {why}")).unwrap_or_default();
            return Err(failed(format!(
                "The tunnel did not connect to Cloudflare within {} seconds.{why} This computer has to be able to \
                 reach Cloudflare on the internet (port 7844).",
                wait.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    println!("The tunnel is connected.");

    // 6. From outside, as a device would.
    println!(
        "Checking from outside that {name} reaches Connect (a new name can take a few minutes to appear)…"
    );
    let found = outside::check_for(
        &address,
        hub_key,
        debug_secs("OCTET_CLOUDFLARE_CHECK_SECS", 180),
        Duration::from_secs(5).min(debug_secs("OCTET_CLOUDFLARE_CHECK_SECS", 180) / 4),
    )
    .await;
    println!("{}", outside_line(name, &tunnel_name, &found));
    Ok(found)
}

/// What the check from outside found, in a sentence.
fn outside_line(name: &str, tunnel_name: &str, found: &Outside) -> String {
    let again = format!("Then check again with: octet connect publish {name}");
    match found {
        Outside::Works => format!("Checked from outside: {name} reaches this Connect."),
        Outside::NoName => format!(
            "{name} cannot be found on the internet yet. A new name can take a few minutes to appear. Check again \
             in a while with: octet connect publish {name}"
        ),
        Outside::Unreachable | Outside::NoAnswer => format!(
            "{name} was found, but nothing answered there in time. Check again in a few minutes with: octet \
             connect publish {name}"
        ),
        Outside::NotConnected => format!(
            "Cloudflare answers for {name}, but says the tunnel is not connected. Check that Connect runs here \
             (octet connect status). {again}"
        ),
        Outside::Refused(status) => format!(
            "Cloudflare answers for {name}, but refuses the kind of connection Connect needs (a WebSocket; answer \
             {status}). Switch WebSockets on for your domain: Cloudflare dashboard → your domain → Network → \
             WebSockets. {again}"
        ),
        Outside::SomethingElse => format!(
            "Something answered at {name}, but it is not this Connect. Check in the Cloudflare dashboard (your \
             domain → DNS → Records) that {name} points at the tunnel {tunnel_name}. {again}"
        ),
    }
}

/// `tunnel login`: the address and what to do with it, then the wait.
async fn sign_in(place: &Place, program: &Path, name: &str, asked: Asked) -> Result<(), Stop> {
    let mut command = tokio::process::Command::from(cloudflared::command(place, program, &Step::Login));
    command.stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn().map_err(|err| cloudflared::not_started(program, &err))?;
    let stderr = child.stderr.take();
    let said = Arc::new(Mutex::new(String::new()));
    let kept = said.clone();
    let no_qr = asked.no_qr;
    let name_owned = name.to_string();
    let wait = debug_secs("OCTET_CLOUDFLARE_LOGIN_SECS", 12 * 60);
    let within = spoken(wait);
    let reading = tokio::spawn(async move {
        let Some(stderr) = stderr else { return };
        let mut lines = tokio::io::BufReader::new(stderr).lines();
        let mut shown = false;
        while let Ok(Some(line)) = lines.next_line().await {
            let line = line.trim().to_string();
            if !shown && line.starts_with("https://dash.cloudflare.com/argotunnel?") {
                shown = true;
                println!(
                    "\nOpen this address on any device, sign in to Cloudflare, and choose the domain that \
                     {name_owned} belongs to:\n  {line}"
                );
                if !no_qr {
                    crate::connect::print_code_as(&line, "Or point a phone's camera at this code:");
                }
                println!("Waiting for the sign-in (up to {within}; Ctrl+C stops)…");
            } else {
                let mut said = kept.lock().unwrap();
                said.push_str(&line);
                said.push('\n');
            }
        }
    });
    let ended = tokio::time::timeout(wait, child.wait()).await;
    if ended.is_err() {
        let _ = child.kill().await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), reading).await;
    if place.signed_in() {
        println!("Signed in to Cloudflare.");
        return Ok(());
    }
    if ended.is_err() {
        return Err(failed(format!("The sign-in to Cloudflare was not finished within {}.", spoken(wait))));
    }
    let said = said.lock().unwrap().clone();
    Err(failed(format!(
        "The sign-in to Cloudflare did not go through. What its program said:{}",
        said_lines(&said)
    )))
}

/// A wait in words, as the sign-in's lines say it: whole minutes from one
/// minute on (rounded up), seconds below.
fn spoken(wait: Duration) -> String {
    match wait.as_secs_f64().ceil() as u64 {
        secs if secs >= 60 => match secs.div_ceil(60) {
            1 => "1 minute".to_string(),
            minutes => format!("{minutes} minutes"),
        },
        0 | 1 => "1 second".to_string(),
        secs => format!("{secs} seconds"),
    }
}

/// `tunnel route dns`: and when the name has a record already, the
/// question whether to replace it, only to somebody at a terminal.
async fn route(place: &Place, program: &Path, id: &str, name: &str) -> Result<(), Stop> {
    let step = Step::Route { id: id.to_string(), name: name.to_string(), overwrite: false };
    let routed = ran(place, program, &step, STEP_WAIT).await?;
    if routed.ok {
        return Ok(());
    }
    if !routed.err.contains("record with that host already exists") {
        return Err(failed(format!(
            "Cloudflare did not point {name} at the tunnel. What its program said:{}",
            said_lines(&routed.err)
        )));
    }
    println!(
        "\n{name} already has a DNS record at Cloudflare (it may point at another site or service of yours). \
         Octet can replace it with one for Connect: {name} would stop pointing at whatever it points at now."
    );
    if !std::io::stdin().is_terminal() {
        return Err(failed(format!(
            "The record was not replaced: that needs a yes typed at a terminal. Run octet connect publish {name} \
             at a terminal, or choose another name."
        )));
    }
    if !yes_typed(&typed(&format!("Replace the record of {name}? [y/N] "))?) {
        return Err(failed(format!("The record of {name} was left as it is.")));
    }
    let step = Step::Route { id: id.to_string(), name: name.to_string(), overwrite: true };
    let routed = ran(place, program, &step, STEP_WAIT).await?;
    if !routed.ok {
        return Err(failed(format!(
            "Cloudflare did not replace the record of {name}. What its program said:{}",
            said_lines(&routed.err)
        )));
    }
    Ok(())
}

/// Wait until the hub's tunnel has ended (its pid file is gone), at most
/// ten seconds.
pub(crate) async fn tunnel_ended(place: &Place) {
    for _ in 0..100 {
        if !place.pid.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Take back what a publish that did not go through made, and say what is
/// left at Cloudflare.
async fn undo(paths: &Paths, place: &Place, program: &Path, name: &str, made: &Made) {
    if made.told_hub {
        if let Err(err) = admin::ask(paths, &Question::Unpublish).await {
            println!("Connect could not be told to stop the tunnel ({err:#}).");
        }
        tunnel_ended(place).await;
    }
    let mut tunnel_left = None;
    if let Some((id, tunnel_name)) = &made.tunnel {
        let _ = ran(place, program, &Step::Cleanup { id: id.clone() }, STEP_WAIT).await;
        match ran(place, program, &Step::Delete { id: id.clone() }, STEP_WAIT).await {
            Ok(deleted) if deleted.ok => {
                println!("The tunnel {tunnel_name} was deleted at Cloudflare again.")
            }
            _ => tunnel_left = Some(tunnel_name.clone()),
        }
    }
    remove_files(place);
    let had_sign_in = place.signed_in();
    place.forget_sign_in();
    let mut lines = Vec::new();
    if let Some(tunnel_name) = tunnel_left {
        lines.push(tunnel_line(&tunnel_name));
    }
    if made.routed {
        lines.push(record_line(name));
    }
    if had_sign_in {
        lines.push(
            "Octet deleted its sign-in to Cloudflare (cert.pem). The API token it stood for can be deleted in \
             the Cloudflare dashboard → My Profile → API Tokens."
                .to_string(),
        );
    } else if made.signed_in && made.tunnel.is_none() {
        lines.push(
            "If you had already chosen a domain, Cloudflare made an API token for the sign-in: you can delete it in \
             the Cloudflare dashboard → My Profile → API Tokens."
                .to_string(),
        );
    }
    if made.tunnel.is_none() && !made.routed {
        lines.insert(0, "No tunnel was made at Cloudflare.".to_string());
    }
    for line in lines {
        println!("{line}");
    }
}

/// The tunnel left at Cloudflare, in a sentence.
fn tunnel_line(tunnel_name: &str) -> String {
    format!(
        "The tunnel {tunnel_name} is still in your Cloudflare account (dashboard: Networking → Tunnels). It does \
         nothing while no tunnel runs; delete it there if you like."
    )
}

/// The DNS record left at Cloudflare, in a sentence.
fn record_line(name: &str) -> String {
    format!(
        "The DNS record {name} is still in your Cloudflare account (your domain's DNS → Records): Cloudflare's \
         program cannot remove it. It does nothing while no tunnel runs; delete it there if you like."
    )
}

/// The two things an unpublished Connect leaves in the user's Cloudflare
/// account (D5 of stage 6).
pub fn left_at_cloudflare(published: &Cloudflare) -> String {
    let tunnel = published.tunnel_name.clone().unwrap_or_else(|| published.tunnel.clone());
    format!(
        "Two things are left in your Cloudflare account that Octet cannot remove without signing in again: the \
         tunnel {tunnel} (dashboard: Networking → Tunnels) and the DNS record {} (your domain's DNS → Records). \
         Both do nothing while no tunnel runs; delete them there if you like.",
        published.name
    )
}

fn remove_files(place: &Place) {
    for file in place.published_files() {
        let _ = std::fs::remove_file(file);
    }
}

/// `publish` with the name it has already: how it is, from outside too;
/// nothing is changed.
async fn check_again(hub_key: &str, status: &Status) -> Result<()> {
    let Some(published) = &status.published else { return Ok(()) };
    let name = &published.name;
    println!("Connect is already published at {name}. Nothing was changed.");
    println!("{}", tunnel_state_line(published));
    let (address, _) = public_address(name);
    println!("Checking from outside that {name} reaches Connect…");
    let found = outside::check_for(
        &address,
        hub_key,
        debug_secs("OCTET_CLOUDFLARE_CHECK_SECS", 30),
        Duration::from_secs(5).min(debug_secs("OCTET_CLOUDFLARE_CHECK_SECS", 30) / 4),
    )
    .await;
    let tunnel_name = published.tunnel_name.clone().unwrap_or_else(|| published.tunnel.clone());
    println!("{}", outside_line(name, &tunnel_name, &found));
    match found {
        Outside::Works => Ok(()),
        _ => bail!("{name} does not reach Connect from outside right now."),
    }
}

/// How the tunnel is, in a sentence (for `status` too).
pub fn tunnel_state_line(published: &admin::Published) -> String {
    let name = &published.name;
    match &published.state {
        None => format!(
            "It is published through Cloudflare as {name}, but this Connect was started without its tunnel. Start \
             it again: octet connect stop, then octet connect start"
        ),
        Some(state) if state.connected => {
            let connections = match state.connections {
                1 => "1 connection".to_string(),
                n => format!("{n} connections"),
            };
            format!("It is published through Cloudflare as {name}: the tunnel is connected ({connections}).")
        }
        Some(state) => {
            let since = state.since.map(|at| format!(" (since {})", crate::connect::clock(at))).unwrap_or_default();
            let why = state.why.as_ref().map(|why| format!(" {why}")).unwrap_or_default();
            format!("It is published through Cloudflare as {name}: the tunnel is not connected{since}.{why}")
        }
    }
}

/// `octet connect unpublish`.
pub async fn unpublish(paths: &Paths, yes: bool) -> Result<()> {
    if files::read_hub(paths)?.is_none() {
        println!("Connect is not set up on this computer.");
        return Ok(());
    }
    let Some(published) = files::read_cloudflare(paths)? else {
        println!("Connect is not published under a name of your own.");
        return Ok(());
    };
    println!(
        "Unpublishing takes {} away from Connect: every device but this computer loses its way in, until Connect \
         is published again or reached another way.",
        published.name
    );
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!(
                "Nobody is here to say yes. To unpublish without being asked: octet connect unpublish --yes"
            );
        }
        if !yes_typed(&typed("Unpublish? [y/N] ")?) {
            println!("Nothing was changed.");
            return Ok(());
        }
    }
    take_back(paths).await?;
    println!("Connect is no longer published at {}.", published.name);
    println!("{}", left_at_cloudflare(&published));
    Ok(())
}

/// The tunnel stopped, `address`, `public` and `cloudflare` cleared (by the
/// hub, or in `hub.json` when it does not run), and the tunnel's files
/// removed. The program stays.
async fn take_back(paths: &Paths) -> Result<()> {
    let place = Place::of(paths);
    match admin::ask(paths, &Question::Unpublish).await {
        Ok(_) => tunnel_ended(&place).await,
        Err(err) if err.to_string() == admin::NOT_RUNNING => {
            if let Some(hub) = files::read_hub(paths)? {
                let cleared = files::HubFile { address: None, public: false, ..hub };
                files::write_hub_with(paths, &cleared, None)?;
            }
        }
        Err(err) => return Err(err),
    }
    remove_files(&place);
    place.forget_sign_in();
    Ok(())
}

/// For `octet connect remove` and `octet uninstall`: what is published is
/// taken back as by `unpublish`, the program goes too, and the lines about
/// what is left at Cloudflare are said. Nothing when nothing is published.
pub async fn leave(paths: &Paths) {
    let Ok(Some(published)) = files::read_cloudflare(paths) else { return };
    if let Err(err) = take_back(paths).await {
        println!("What was published at Cloudflare could not be taken back here: {err:#}");
    }
    let folder = Place::of(paths).folder;
    let _ = std::fs::remove_dir_all(&folder);
    println!("Connect is no longer published at {}.", published.name);
    println!("{}", left_at_cloudflare(&published));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_host_names_of_two_labels_or_more() {
        assert_eq!(check_name("Octet.Example.COM").unwrap(), "octet.example.com");
        assert_eq!(check_name(" octet.example.com. ").unwrap(), "octet.example.com");
        assert_eq!(check_name("a-b.c-d.example").unwrap(), "a-b.c-d.example");
        for bad in [
            "",
            "example",
            "https://octet.example.com",
            "octet.example.com/path",
            "octet.example.com:443",
            "octet..example.com",
            "-octet.example.com",
            "octet-.example.com",
            "oct_et.example.com",
            "octet example.com",
            "192.168.1.10",
            "ö.example.com",
            &format!("{}.com", "a".repeat(64)),
            &format!("{}.com", ["abcdefghij"; 25].join(".")),
        ] {
            let err = check_name(bad).unwrap_err().to_string();
            assert!(err.contains("for example: octet.example.com"), "{bad}: {err}");
        }
    }

    #[test]
    fn waits_are_said_in_minutes_or_seconds() {
        assert_eq!(spoken(Duration::from_secs(12 * 60)), "12 minutes");
        assert_eq!(spoken(Duration::from_secs(90)), "2 minutes");
        assert_eq!(spoken(Duration::from_secs(60)), "1 minute");
        assert_eq!(spoken(Duration::from_secs(30)), "30 seconds");
        assert_eq!(spoken(Duration::from_secs_f64(2.5)), "3 seconds");
        assert_eq!(spoken(Duration::from_millis(100)), "1 second");
    }

    #[test]
    fn tunnel_names_are_octet_and_eight_letters_or_digits() {
        let name = tunnel_name();
        let suffix = name.strip_prefix("octet-").unwrap();
        assert_eq!(suffix.len(), 8, "{name}");
        assert!(suffix.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{name}");
        assert_ne!(tunnel_name(), tunnel_name());
    }

    #[test]
    fn what_is_left_at_cloudflare_names_both_things_and_where() {
        let published = Cloudflare {
            name: "octet.example.com".into(),
            tunnel: "6ff4".into(),
            tunnel_name: Some("octet-ab12cd34".into()),
        };
        let said = left_at_cloudflare(&published);
        assert!(said.contains("the tunnel octet-ab12cd34 (dashboard: Networking → Tunnels)"), "{said}");
        assert!(said.contains("the DNS record octet.example.com (your domain's DNS → Records)"), "{said}");
        assert!(said.contains("do nothing while no tunnel runs"), "{said}");
    }

    #[tokio::test]
    async fn a_step_that_failed_by_ctrl_c_was_stopped_whichever_came_first() {
        let failed_step = || Err(failed("The sign-in to Cloudflare did not go through."));
        let stopped = |outcome: &Result<Outside, Stop>| matches!(outcome, Err(Stop::Stopped));
        let moment = Duration::from_secs(30);

        // Octet's own Ctrl+C first, then the step's program ended of it.
        let presses = Presses::default();
        presses.note();
        assert!(stopped(&decided(failed_step(), &presses, moment).await));

        // The step's program ended first; Octet's own Ctrl+C a moment later.
        let presses = Presses::default();
        let late = presses.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            late.note();
        });
        assert!(stopped(&decided(failed_step(), &presses, moment).await));

        // No Ctrl+C: the step failed, and says why.
        let presses = Presses::default();
        let outcome = decided(failed_step(), &presses, Duration::from_millis(100)).await;
        assert!(matches!(&outcome, Err(Stop::Failed(why)) if why.contains("did not go through")));

        // What went through, or was stopped, stays as it is.
        let presses = Presses::default();
        presses.note();
        assert!(matches!(decided(Ok(Outside::Works), &presses, moment).await, Ok(Outside::Works)));
        assert!(stopped(&decided(Err(Stop::Stopped), &Presses::default(), Duration::ZERO).await));
    }

    #[test]
    fn each_outside_finding_has_its_sentence() {
        let line = |found| outside_line("octet.example.com", "octet-ab12cd34", &found);
        assert!(line(Outside::Works).contains("reaches this Connect"));
        assert!(line(Outside::NoName).contains("cannot be found on the internet yet"));
        assert!(line(Outside::NotConnected).contains("says the tunnel is not connected"));
        assert!(line(Outside::Refused(403)).contains("Network → WebSockets"));
        assert!(line(Outside::SomethingElse).contains("it is not this Connect"));
    }
}
