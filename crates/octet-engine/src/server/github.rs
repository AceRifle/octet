//! GitHub accounts, a project's repository and account, and git and `gh`
//! run as that account (capability `github_accounts`; `Request::GithubAccounts`,
//! `GithubLogins`, `GithubAccountAdd`, `GithubAccountRemove`,
//! `GithubRepositories`, `ProjectRepositorySet`, `ProjectRepositoryCreate`,
//! `ProjectPull`, `Notification::GithubAccounts`).
//!
//! An account is a login of the person's own `gh` (its token asked from
//! `gh` each time it is used, never kept) or a token the person pasted
//! (kept in the key store under the account's id, written there by the
//! window or the terminal command itself: no token ever goes through the
//! protocol). The list is the setting `github_accounts`, with no token in
//! it. **Octet never changes `gh`'s state** and never writes a token
//! anywhere but the key store.
//!
//! A project runs as its account (`ProjectInfo::github_account`): a
//! thread's push and pull request, the look for a thread's pull request, the
//! project's push, every fetch, and a clone made as an account. The token is
//! read off the loop just before the one child that needs it starts, and
//! only when a remote of the project is reached over https on the
//! account's host (`RunAs::token_for`); a remote reached over SSH is left
//! to the person's own SSH. A project without an account runs exactly as
//! before.

use octet_accounts::secrets;
use octet_core::proto::{GithubAccount, GithubAccountKind, GithubRepository, GITHUB_COM};
use octet_workspace::github::{self as hub, AsAccount};
use octet_workspace::{self as git, together};

use super::project_merge::DETACHED;
use super::project_pages::key;
use super::shared_secrets::GithubFacts;
use super::workspace::NOT_GIT;
use super::*;

/// Where the accounts are kept (never a token).
const SETTING: &str = "github_accounts";
/// The longest an account's name may be, in characters.
const LABEL_MAX: usize = 80;
/// The longest an account's id may be.
const ID_MAX: usize = 100;
/// How long a fetch may take.
const FETCH_LIMIT: Duration = Duration::from_secs(10);
/// A project's remote is fetched again for its work only after this long
/// (Cloudroom's rule, `base-refresh.ts`). A debug build reads
/// `OCTET_FETCH_EVERY_SECS`.
const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);

const NO_SUCH: &str = "There is no such GitHub account.";
const NO_LABEL: &str = "A GitHub account needs a name.";
const NO_ID: &str = "A GitHub account needs an id.";
const NO_LOGIN: &str = "Say which of gh's logins to add.";
const NO_TOKEN_KEPT: &str =
    "The token of this account is not in this computer's key store. Add the account again with its token.";
pub(super) const NOT_GIT_YET: &str = "This folder is not a git repository yet.";
const NOT_ON_GITHUB: &str =
    "This folder already has a remote that points at no repository on GitHub. Change the remote yourself first.";
const HAS_REMOTE: &str =
    "This folder already has a remote, so no new repository was made. Choose the repository it points at instead.";

/// A GitHub account as it is kept: no token, ever.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Kept {
    id: String,
    label: String,
    #[serde(default = "github_com")]
    host: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    kind: GithubAccountKind,
}

fn github_com() -> String {
    GITHUB_COM.to_string()
}

impl Kept {
    fn shown(&self, usable: bool) -> GithubAccount {
        GithubAccount {
            id: self.id.clone(),
            label: self.label.clone(),
            host: self.host.clone(),
            login: self.login.clone(),
            kind: self.kind,
            usable,
        }
    }
}

/// What the engine keeps for this.
#[derive(Default)]
pub(super) struct Github {
    accounts: Vec<Kept>,
    /// The connections that asked for the accounts: only they are told.
    asked: HashSet<u64>,
    /// When each project (as compared) was last fetched for its work, and
    /// whether that fetch went through. In memory only.
    fetched: HashMap<String, (Instant, bool)>,
}

