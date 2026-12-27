//! `octet profile …`, `octet settings …` and `octet agents …`.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_core::model::{Account, AgentInfo, Profile, ProviderCatalog};
use octet_core::paths::Paths;
use octet_core::proto::{ConnectAccess, LongestWait, Notification, Settings};
use octet_engine::Client;
use octet_routing::resolve::{resolve_choice, resolve_target};

use crate::common::find_account;

// ───────────────────────── Model Profiles ─────────────────────────

#[derive(Subcommand)]
pub enum ProfileAction {
    /// Show your Model Profiles.
    List,
    /// Create a profile, or replace the one with the same name.
    Set {
        /// The profile's name, e.g. coder.
        alias: String,
        /// The models to use, best first, each in quotes: "opus high" "codex sol high".
        #[arg(required = true)]
        rows: Vec<String>,
        /// Only use these accounts (names or ids, separated by commas). Default: all of them.
        #[arg(long, value_delimiter = ',')]
        accounts: Vec<String>,
    },
    /// Delete a profile. Threads that used it stay on the model they are on.
    Remove { alias: String },
}

pub async fn profile(paths: &Paths, action: Option<ProfileAction>) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    match action.unwrap_or(ProfileAction::List) {
        ProfileAction::List => {
            let profiles = client.profiles().await?;
            if profiles.is_empty() {
                println!("No Model Profiles yet. Create one with:");
                println!("  octet profile set coder \"opus high\" \"codex\"");
                return Ok(());
            }
            let accounts = client.accounts().await?;
            for profile in &profiles {
                print_profile(profile, &accounts);
            }
        }
        ProfileAction::Set { alias, rows, accounts } => {
            let catalog = client.catalog(false).await?;
            let known = client.accounts().await?;
            let wanted = make_profile(&catalog, &known, &alias, &rows, &accounts)?;
            let alias = wanted.alias.trim().to_string();
            let profiles = client.put_profile(wanted).await?;
            if let Some(saved) = profiles.iter().find(|profile| profile.alias.eq_ignore_ascii_case(&alias)) {
                print_profile(saved, &known);
                println!(
                    "Use it with `octet run --profile {}`, or pick it in the model switcher.",
                    saved.alias
                );
            }
        }
        ProfileAction::Remove { alias } => {
            client.remove_profile(&alias).await?;
            println!("Removed the profile {}.", alias.trim());
        }
    }
    Ok(())
}

/// Put a profile together from what the user wrote: every row as loose model
/// text ("opus high"), every account by its name or id.
pub fn make_profile(
    catalog: &[ProviderCatalog],
    known: &[Account],
    alias: &str,
    rows: &[String],
    accounts: &[String],
) -> Result<Profile> {
    let rows = rows.iter().map(|row| resolve_target(catalog, None, row)).collect::<Result<Vec<_>>>()?;
    let allowed = accounts
        .iter()
        .filter(|wanted| !wanted.trim().is_empty())
        .map(|wanted| find_account(known, wanted).map(|account| account.id.clone()))
        .collect::<Result<Vec<_>>>()?;
    Ok(Profile { alias: alias.to_string(), rows, accounts: (!allowed.is_empty()).then_some(allowed) })
}

/// A profile's models on one line, best first.
pub fn rows_summary(profile: &Profile) -> String {
    profile.rows.iter().map(|row| row.label()).collect::<Vec<_>>().join(" → ")
}

/// The models of a profile typed on one line: either each in quotes
/// (`"opus high" "codex"`) or with `;` between them (`opus high; codex`).
pub fn split_rows(text: &str) -> Vec<String> {
    let parts: Vec<&str> = if text.contains('"') {
        text.split('"').enumerate().filter(|(index, _)| index % 2 == 1).map(|(_, part)| part).collect()
    } else {
        text.split(';').collect()
    };
    parts.into_iter().map(str::trim).filter(|part| !part.is_empty()).map(str::to_string).collect()
}

