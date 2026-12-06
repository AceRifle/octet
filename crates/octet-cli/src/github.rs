//! `octet github …` (the GitHub accounts git and `gh` act as) and
//! `octet project repository …` (a project's repository on GitHub and the
//! account that acts on it).
//!
//! A pasted token goes from here straight into this computer's key store,
//! and the engine is told only the account's id: it never travels in a
//! request, an argument or a log.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_accounts::secrets;
use octet_core::paths::Paths;
use octet_core::proto::{GithubAccount, GithubAccountKind, ProjectInfo, GITHUB_COM};
use octet_engine::Client;

use crate::common::short_id;
use crate::reach;

#[derive(Subcommand)]
pub enum GithubAction {
    /// The GitHub accounts, with whether each can be used now.
    List,
    /// Add an account: paste a token for it (it is asked for and not shown,
    /// or read as one line from the input), or use one of the logins the
    /// gh program has with --gh.
    Add {
        /// A name for it, e.g. "work". For --gh, the login when left out.
        #[arg(long)]
        label: Option<String>,
        /// Which GitHub: github.com, or your company's own.
        #[arg(long, default_value = GITHUB_COM)]
        host: String,
        /// Use this login of the gh program instead of a token. Octet asks gh
        /// for its token each time and never changes gh's logins.
        #[arg(long, value_name = "LOGIN")]
        gh: Option<String>,
    },
    /// Remove an account (by its name or id). Projects that used it act as
    /// your own setup again.
    Remove { account: String },
}

#[derive(Subcommand)]
pub enum ProjectAction {
    /// Show or set a project's repository on GitHub and the account that
    /// pushes, fetches and opens pull requests for it.
    Repository {
        /// The project's folder.
        folder: PathBuf,
        /// Its repository, as owner/name. A folder with no remote gets one
        /// (origin); one with remotes must point at it already.
        repository: Option<String>,
        /// The GitHub account (its name or id) to act as.
        #[arg(long, conflicts_with = "none")]
        account: Option<String>,
        /// Act as no GitHub account: your own git and gh setup.
        #[arg(long)]
        none: bool,
    },
}

/// Whether `octet github …` does something on the computer it is typed at:
/// adding a token stores it in this computer's key store.
pub fn here_only(action: &GithubAction) -> Option<&'static str> {
    match action {
        GithubAction::Add { gh: None, .. } => Some("github add"),
        GithubAction::Add { gh: Some(_), .. } | GithubAction::List | GithubAction::Remove { .. } => None,
    }
}

pub async fn run(paths: &Paths, action: GithubAction) -> Result<()> {
    match action {
        GithubAction::List => {
            let (client, _) = reach::connect(paths).await?;
            let accounts = client.github_accounts().await?;
            print!("{}", listed(&accounts));
            Ok(())
        }
        GithubAction::Add { label, host, gh: Some(login) } => {
            let (client, _) = reach::connect(paths).await?;
            let login = login.trim().to_string();
            let label = label.map(|label| label.trim().to_string()).filter(|label| !label.is_empty());
            let label = label.unwrap_or_else(|| login.clone());
            let id = octet_core::new_id();
            let added =
                client.github_account_add(&id, &label, host.trim(), &login, GithubAccountKind::Gh).await?;
            println!("{}", added_line(&added));
            Ok(())
        }
        GithubAction::Add { label, host, gh: None } => add_token(paths, label, host).await,
        GithubAction::Remove { account } => {
            let (client, _) = reach::connect(paths).await?;
            let accounts = client.github_accounts().await?;
            let found = find(&accounts, &account)?.clone();
            client.github_account_remove(&found.id).await?;
            println!("Removed the GitHub account \"{}\".", found.label);
            Ok(())
        }
    }
}