impl Github {
    pub(super) fn load(store: &Store) -> Github {
        Github { accounts: store.setting(SETTING).unwrap_or_default(), ..Default::default() }
    }
}

/// An account a child is to run as, without its token: the token is asked
/// for off the loop, just before the child starts, and handed to it alone.
#[derive(Clone)]
pub(super) struct RunAs {
    pub(super) id: String,
    label: String,
    pub(super) host: String,
    login: String,
    kind: GithubAccountKind,
    paths: Paths,
}

impl RunAs {
    /// The account's token, asked for now (from `gh`, or the key store).
    pub(super) fn as_account(&self) -> Result<AsAccount> {
        let token = match self.kind {
            GithubAccountKind::Token => secrets::github_token(&self.paths, &self.id).ok_or_else(|| {
                anyhow!("The token of the GitHub account {} is not in this computer's key store.", self.label)
            })?,
            GithubAccountKind::Gh => hub::gh_token(&self.host, &self.login)
                .map_err(|err| anyhow!("The GitHub account {} cannot be used now: {err:#}", self.label))?,
        };
        Ok(AsAccount::new(&self.label, &self.host, &token))
    }

    /// The token for a child acting on the repository `dir` is in, through
    /// the remote `remote` (any remote, when none is named): only when that
    /// remote is reached over https on the account's host. `None`: the
    /// person's own setup is used (an SSH remote, another host).
    pub(super) fn for_dir(&self, dir: &Path, remote: Option<&str>) -> Result<Option<AsAccount>> {
        let reached = hub::remotes(dir)
            .iter()
            .filter(|found| remote.is_none_or(|remote| found.name == remote))
            .any(|found| hub::is_on(&found.url, &self.host));
        if !reached {
            return Ok(None);
        }
        self.as_account().map(Some)
    }

    /// As [`Self::for_dir`], for an address (a clone's).
    pub(super) fn for_address(&self, address: &str) -> Result<Option<AsAccount>> {
        if !hub::is_on(address, &self.host) {
            return Ok(None);
        }
        self.as_account().map(Some)
    }
}

/// The token for a child acting on `dir` as `run_as`, if any (see
/// [`RunAs::for_dir`]). Off the loop.
pub(super) fn token_for(
    run_as: Option<&RunAs>,
    dir: &Path,
    remote: Option<&str>,
) -> Result<Option<AsAccount>> {
    match run_as {
        Some(run_as) => run_as.for_dir(dir, remote),
        None => Ok(None),
    }
}

/// Each account as shown, with whether it can be used now: a `gh` login
/// `gh` still has, a token the key store still has. Off the loop.
fn shown(paths: &Paths, kept: &[Kept]) -> Vec<GithubAccount> {
    let logins = kept.iter().any(|account| account.kind == GithubAccountKind::Gh).then(hub::gh_logins);
    kept.iter()
        .map(|account| {
            let usable = match account.kind {
                GithubAccountKind::Token => secrets::github_token(paths, &account.id).is_some(),
                GithubAccountKind::Gh => logins.iter().flatten().any(|login| {
                    login.host.eq_ignore_ascii_case(&account.host)
                        && login.login.eq_ignore_ascii_case(&account.login)
                }),
            };
            account.shown(usable)
        })
        .collect()
}

/// A name the person gave an account, trimmed and checked.
fn tidy_label(label: &str) -> Result<String> {
    let label = label.trim();
    if label.is_empty() {
        bail!(NO_LABEL);
    }
    if label.chars().count() > LABEL_MAX {
        bail!("A GitHub account's name can be at most {LABEL_MAX} characters.");
    }
    Ok(label.to_string())
}

fn commits(count: u32) -> String {
    if count == 1 {
        "1 commit".to_string()
    } else {
        format!("{count} commits")
    }
}