fn print_profile(profile: &Profile, accounts: &[Account]) {
    let allowed = match &profile.accounts {
        None => "all accounts".to_string(),
        Some(ids) => {
            let names: Vec<&str> = ids
                .iter()
                .map(|id| accounts.iter().find(|a| &a.id == id).map_or("(removed)", |a| a.label.as_str()))
                .collect();
            format!("accounts: {}", names.join(", "))
        }
    };
    println!("{}   ({allowed})", profile.alias);
    for (index, row) in profile.rows.iter().enumerate() {
        println!("  {}. {}", index + 1, row.label());
    }
}

// ───────────────────────── switches ─────────────────────────

/// The switches, by the name used on the command line.
pub const SWITCHES: [(&str, &str); 15] = [
    ("failover", "When an account runs out, carry on with the next account of the same provider"),
    ("notifications", "Tell me when a thread finishes, needs an answer or runs out of usage"),
    ("keep-awake", "Keep the computer from sleeping while threads are working"),
    ("sub-agents", "Let the AI hand jobs to sub-agents, on any model"),
    ("house-rules", "Give every AI Octet's working rules (see them with: octet settings rules)"),
    ("start-with-computer", "Start Octet in the background when I sign in, so automations run by themselves"),
    (
        "stay-on",
        "Keep Octet running in the background all the time, so this computer can take work at any hour",
    ),
    (
        "guard",
        "Refuse a short list of commands that are never meant (deleting your home folder or a disk, formatting \
         a disk, deleting a GitHub repository)",
    ),
    (
        "wait-for-reset",
        "When a thread stops at a usage limit, a busy service or a lost connection, carry on by itself \
         once that has passed",
    ),
    ("written-names", "Let a small model of the same account write thread names and suggest commit messages"),
    (
        "claude-keeps-memory",
        "Going back or forking at a point on Claude Code keeps Claude Code's own memory up to that point (to be \
         tried: it rests on an option Claude Code does not document)",
    ),
    (
        "codex-shared",
        "The Codex accounts on this computer share their conversations, so a thread that moves to another \
         one carries on in the same Codex conversation (switching it off stops new accounts joining; those \
         that joined stay joined)",
    ),
    ("provider-updates", "Octet looks for new versions of the AI programs you use"),
    ("auto-update", "Octet checks for signed updates to itself and keeps itself up to date in the background"),
    ("computer-use", "Let threads inspect and control desktop apps on this computer (asks per app)"),
];

pub fn switch<'a>(settings: &'a mut Settings, key: &str) -> Option<&'a mut bool> {
    match key.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "failover" => Some(&mut settings.failover),
        "notifications" => Some(&mut settings.notifications),
        "keep-awake" => Some(&mut settings.keep_awake),
        "sub-agents" => Some(&mut settings.sub_agents),
        "house-rules" => Some(&mut settings.house_rules),
        "start-with-computer" => Some(&mut settings.start_with_computer),
        "stay-on" => Some(&mut settings.stay_on),
        "guard" => Some(&mut settings.guard),
        "wait-for-reset" => Some(&mut settings.wait_for_reset),
        "written-names" => Some(&mut settings.written_names),
        "claude-keeps-memory" => Some(&mut settings.claude_keeps_memory),
        "codex-shared" => Some(&mut settings.codex_shared),
        "provider-updates" => Some(&mut settings.provider_updates),
        "auto-update" => Some(&mut settings.auto_update),
        "computer-use" => Some(&mut settings.computer_use),
        "computer-use-remote" => Some(&mut settings.computer_use_remote),
        _ => None,
    }
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// What switching `stay-on` on means on this system, in one sentence.
pub fn stay_on_means() -> &'static str {
    if cfg!(target_os = "linux") {
        "Octet now keeps running in the background, starts when this computer starts, and is started \
         again if it stops."
    } else {
        "Octet now keeps running in the background while you are signed in to this computer. To have it \
         start by itself too: octet settings start-with-computer on"
    }
}