/// Add an account by its token: kept in this computer's key store under
/// the id the account is about to get, then the engine checks it with
/// GitHub and keeps the account. Refused, the token is removed again.
async fn add_token(paths: &Paths, label: Option<String>, host: String) -> Result<()> {
    let label = label.map(|label| label.trim().to_string()).filter(|label| !label.is_empty());
    let Some(label) = label else {
        bail!("Give the account a name with --label, e.g. octet github add --label work");
    };
    let token = tokio::task::spawn_blocking(move || -> Result<String> {
        if std::io::stdin().is_terminal() {
            Ok(rpassword::prompt_password("Paste the GitHub token (it is not shown) and press Enter: ")?)
        } else {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            Ok(line)
        }
    })
    .await??;
    let token = token.trim().to_string();
    if token.is_empty() {
        bail!("No token was given, so no account was added.");
    }
    let (client, _) = octet_engine::connect(paths).await?;
    let id = octet_core::new_id();
    let (store_paths, store_id) = (paths.clone(), id.clone());
    tokio::task::spawn_blocking(move || secrets::set_github_token(&store_paths, &store_id, &token))
        .await?
        .map_err(|err| anyhow!("The token could not be stored on this computer: {err:#}"))?;
    let added = client.github_account_add(&id, &label, host.trim(), "", GithubAccountKind::Token).await;
    match added {
        Ok(added) => {
            println!("{}", added_line(&added));
            Ok(())
        }
        Err(err) => {
            let _ = secrets::clear_github_token(paths, &id);
            Err(err)
        }
    }
}

pub async fn project(paths: &Paths, action: ProjectAction) -> Result<()> {
    let ProjectAction::Repository { folder, repository, account, none } = action;
    let folder = whole(&folder)?;
    let (client, _) = reach::connect(paths).await?;
    let accounts = client.github_accounts().await?;
    if repository.is_none() && account.is_none() && !none {
        let Some(project) = current(&client, &folder).await? else {
            bail!(
                "{} is not one of Octet's projects yet. Name its repository with: octet project repository {} \
                 <owner/name>",
                folder.display(),
                folder.display()
            );
        };
        println!("{}", said(&project, &accounts));
        return Ok(());
    }
    let account = match (&account, none) {
        (Some(wanted), _) => Some(find(&accounts, wanted)?),
        (None, true) => None,
        // Only a repository: the account it has stays.
        (None, false) => current(&client, &folder).await?.and_then(|project| {
            project.github_account.and_then(|id| accounts.iter().find(|account| account.id == id))
        }),
    };
    // Only an account: the repository it has stays.
    let (repository, host) = match repository {
        Some(repository) => (Some(repository), account.map(|account| account.host.clone())),
        None => match current(&client, &folder).await?.and_then(|project| project.repository) {
            Some(had) => (Some(format!("{}/{}", had.owner, had.name)), Some(had.host)),
            None => (None, account.map(|account| account.host.clone())),
        },
    };
    let projects = client
        .project_repository_set(
            &folder,
            repository.as_deref(),
            host.as_deref(),
            account.map(|account| account.id.as_str()),
        )
        .await?;
    let Some(project) = projects.iter().find(|project| same_folder(&project.dir, &folder)) else {
        bail!("Octet kept that, but its list of projects does not show {}.", folder.display());
    };
    println!("{}", said(project, &accounts));
    Ok(())
}

/// What Octet shows of the project in `folder` now, if it is one.
async fn current(client: &Client, folder: &Path) -> Result<Option<ProjectInfo>> {
    let projects = client.project_list().await?;
    Ok(projects.into_iter().find(|project| same_folder(&project.dir, folder)))
}

/// A folder as the engine is to be told it: whole. With `--on` it is a
/// folder of that computer, passed on as it was typed.
fn whole(folder: &Path) -> Result<PathBuf> {
    if reach::machine().is_some() || folder.is_absolute() {
        return Ok(folder.to_path_buf());
    }
    Ok(std::path::absolute(folder)?)
}

fn same_folder(one: &Path, other: &Path) -> bool {
    let tidy = |path: &Path| {
        let text = path.to_string_lossy().replace('\\', "/");
        let text = text.trim_end_matches('/').to_string();
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    tidy(one) == tidy(other)
}

/// The account named `wanted` (its name, its id or the end of it).
fn find<'a>(accounts: &'a [GithubAccount], wanted: &str) -> Result<&'a GithubAccount> {
    let wanted = wanted.trim();
    let matches: Vec<&GithubAccount> = accounts
        .iter()
        .filter(|account| {
            account.id == wanted
                || (wanted.len() >= 4 && account.id.ends_with(wanted))
                || account.label.eq_ignore_ascii_case(wanted)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("No GitHub account matches `{wanted}`. See them with: octet github list"),
        _ => bail!("More than one GitHub account matches `{wanted}`. Use its id (see octet github list)."),
    }
}