/// Parse the lowercased GitHub owner/org name from an HTTPS or SSH git remote
/// URL (for example `https://github.com/Acme/repo.git`, `git@github.com:Acme/repo.git`,
/// or `ssh://git@github.com/Acme/repo`).
pub(super) fn owner_from_remote(remote_url: &str) -> Option<String> {
    let trimmed = remote_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = if let Some((_, rest)) = trimmed.split_once("://") {
        let (_, path) = rest.split_once('/')?;
        path
    } else if let Some((host, path)) = trimmed.split_once(':') {
        if host.is_empty() || host.contains('/') {
            return None;
        }
        path
    } else {
        return None;
    };
    let mut parts = path.trim_start_matches('/').split('/');
    let owner = parts.next()?.trim();
    let repo_raw = parts.next()?.trim();
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(owner.to_ascii_lowercase())
}

/// How often a project's remote is fetched for its work.
fn fetch_every() -> Duration {
    super::pull_requests::seconds("OCTET_FETCH_EVERY_SECS", FETCH_EVERY)
}

impl Engine {
    fn github_kept(&self, id: &str) -> Result<&Kept> {
        self.github.accounts.iter().find(|account| account.id == id).ok_or_else(|| anyhow!(NO_SUCH))
    }

    fn run_as_kept(&self, kept: &Kept) -> RunAs {
        RunAs {
            id: kept.id.clone(),
            label: kept.label.clone(),
            host: kept.host.clone(),
            login: kept.login.clone(),
            kind: kept.kind,
            paths: self.paths.clone(),
        }
    }

    /// The account the project in `project_dir` runs as, if it has one
    /// (and it is still there). Falls back to `Settings::github_owner_rules`
    /// when no explicit per-project account is set.
    pub(super) fn run_as(&self, project_dir: &Path) -> Option<RunAs> {
        let project_key = key(project_dir);
        if let Some(id) = self.projects.github_account_of(&project_key) {
            return self.github_kept(&id).ok().map(|kept| self.run_as_kept(kept));
        }
        if self.settings.github_owner_rules.is_empty() {
            return None;
        }
        let owner =
            self.projects.repository_of(&project_key).map(|repo| repo.owner.to_ascii_lowercase()).or_else(
                || {
                    let remotes = hub::remotes(project_dir);
                    remotes
                        .iter()
                        .find(|remote| remote.name == "origin")
                        .or_else(|| remotes.first())
                        .and_then(|remote| owner_from_remote(&remote.url))
                },
            )?;
        let account_id = self.settings.github_owner_rules.get(&owner)?;
        self.github_kept(account_id).ok().map(|kept| self.run_as_kept(kept))
    }

    /// The account the clone or listing names, by id.
    pub(super) fn run_as_id(&self, id: &str) -> Result<RunAs> {
        self.github_kept(id).map(|kept| self.run_as_kept(kept))
    }

    /// What the shared set has of an account with this id: `None`, there is
    /// none; `Some(None)`, it is one of `gh`'s (never shared); otherwise its
    /// shared facts.
    pub(super) fn github_record(&self, id: &str) -> Option<Option<GithubFacts>> {
        let kept = self.github.accounts.iter().find(|account| account.id == id)?;
        Some((kept.kind == GithubAccountKind::Token).then(|| GithubFacts {
            id: kept.id.clone(),
            label: kept.label.clone(),
            host: kept.host.clone(),
            login: kept.login.clone(),
        }))
    }

    /// The accounts whose token Octet keeps, as shared.
    pub(super) fn github_kept_tokens(&self) -> Vec<GithubFacts> {
        self.github.accounts.iter().filter_map(|kept| self.github_record(&kept.id).flatten()).collect()
    }

    fn keep_github(&mut self, before: Vec<Kept>) -> Result<()> {
        if let Err(err) = self.store.set_setting(SETTING, &self.github.accounts) {
            self.github.accounts = before;
            bail!("Octet could not keep that: {err:#}");
        }
        Ok(())
    }