/// How to tell that `claude-keeps-memory` works, said when it is switched on.
pub const KEEPS_MEMORY_CHECK: &str =
    "To see that it works: after going back, ask the AI what it remembers doing \
     last. It must not know the work that was undone. If it does, switch this off again.";

/// What switching `codex-shared` off does, said when it is.
pub const CODEX_SHARED_OFF: &str =
    "No other Codex account joins the shared conversations now, and a thread that moves to another \
     account is told what was said instead. Accounts that joined already stay joined.";

/// The setting that is not a switch: what the user's other devices may do
/// on this computer through Octet Connect.
pub const CONNECT: &str = "connect";

/// The three things `connect` can be, each with what it means.
pub const CONNECT_CHOICES: [(&str, ConnectAccess, &str); 3] = [
    (
        "everything",
        ConnectAccess::Everything,
        "Your other devices can do here what you can do sitting at this computer.",
    ),
    ("look", ConnectAccess::Look, "Your other devices can read this computer's threads and change nothing."),
    (
        "copy",
        ConnectAccess::Copy,
        "Your other devices can read Connect's copy of this computer's conversations, and nothing else: nothing here can be opened or done from another device.",
    ),
];

/// The setting for how long Octet waits for a limit to reset at most.
pub const LONGEST_WAIT: &str = "longest-wait";

/// What `longest-wait` can be, as typed.
pub const LONGEST_WAIT_CHOICES: [(&str, LongestWait, &str); 3] = [
    ("6h", LongestWait::SixHours, "Octet waits for a limit that resets within 6 hours."),
    ("24h", LongestWait::OneDay, "Octet waits for a limit that resets within 24 hours."),
    ("none", LongestWait::NoLimit, "Octet waits for a limit however long it takes to reset."),
];

fn longest_wait_word(longest: LongestWait) -> &'static str {
    LONGEST_WAIT_CHOICES.iter().find(|(_, choice, _)| *choice == longest).map_or("24h", |(word, _, _)| word)
}

fn connect_word(access: ConnectAccess) -> &'static str {
    CONNECT_CHOICES.iter().find(|(_, choice, _)| *choice == access).map_or("everything", |(word, _, _)| word)
}