fn kind(account: &GithubAccount) -> &'static str {
    match account.kind {
        GithubAccountKind::Gh => "gh login",
        GithubAccountKind::Token => "token",
    }
}

fn listed(accounts: &[GithubAccount]) -> String {
    if accounts.is_empty() {
        return "No GitHub accounts yet. Add one with: octet github add --label <name>\n".to_string();
    }
    let mut text = String::new();
    for account in accounts {
        let usable = if account.usable { "" } else { "  (cannot be used now)" };
        text.push_str(&format!(
            "{}  {} on {}  {}  {}{usable}\n",
            account.label,
            account.login,
            account.host,
            kind(account),
            short_id(&account.id)
        ));
    }
    text
}

fn added_line(account: &GithubAccount) -> String {
    format!(
        "Added the GitHub account \"{}\" ({} on {}, {}).",
        account.label,
        account.login,
        account.host,
        kind(account)
    )
}

/// One line on a project's repository and account.
fn said(project: &ProjectInfo, accounts: &[GithubAccount]) -> String {
    let folder = project.dir.display();
    let repository = match &project.repository {
        Some(repository) => {
            let ssh = if project.over_ssh { ", over SSH" } else { "" };
            format!("is {}/{} on {}{ssh}", repository.owner, repository.name, repository.host)
        }
        None => "points at no repository on GitHub".to_string(),
    };
    let account = match &project.github_account {
        Some(id) => match accounts.iter().find(|account| &account.id == id) {
            Some(account) => format!("acts as the GitHub account \"{}\"", account.label),
            None => "acts as a GitHub account that is gone".to_string(),
        },
        None => "acts as your own git and gh setup".to_string(),
    };
    format!("{folder} {repository} and {account}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str, label: &str, kind: GithubAccountKind, usable: bool) -> GithubAccount {
        GithubAccount {
            id: id.to_string(),
            label: label.to_string(),
            host: GITHUB_COM.to_string(),
            login: "octo".to_string(),
            kind,
            usable,
        }
    }

    #[test]
    fn accounts_are_found_by_name_or_id_and_listed_with_whether_they_work() {
        let accounts = [
            account("0123456789abcdef", "Work", GithubAccountKind::Token, true),
            account("fedcba9876543210", "home", GithubAccountKind::Gh, false),
        ];
        assert_eq!(find(&accounts, "work").unwrap().id, "0123456789abcdef");
        assert_eq!(find(&accounts, "76543210").unwrap().label, "home");
        assert!(find(&accounts, "nobody").is_err());
        let text = listed(&accounts);
        assert!(text.contains("Work  octo on github.com  token  89abcdef\n"), "{text}");
        assert!(
            text.contains("home  octo on github.com  gh login  76543210  (cannot be used now)\n"),
            "{text}"
        );
        assert!(listed(&[]).starts_with("No GitHub accounts yet."));
    }

    #[test]
    fn a_project_is_said_in_one_line() {
        let accounts = [account("a1", "work", GithubAccountKind::Token, true)];
        let project = ProjectInfo {
            dir: PathBuf::from("/p"),
            repository: Some(octet_core::proto::GithubRepository {
                host: GITHUB_COM.to_string(),
                owner: "me".to_string(),
                name: "app".to_string(),
            }),
            github_account: Some("a1".to_string()),
            ..ProjectInfo::default()
        };
        assert_eq!(
            said(&project, &accounts),
            "/p is me/app on github.com and acts as the GitHub account \"work\"."
        );
        let bare = ProjectInfo { dir: PathBuf::from("/q"), ..ProjectInfo::default() };
        assert_eq!(
            said(&bare, &accounts),
            "/q points at no repository on GitHub and acts as your own git and gh setup."
        );
    }

    #[test]
    fn only_adding_a_token_is_tied_to_this_computer() {
        let token = GithubAction::Add { label: None, host: GITHUB_COM.to_string(), gh: None };
        let gh = GithubAction::Add { label: None, host: GITHUB_COM.to_string(), gh: Some("me".to_string()) };
        assert_eq!(here_only(&token), Some("github add"));
        assert_eq!(here_only(&gh), None);
        assert_eq!(here_only(&GithubAction::List), None);
    }
}