    /// The accounts changed: the windows that asked are told (whether each
    /// can be used is looked at off the loop), and so is the link.
    fn github_changed(&mut self) {
        self.shared_changed();
        let (paths, kept) = (self.paths.clone(), self.github.accounts.clone());
        self.off_loop(
            move || Ok(shown(&paths, &kept)),
            |engine, listed| {
                let Ok(listed) = listed else { return };
                let uis = &engine.uis;
                engine.github.asked.retain(|conn| uis.contains_key(conn));
                let frame = EngineFrame::Notify(Notification::GithubAccounts(listed));
                for conn in &engine.github.asked {
                    if let Some(ui) = engine.uis.get(conn) {
                        push(&ui.tx, &frame);
                    }
                }
            },
        );
    }

    /// `Request::GithubAccounts`.
    pub(super) fn github_accounts(&mut self, reply: Reply) -> Result<Option<Response>> {
        self.github.asked.insert(reply.conn);
        let (paths, kept) = (self.paths.clone(), self.github.accounts.clone());
        self.later(reply, move || Ok(shown(&paths, &kept)), |_, listed| listed.map(Response::GithubAccounts));
        Ok(None)
    }

    /// `Request::GithubLogins`.
    pub(super) fn github_logins(&mut self, reply: Reply) -> Result<Option<Response>> {
        self.later(reply, || Ok(hub::gh_logins()), |_, logins| logins.map(Response::GithubLogins));
        Ok(None)
    }

    /// `Request::GithubAccountAdd`: checked (a token with GitHub, a `gh`
    /// login with `gh`), then kept.
    pub(super) fn github_account_add(
        &mut self,
        reply: Reply,
        id: String,
        label: String,
        host: String,
        login: String,
        kind: GithubAccountKind,
    ) -> Result<Option<Response>> {
        let id = id.trim().to_string();
        if id.is_empty() || id.chars().count() > ID_MAX || id.chars().any(char::is_control) {
            bail!(NO_ID);
        }
        let label = tidy_label(&label)?;
        let host = hub::check_host(&host)?;
        if self.github.accounts.iter().any(|other| other.id != id && other.label.eq_ignore_ascii_case(&label))
        {
            bail!("There is already a GitHub account called {label}.");
        }
        let existed = self.github.accounts.iter().any(|other| other.id == id);
        match kind {
            GithubAccountKind::Token => {
                let paths = self.paths.clone();
                let read = id.clone();
                self.key_work(
                    move || secrets::github_token(&paths, &read),
                    move |engine, token| {
                        let Some(token) = token else {
                            engine.answer(reply, Err(anyhow!(NO_TOKEN_KEPT)));
                            return;
                        };
                        let asked_host = host.clone();
                        engine.off_loop(
                            move || hub::user(&asked_host, &token),
                            move |engine, login| match login {
                                Ok(login) => {
                                    let kept = Kept { id, label, host, login, kind };
                                    let answer = engine.github_keep(kept);
                                    engine.answer(reply, answer);
                                }
                                Err(err) => {
                                    // Nothing is kept: neither the account
                                    // nor (for a new one) its token.
                                    if !existed {
                                        let paths = engine.paths.clone();
                                        engine.key_work(
                                            move || {
                                                if let Err(err) = secrets::clear_github_token(&paths, &id) {
                                                    eprintln!(
                                                        "could not remove a refused GitHub token: {err:#}"
                                                    );
                                                }
                                            },
                                            move |engine, ()| engine.answer(reply, Err(err)),
                                        );
                                    } else {
                                        engine.answer(reply, Err(err));
                                    }
                                }
                            },
                        );
                    },
                );
            }
            GithubAccountKind::Gh => {
                let login = login.trim().to_string();
                if login.is_empty() || login.starts_with('-') || login.contains(char::is_whitespace) {
                    bail!(NO_LOGIN);
                }
                let asked_host = host.clone();
                self.off_loop(
                    move || Ok(hub::gh_logins()),
                    move |engine, logins| {
                        let has = logins.unwrap_or_default().iter().any(|found| {
                            found.host.eq_ignore_ascii_case(&asked_host)
                                && found.login.eq_ignore_ascii_case(&login)
                        });
                        let answer = if has {
                            engine.github_keep(Kept { id, label, host, login, kind })
                        } else {
                            Err(anyhow!(
                                "The gh program on this computer has no login {login} on {asked_host}."
                            ))
                        };
                        engine.answer(reply, answer);
                    },
                );
            }
        }
        Ok(None)
    }