pub async fn settings(paths: &Paths, key: Option<String>, value: Option<String>) -> Result<()> {
    let (client, mut notifications) = crate::reach::connect(paths).await?;
    let mut settings = client.settings().await?;
    let Some(key) = key else {
        for (name, about) in SWITCHES {
            let on = switch(&mut settings, name).is_some_and(|on| *on);
            println!("{name:<20} {:<4} {about}", on_off(on));
        }
        println!(
            "{CONNECT:<20} {:<10} What your other devices may do here through Octet Connect",
            connect_word(settings.connect)
        );
        println!(
            "{LONGEST_WAIT:<20} {:<10} The longest Octet waits for a usage limit to reset",
            longest_wait_word(settings.longest_wait)
        );
        let projects = match &settings.projects_dir {
            Some(dir) => dir.display().to_string(),
            None => "projects, in the home folder".to_string(),
        };
        println!("{PROJECTS_DIR:<20} {projects}   (where cloned projects go)");
        for (folder, command) in &settings.trusted_setup {
            println!("{ALLOW_SETUP:<20} {}   runs `{command}` in each new copy", folder.display());
        }
        println!("\nChange a switch with: octet settings <name> on|off");
        println!("Change what Connect may do here with: octet settings connect everything|look|copy");
        println!("Change how long Octet waits for a limit with: octet settings {LONGEST_WAIT} 6h|24h|none");
        println!("Change where cloned projects go with: octet settings {PROJECTS_DIR} <folder>|default");
        println!(
            "Let a project's set-up command run in new copies with: octet settings {ALLOW_SETUP} <folder> \
             (take it back with: octet settings {FORBID_SETUP} <folder>)"
        );
        return Ok(());
    };
    match key.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        PROJECTS_DIR => return projects_dir(&client, settings, value).await,
        ALLOW_SETUP => return allow_setup(&client, settings, value).await,
        FORBID_SETUP => return forbid_setup(&client, settings, value).await,
        COMPUTER_USE_MODE => {
            let Some(value) = value else {
                println!("{}", crate::computer::mode_name(settings.computer_use_mode));
                return Ok(());
            };
            let mode = crate::computer::parse_mode(&value)?;
            settings.computer_use_mode = mode;
            client.set_settings(settings).await?;
            println!("{COMPUTER_USE_MODE} is now {}.", crate::computer::mode_summary(mode));
            return Ok(());
        }
        _ => {}
    }
    if key.trim().eq_ignore_ascii_case(LONGEST_WAIT) || key.trim().eq_ignore_ascii_case("longest_wait") {
        let Some(value) = value else {
            println!("{}", longest_wait_word(settings.longest_wait));
            return Ok(());
        };
        let wanted = match value.trim().to_ascii_lowercase().as_str() {
            "6" | "6h" | "6 hours" | "six_hours" => "6h",
            "24" | "24h" | "24 hours" | "1d" | "one_day" => "24h",
            "none" | "no_limit" | "no-limit" | "forever" => "none",
            _ => bail!("`{}` is not one of: 6h, 24h, none.", value.trim()),
        };
        let Some((word, longest, means)) = LONGEST_WAIT_CHOICES.iter().find(|(word, _, _)| *word == wanted)
        else {
            bail!("`{}` is not one of: 6h, 24h, none.", value.trim());
        };
        settings.longest_wait = *longest;
        client.set_settings(settings).await?;
        println!("{LONGEST_WAIT} is now {word}. {means}");
        return Ok(());
    }
    if key.trim().eq_ignore_ascii_case(CONNECT) {
        let Some(value) = value else {
            println!("{}", connect_word(settings.connect));
            return Ok(());
        };
        let wanted = value.trim().to_ascii_lowercase();
        let Some((word, access, means)) = CONNECT_CHOICES.iter().find(|(word, _, _)| *word == wanted) else {
            bail!("`{}` is not one of: everything, look, copy.", value.trim());
        };
        settings.connect = *access;
        client.set_settings(settings).await?;
        println!("{CONNECT} is now {word}. {means}");
        return Ok(());
    }
    // Not a switch: the text of the working rules themselves.
    if key.trim().eq_ignore_ascii_case("rules") && value.is_none() {
        println!("{}", client.house_rules().await?);
        return Ok(());
    }
    let names: Vec<&str> = SWITCHES
        .iter()
        .map(|(name, _)| *name)
        .chain([
            "computer-use-remote",
            COMPUTER_USE_MODE,
            CONNECT,
            LONGEST_WAIT,
            PROJECTS_DIR,
            ALLOW_SETUP,
            FORBID_SETUP,
        ])
        .collect();
    let Some(current) = switch(&mut settings, &key) else {
        bail!("There is no setting called `{key}`. Available: {}", names.join(", "));
    };
    let Some(value) = value else {
        println!("{}", on_off(*current));
        return Ok(());
    };
    *current = match value.trim().to_ascii_lowercase().as_str() {
        "on" | "yes" | "true" | "1" => true,
        "off" | "no" | "false" | "0" => false,
        other => bail!("`{other}` is neither on nor off."),
    };
    let on = *current;
    let name = key.trim().to_ascii_lowercase().replace('_', "-");
    client.set_settings(settings).await?;
    println!("{name} is now {}.", on_off(on));
    if name == "stay-on" && on {
        println!("{}", stay_on_means());
    }
    if name == "claude-keeps-memory" && on {
        println!("{KEEPS_MEMORY_CHECK}");
    }
    if name == "codex-shared" && !on {
        println!("{CODEX_SHARED_OFF}");
    }
    // What the system would not do for a switch is said before the answer.
    while let Ok(note) = notifications.try_recv() {
        if let Notification::Alert { thread: None, text, .. } = note {
            println!("{text}");
        }
    }
    Ok(())
}

// ───────────────────────── projects ─────────────────────────