    /// Keep an account (replacing the one of the same id).
    fn github_keep(&mut self, kept: Kept) -> Result<Response> {
        let before = self.github.accounts.clone();
        match self.github.accounts.iter_mut().find(|other| other.id == kept.id) {
            Some(other) => *other = kept.clone(),
            None => self.github.accounts.push(kept.clone()),
        }
        self.keep_github(before)?;
        eprintln!("[{}] a GitHub account was added ({:?})", Utc::now(), kept.kind);
        self.github_changed();
        Ok(Response::GithubAccount(kept.shown(true)))
    }

    /// An account that arrived from the person's other machines (its token
    /// is in the key store already).
    pub(super) fn github_take(&mut self, id: &str, label: &str, host: &str, login: &str) -> Result<()> {
        let label = tidy_label(label)?;
        // Its name is this computer's to tell apart: one taken here already
        // gets the id beside it.
        let label = if self
            .github
            .accounts
            .iter()
            .any(|other| other.id != id && other.label.eq_ignore_ascii_case(&label))
        {
            format!("{label} ({id})")
        } else {
            label
        };
        let kept = Kept {
            id: id.to_string(),
            label,
            host: host.to_string(),
            login: login.to_string(),
            kind: GithubAccountKind::Token,
        };
        self.github_keep(kept).map(|_| ())
    }

    /// Forget an account here, with the projects' mention of it. Its token
    /// is the caller's to clear (through `key_work`).
    pub(super) fn github_forget(&mut self, id: &str) -> Result<()> {
        let before = self.github.accounts.clone();
        self.github.accounts.retain(|account| account.id != id);
        if self.github.accounts.len() == before.len() {
            bail!(NO_SUCH);
        }
        self.keep_github(before)?;
        self.github_account_forgotten(id);
        self.github_changed();
        Ok(())
    }

    /// `Request::GithubAccountRemove`: the account goes at once; the answer
    /// comes once its token is gone from the key store too.
    pub(super) fn github_account_remove(&mut self, reply: Reply, id: &str) -> Result<Option<Response>> {
        let kind = self.github_kept(id)?.kind;
        self.github_forget(id)?;
        if kind != GithubAccountKind::Token {
            return Ok(Some(Response::Ok));
        }
        let (paths, id) = (self.paths.clone(), id.to_string());
        self.key_work(
            move || {
                if let Err(err) = secrets::clear_github_token(&paths, &id) {
                    eprintln!("could not remove the stored token of a GitHub account: {err:#}");
                }
            },
            move |engine, ()| engine.answer(reply, Ok(Response::Ok)),
        );
        Ok(None)
    }

    /// `Request::GithubRepositories`.
    pub(super) fn github_repositories(
        &mut self,
        reply: Reply,
        account: &str,
        search: Option<String>,
    ) -> Result<Option<Response>> {
        let run_as = self.run_as_id(account)?;
        self.later(
            reply,
            move || hub::repositories(&run_as.as_account()?, search.as_deref()),
            |_, found| found.map(Response::GithubRepositories),
        );
        Ok(None)
    }

    /// `Request::ProjectRepositorySet`.
    pub(super) fn project_repository_set(
        &mut self,
        reply: Reply,
        dir: PathBuf,
        repository: Option<String>,
        host: Option<String>,
        account: Option<String>,
    ) -> Result<Option<Response>> {
        let (dir, _) = self.project_dir_asked(&dir)?;
        self.refuse_while_removing(&dir)?;
        let wanted = repository.as_deref().map(hub::check_repository).transpose()?;
        let host = host.as_deref().map(hub::check_host).transpose()?;
        let kept = account.as_deref().map(|id| self.github_kept(id).cloned()).transpose()?;
        let host = host.or_else(|| kept.as_ref().map(|kept| kept.host.clone())).unwrap_or_else(github_com);
        let folder = dir.clone();
        self.off_loop(
            move || {
                if !folder.is_dir() || git::repo_root(&folder).is_none() {
                    bail!(NOT_GIT_YET);
                }
                let remotes = hub::remotes(&folder);
                let recorded = match wanted {
                    Some((owner, name)) => {
                        let wanted = GithubRepository { host: host.clone(), owner, name };
                        if remotes.is_empty() {
                            hub::add_origin(&folder, &wanted.host, &wanted.owner, &wanted.name)?;
                        } else if hub::remote_for(&remotes, &wanted).is_none() {
                            match hub::resolve(&remotes) {
                                Some((pointed, _)) => bail!(
                                    "This folder already points at {}/{}. Choose that one, or change the remote \
                                     yourself.",
                                    pointed.owner,
                                    pointed.name
                                ),
                                None => bail!(NOT_ON_GITHUB),
                            }
                        }
                        Some(wanted)
                    }
                    None => None,
                };
                // The account must be one of the repository's host.
                let on = recorded
                    .as_ref()
                    .map(|repository| repository.host.clone())
                    .or_else(|| hub::resolve(&remotes).map(|(pointed, _)| pointed.host));
                if let (Some(kept), Some(on)) = (&kept, on) {
                    if !kept.host.eq_ignore_ascii_case(&on) {
                        bail!("The GitHub account {} is on {}, and this repository is on {on}.", kept.label, kept.host);
                    }
                }
                Ok(recorded)
            },
            move |engine, recorded| {
                let set = recorded.and_then(|recorded| engine.project_github_set(reply, &dir, recorded, account));
                if let Err(err) = set {
                    engine.answer(reply, Err(err));
                }
            },
        );
        Ok(None)
    }

    /// `Request::ProjectRepositoryCreate`.
    pub(super) fn project_repository_create(
        &mut self,
        reply: Reply,
        dir: PathBuf,
        name: String,
        private: bool,
        account: String,
    ) -> Result<Option<Response>> {
        let (dir, _) = self.project_dir_asked(&dir)?;
        self.refuse_while_removing(&dir)?;
        let name = name.trim().to_string();
        hub::check_name(&name)?;
        let run_as = self.run_as_id(&account)?;
        let folder = dir.clone();
        self.off_loop(
            move || {
                if !folder.is_dir() || git::repo_root(&folder).is_none() {
                    bail!(NOT_GIT_YET);
                }
                if !hub::remotes(&folder).is_empty() {
                    bail!(HAS_REMOTE);
                }
                let made = hub::create_repository(&run_as.as_account()?, &name, private)?;
                hub::add_origin(&folder, &made.host, &made.owner, &made.name)?;
                Ok(made)
            },
            move |engine, made| {
                let set =
                    made.and_then(|made| engine.project_github_set(reply, &dir, Some(made), Some(account)));
                if let Err(err) = set {
                    engine.answer(reply, Err(err));
                }
            },
        );
        Ok(None)
    }

    /// Whether the project `key` is to be fetched for its work now (and, if
    /// so, written down as fetched, so that two asks fetch once); and what
    /// the last fetch came to otherwise (`None`: never fetched).
    pub(super) fn fetch_due(&mut self, project: &str) -> (bool, Option<bool>) {
        let now = Instant::now();
        match self.github.fetched.get(project) {
            Some((at, ok)) if now.duration_since(*at) < fetch_every() => (false, Some(*ok)),
            _ => {
                self.github.fetched.insert(project.to_string(), (now, true));
                (true, None)
            }
        }
    }