/// Default Computer Use isolation mode on this computer.
pub const COMPUTER_USE_MODE: &str = "computer-use-mode";
/// Where cloned projects go.
pub const PROJECTS_DIR: &str = "projects-dir";
/// Let a project's set-up command run in its new copies, and take that back.
pub const ALLOW_SETUP: &str = "allow-setup";
pub const FORBID_SETUP: &str = "forbid-setup";

/// The folder a command was given: a whole path, or (on this computer
/// only) one from the folder the command runs in. Left out: that folder.
fn folder_arg(value: Option<String>) -> Result<PathBuf> {
    let elsewhere = crate::reach::machine();
    let given = value.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
    let Some(given) = given else {
        if let Some(name) = elsewhere {
            bail!("Say which folder on {name}, as its whole path.");
        }
        return Ok(std::env::current_dir()?);
    };
    let path = PathBuf::from(&given);
    if path.is_absolute() {
        return Ok(path);
    }
    match elsewhere {
        Some(name) => bail!("`{given}` is not the whole path of a folder on {name}."),
        None => Ok(std::env::current_dir()?.join(path)),
    }
}

/// Folders are the same however their path was written.
fn same_folder(one: &Path, other: &Path) -> bool {
    let key = |folder: &Path| {
        let parts: Vec<String> = folder
            .components()
            .filter(|part| !matches!(part, std::path::Component::CurDir))
            .map(|part| part.as_os_str().to_string_lossy().replace('\\', "/"))
            .collect();
        let key = parts.join("/");
        if cfg!(windows) {
            key.to_lowercase()
        } else {
            key
        }
    };
    key(one) == key(other)
}

async fn projects_dir(client: &Client, mut settings: Settings, value: Option<String>) -> Result<()> {
    let Some(value) = value else {
        match &settings.projects_dir {
            Some(dir) => println!("{}", dir.display()),
            None => println!("projects, in the home folder (the default)"),
        }
        return Ok(());
    };
    if value.trim().eq_ignore_ascii_case("default") {
        settings.projects_dir = None;
        client.set_settings(settings).await?;
        println!("Cloned projects go into `projects` in the home folder again.");
        return Ok(());
    }
    let dir = folder_arg(Some(value))?;
    settings.projects_dir = Some(dir.clone());
    client.set_settings(settings).await?;
    println!("Cloned projects now go into {}.", dir.display());
    Ok(())
}

async fn allow_setup(client: &Client, mut settings: Settings, value: Option<String>) -> Result<()> {
    let folder = folder_arg(value)?;
    let origin = client.project_origin(&folder).await?;
    let Some(root) = origin.root else {
        bail!("{} is not in a git project, so it has no set-up command.", folder.display());
    };
    let Some(command) = origin.setup else {
        bail!(
            "This project has no set-up command: its last commit has no `setup` in .octet/copy.json \
             (for example {{\"setup\": \"npm ci\"}})."
        );
    };
    println!("The set-up command of {}:\n  {command}", root.display());
    settings.trusted_setup.retain(|known, _| !same_folder(known, &root));
    settings.trusted_setup.insert(root, command);
    client.set_settings(settings).await?;
    println!(
        "Allowed on this computer. It now runs in each new copy of this project that a thread gets, before \
         the AI starts. When the command changes, it has to be allowed again."
    );
    Ok(())
}

async fn forbid_setup(client: &Client, mut settings: Settings, value: Option<String>) -> Result<()> {
    let folder = folder_arg(value)?;
    // The project's top folder, as it was allowed; else the folder itself.
    let root = client.project_origin(&folder).await.ok().and_then(|origin| origin.root).unwrap_or(folder);
    let before = settings.trusted_setup.len();
    settings.trusted_setup.retain(|known, _| !same_folder(known, &root));
    if settings.trusted_setup.len() == before {
        println!("No set-up command was allowed for {}.", root.display());
        return Ok(());
    }
    client.set_settings(settings).await?;
    println!("The set-up command of {} no longer runs in new copies.", root.display());
    Ok(())
}

// ───────────────────────── agents ─────────────────────────

#[derive(Subcommand)]
pub enum AgentAction {
    /// Show the agents the AI can hand jobs to.
    List,
    /// Choose the model an agent runs on. Use `default` to undo that.
    Model {
        agent: String,
        /// A model ("gemini flash high"), a profile ("profile/coder"), or `default`.
        #[arg(required = true)]
        model: Vec<String>,
    },
}

pub async fn agents(paths: &Paths, project_dir: &Path, action: Option<AgentAction>) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    let agents = client.agents(Some(project_dir)).await?;
    match action.unwrap_or(AgentAction::List) {
        AgentAction::List => {
            for agent in &agents {
                let model = match (&agent.model_setting, &agent.model) {
                    (Some(setting), _) => format!("{setting} (your setting)"),
                    (None, Some(model)) => format!("{model} (from its file)"),
                    (None, None) => "same as the thread".to_string(),
                };
                println!(
                    "{:<18} {:<10} {:<9} {:<32} {}",
                    agent.name,
                    if agent.read_only { "read-only" } else { "can edit" },
                    agent.source,
                    model,
                    agent.description,
                );
            }
            println!(
                "\nThe AI hands an agent a job when it judges that right, or when you ask, e.g. \"have the \
                 code-reviewer look at this\"."
            );
            println!("Choose an agent's model with: octet agents model <agent> <model>");
        }
        AgentAction::Model { agent, model } => {
            println!("{}", set_agent_model(&client, &agents, &agent, &model.join(" ")).await?);
        }
    }
    Ok(())
}

/// Choose the model `agent` runs on (`default` undoes that). Answers with
/// what to tell the user.
pub async fn set_agent_model(
    client: &Client,
    agents: &[AgentInfo],
    agent: &str,
    model: &str,
) -> Result<String> {
    let wanted = agent.trim();
    let found = agents.iter().find(|known| known.name.eq_ignore_ascii_case(wanted)).ok_or_else(|| {
        let names: Vec<&str> = agents.iter().map(|agent| agent.name.as_str()).collect();
        anyhow!("There is no agent called `{wanted}`. Available: {}", names.join(", "))
    })?;
    let text = model.trim().to_string();
    let mut settings = client.settings().await?;
    settings.agent_models.retain(|name, _| !name.eq_ignore_ascii_case(&found.name));
    if matches!(text.to_ascii_lowercase().as_str(), "default" | "thread" | "same" | "inherit" | "none") {
        client.set_settings(settings).await?;
        return Ok(format!("{} follows its own file again, or else the thread that starts it.", found.name));
    }
    // Refuse a model that cannot be found now rather than when the agent is
    // first used.
    resolve_choice(&client.catalog(false).await?, &client.profiles().await?, &text)?;
    settings.agent_models.insert(found.name.clone(), text.clone());
    client.set_settings(settings).await?;
    Ok(format!("{} now runs on {text}.", found.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_switch_exists() {
        let mut settings = Settings::default();
        for (name, _) in SWITCHES {
            assert!(switch(&mut settings, name).is_some(), "{name}");
            assert!(switch(&mut settings, &name.replace('-', "_").to_uppercase()).is_some(), "{name}");
        }
        assert!(switch(&mut settings, "nonsense").is_none());
    }

    #[test]
    fn every_longest_wait_has_a_word() {
        for (word, longest, _) in LONGEST_WAIT_CHOICES {
            assert_eq!(longest_wait_word(longest), word);
        }
        assert_eq!(longest_wait_word(LongestWait::default()), "24h");
    }

    #[test]
    fn a_line_of_models_is_split_into_rows() {
        assert_eq!(split_rows("opus high; codex ;"), ["opus high", "codex"]);
        assert_eq!(split_rows(r#""opus high" "codex sol""#), ["opus high", "codex sol"]);
        assert_eq!(split_rows("sonnet"), ["sonnet"]);
        assert!(split_rows("  ").is_empty());
    }
}