    /// What the fetch of the project `key` came to; `None`: there was
    /// nothing to fetch, so the next ask fetches (once there is).
    pub(super) fn fetched(&mut self, project: &str, ok: Option<bool>) {
        match ok {
            Some(ok) => {
                if let Some(fetched) = self.github.fetched.get_mut(project) {
                    fetched.1 = ok;
                }
            }
            None => self.fetch_forgotten(project),
        }
    }

    /// The project `key` is fetched at the next ask (its remote, its
    /// repository or its account changed).
    pub(super) fn fetch_forgotten(&mut self, project: &str) {
        self.github.fetched.remove(project);
    }

    /// The last fetch of the project `key` failed, or none was made: what it
    /// has to pull is not known.
    pub(super) fn fetch_failed(&self, project: &str) -> bool {
        self.github.fetched.get(project).is_some_and(|(_, ok)| !ok)
    }

    /// `Request::ProjectPull`.
    pub(super) fn project_pull(&mut self, reply: Reply, dir: PathBuf) -> Result<Option<Response>> {
        let (dir, project) = self.project_dir_asked(&dir)?;
        self.refuse_while_merging(&dir)?;
        self.refuse_while_folder_works(&dir)?;
        let run_as = self.run_as(&dir);
        let on_github = self.projects.repository_of(&project).is_some();
        // Nothing may start working in the folder while it changes.
        self.merge_begins(&project);
        let folder = dir.clone();
        self.later(
            reply,
            move || {
                if !folder.is_dir() || together::top(&folder).is_none() {
                    bail!(NOT_GIT);
                }
                let branch = together::branch_of(&folder).ok_or_else(|| anyhow!(DETACHED))?;
                let remote =
                    together::follows(&folder, &branch).ok_or_else(|| anyhow!(together::PULL_NO_UPSTREAM))?;
                let account = token_for(run_as.as_ref(), &folder, Some(&remote))?;
                let on_github = on_github
                    || hub::remotes(&folder)
                        .iter()
                        .any(|found| found.name == remote && hub::parse_remote(&found.url).is_some());
                hub::fetch(&folder, &remote, account.as_ref(), FETCH_LIMIT)?;
                let brought = together::pull_ff(&folder, &branch)?;
                let from = if on_github { "GitHub".to_string() } else { remote };
                Ok(match brought {
                    0 => format!("Nothing new on {from} to bring in."),
                    count => format!("Brought in {} from {from}.", commits(count)),
                })
            },
            move |engine, done| {
                engine.merge_over(&project);
                if done.is_ok() {
                    engine.github.fetched.insert(project.clone(), (Instant::now(), true));
                }
                engine.project_work_changed(&dir);
                done.map(|text| Response::Done { text })
            },
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_kept_without_a_token() {
        let kept = Kept {
            id: "g1".into(),
            label: "Work".into(),
            host: "github.com".into(),
            login: "me".into(),
            kind: GithubAccountKind::Token,
        };
        assert_eq!(
            serde_json::to_value(&kept).unwrap(),
            serde_json::json!({ "id": "g1", "label": "Work", "host": "github.com", "login": "me", "kind": "token" })
        );
        let read: Kept = serde_json::from_value(serde_json::json!({ "id": "g2", "label": "Home" })).unwrap();
        assert_eq!((read.host.as_str(), read.kind), ("github.com", GithubAccountKind::Gh));
        assert_eq!(tidy_label("  Work  ").unwrap(), "Work");
        assert_eq!(tidy_label(" ").unwrap_err().to_string(), NO_LABEL);
        assert!(tidy_label(&"x".repeat(81)).is_err());
        assert_eq!(commits(1), "1 commit");
        assert_eq!(commits(3), "3 commits");
    }

    /// A remote reached over SSH is the person's own SSH's: the account's
    /// token is not even asked for. One over https on the account's host is.
    #[test]
    fn an_ssh_remote_gets_no_token() {
        let scratch = std::env::temp_dir().join(format!("octet-h1-ssh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let repo = scratch.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        };
        git(&["init", "--quiet"]);
        git(&["remote", "add", "origin", "git@github.com:me/app.git"]);
        // None of these may reach a key store: a unit test has no stand-in
        // store, so the real one of this computer would be asked. (A token
        // missing from the store is tested in `octet-cli/tests/github.rs`.)
        let run_as = RunAs {
            id: "g1".into(),
            label: "Work".into(),
            host: GITHUB_COM.into(),
            login: "me".into(),
            kind: GithubAccountKind::Token,
            paths: Paths::at(scratch.join("home")),
        };
        assert!(run_as.for_dir(&repo, Some("origin")).unwrap().is_none());
        assert!(run_as.for_address("git@github.com:me/app.git").unwrap().is_none());
        assert!(run_as.for_address("https://gitlab.com/me/app.git").unwrap().is_none());
        assert!(token_for(None, &repo, None).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn owner_from_remote_parses_https_ssh_and_normalizes_case() {
        assert_eq!(owner_from_remote("https://github.com/Acme/Repo.git").as_deref(), Some("acme"));
        assert_eq!(owner_from_remote("https://github.com/Acme/Repo").as_deref(), Some("acme"));
        assert_eq!(owner_from_remote("git@github.com:My-Org/service.git").as_deref(), Some("my-org"));
        assert_eq!(owner_from_remote("ssh://git@github.com/TeamAlpha/web").as_deref(), Some("teamalpha"));
        assert_eq!(owner_from_remote("https://user@github.com/Corp/api.git").as_deref(), Some("corp"));
        assert_eq!(owner_from_remote("not-a-url"), None);
        assert_eq!(owner_from_remote("https://github.com/only-owner"), None);
        assert_eq!(owner_from_remote(""), None);
    }

    #[tokio::test]
    async fn github_owner_rules_auto_selects_account_and_explicit_project_account_wins() {
        let scratch = std::env::temp_dir().join(format!("octet-gh-rules-{}", octet_core::new_id()));
        let repo = scratch.join("acme-repo");
        std::fs::create_dir_all(&repo).unwrap();
        let run_git = |args: &[&str]| {
            let done = std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        };
        run_git(&["init", "--quiet"]);
        run_git(&["remote", "add", "origin", "https://github.com/AcmeCorp/widget.git"]);

        let paths = Paths::at(scratch.join("home"));
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        engine.github.accounts.push(Kept {
            id: "gh-work".into(),
            label: "Work".into(),
            host: GITHUB_COM.into(),
            login: "work-user".into(),
            kind: GithubAccountKind::Gh,
        });
        engine.github.accounts.push(Kept {
            id: "gh-personal".into(),
            label: "Personal".into(),
            host: GITHUB_COM.into(),
            login: "me".into(),
            kind: GithubAccountKind::Gh,
        });

        // No rule and no explicit account -> None.
        assert!(engine.run_as(&repo).is_none());

        // Rule matching "acmecorp" -> selects gh-work automatically.
        let mut s = engine.settings.clone();
        s.github_owner_rules.insert("AcmeCorp".into(), "gh-work".into());
        engine.save_settings(s, true).unwrap();
        let matched = engine.run_as(&repo).expect("rule should auto-select gh-work");
        assert_eq!(matched.id, "gh-work");

        // Explicit per-project account overrides the owner rule.
        engine.projects.set_github_for_test(&repo, None, Some("gh-personal".into()));
        let explicit = engine.run_as(&repo).expect("explicit project account should win");
        assert_eq!(explicit.id, "gh-personal");

        drop(engine);
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
