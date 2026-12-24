//! The branch each thread works on, and the pull request of that branch
//! (capability `pull_requests`).
//!
//! A thread's folder is its copy when it has one, else its project folder;
//! its branch is the branch that folder is on. A pull request is looked for
//! only where the repository has a remote and the branch is not the
//! remote's default branch, by asking the person's own GitHub CLI
//! (`octet_workspace::look_for_pull_request`, `gh pr view`).
//!
//! Nothing here holds up the engine's loop: the branches are read off it,
//! and the looks run beside it, at most two at a time, one per repository
//! and branch however many threads are on it. What was found is kept in
//! memory only (never in the event log or the database) and is found again
//! after a restart. A request is answered at once with what is known; what
//! is found later is told to every window (`Notification::ThreadGit`).

use octet_core::model::Workspace;
use octet_core::proto::{PullRequestInfo, ThreadGit};
use octet_workspace as git;

use super::*;

/// How long what was found is good for.
const KEEP: Duration = Duration::from_secs(5 * 60);
/// A request with `fresh` looks again for an answer older than this.
const FRESH: Duration = Duration::from_secs(30);
/// How long nothing is looked for after the GitHub CLI could not be
/// started, or said nobody is signed in to it.
const REST: Duration = Duration::from_secs(15 * 60);
/// How long the GitHub CLI is given to answer.
const LOOK_LIMIT: Duration = Duration::from_secs(20);
/// How many looks run at once.
const AT_ONCE: usize = 2;

/// The times above; a debug build takes them from `OCTET_PR_KEEP_SECS`,
/// `OCTET_PR_FRESH_SECS`, `OCTET_PR_REST_SECS` and `OCTET_PR_LOOK_SECS`
/// (for the tests).
#[derive(Clone, Copy)]
struct Times {
    keep: Duration,
    fresh: Duration,
    rest: Duration,
    look: Duration,
}

impl Times {
    fn read() -> Self {
        Times {
            keep: seconds("OCTET_PR_KEEP_SECS", KEEP),
            fresh: seconds("OCTET_PR_FRESH_SECS", FRESH),
            rest: seconds("OCTET_PR_REST_SECS", REST),
            look: seconds("OCTET_PR_LOOK_SECS", LOOK_LIMIT),
        }
    }
}

/// `default`, or in a debug build the seconds the variable `name` gives.
pub(super) fn seconds(name: &str, default: Duration) -> Duration {
    #[cfg(debug_assertions)]
    if let Some(given) = std::env::var(name)
        .ok()
        .and_then(|text| text.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
    {
        return Duration::from_secs_f64(given);
    }
    let _ = name;
    default
}

/// A repository and a branch of it: threads on the same one share one look
/// and one answer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    repo: PathBuf,
    branch: String,
}

/// The branch a thread's folder is on.
#[derive(Clone, Debug)]
struct Place {
    branch: String,
    /// Set when a pull request is worth looking for.
    key: Option<Key>,
    /// Where the GitHub CLI is asked: the thread's folder, while it is there.
    look_in: Option<PathBuf>,
}

/// What a look found, and when.
struct Found {
    at: Instant,
    pull_request: Option<PullRequestInfo>,
    /// The last look could not tell (it ran out of time, or the GitHub CLI
    /// failed): `pull_request` is what was known before it, and it is good
    /// for the fresh time only, not for the five minutes of an answer.
    unsure: bool,
}

/// Why the branches of some threads are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// A window asked: look when what was found is too old to keep.
    Asked,
    /// A window asked with `fresh`: look when it is older than half a minute.
    Fresh,
    /// Octet itself pushed the branch: look again now.
    Pushed,
    /// Octet itself opened a pull request: look again now (the GitHub CLI
    /// works, so a rest is over).
    Opened,
}

/// What the engine knows of the threads' branches and pull requests.
pub(super) struct PullRequests {
    times: Times,
    /// The branch of each thread asked about, as last read (`None`: it has
    /// none).
    places: HashMap<String, Option<Place>>,
    found: HashMap<Key, Found>,
    /// Looks under way.
    looking: HashSet<Key>,
    /// Looks under way that are to be done once more when they end (the
    /// branch was pushed meanwhile).
    again: HashSet<Key>,
    /// Looks waiting for their turn, with the folder each is done in.
    waiting: VecDeque<(Key, PathBuf)>,
    /// Nothing is looked for until then.
    resting_until: Option<Instant>,
    /// What every window was last told of each thread (a thread that is not
    /// here was told nothing: no branch, no pull request).
    told: HashMap<String, ThreadGit>,
}

impl Default for PullRequests {
    fn default() -> Self {
        Self {
            times: Times::read(),
            places: HashMap::new(),
            found: HashMap::new(),
            looking: HashSet::new(),
            again: HashSet::new(),
            waiting: VecDeque::new(),
            resting_until: None,
            told: HashMap::new(),
        }
    }
}

impl PullRequests {
    fn resting(&self, now: Instant) -> bool {
        self.resting_until.is_some_and(|until| now < until)
    }

    /// What is known of `thread` now.
    fn known(&self, thread: &str) -> ThreadGit {
        let place = self.places.get(thread).and_then(Option::as_ref);
        ThreadGit {
            thread: thread.to_string(),
            branch: place.map(|place| place.branch.clone()),
            pull_request: place
                .and_then(|place| place.key.as_ref())
                .and_then(|key| self.found.get(key))
                .and_then(|found| found.pull_request.clone()),
        }
    }

    /// Whether `key` is to be looked for now, for `why`.
    fn wanted(&self, key: &Key, why: Why, now: Instant) -> bool {
        if why != Why::Opened && self.resting(now) {
            return false;
        }
        let Some(found) = self.found.get(key) else { return true };
        let age = now.saturating_duration_since(found.at);
        // A look that could not tell is tried again after the fresh time,
        // whoever asks.
        let good_for = if found.unsure { self.times.fresh } else { self.times.keep };
        match why {
            Why::Pushed | Why::Opened => true,
            Why::Fresh => age > self.times.fresh || age > good_for,
            Why::Asked => age > good_for,
        }
    }
}

/// The branch the folder `dir` of a thread is on (`workspace`: its copy,
/// when it has one).
fn place_of(dir: &Path, workspace: Option<&Workspace>) -> Option<Place> {
    if dir.is_dir() {
        let on = git::on_branch(dir)?;
        let key = on.worth_a_look().then(|| Key { repo: on.repo.clone(), branch: on.branch.clone() });
        return Some(Place { branch: on.branch, key, look_in: Some(dir.to_path_buf()) });
    }
    // A copy that was put away is still on its branch, in the project; its
    // pull request is not looked for until the copy is back.
    let workspace = workspace?;
    let key = git::branch_in(&workspace.repo, &workspace.branch)
        .filter(git::OnBranch::worth_a_look)
        .map(|on| Key { repo: on.repo, branch: on.branch });
    Some(Place { branch: workspace.branch.clone(), key, look_in: None })
}

impl Engine {
    /// `Request::PullRequests`: what is known now, and the threads' branches
    /// read again off this loop (with a look where one is due).
    pub(super) fn pull_requests_asked(&mut self, threads: Vec<String>, fresh: bool) -> Response {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut read = Vec::new();
        for thread in threads {
            if !seen.insert(thread.clone()) {
                continue;
            }
            let Some(snapshot) = self.threads.get(&thread) else { continue };
            let owner = self.owner(&snapshot.meta);
            // A thread without a project folder works in an empty folder
            // of its own: no branch, nothing to look for.
            let no_project = snapshot.meta.no_project || owner.no_project;
            let folder = (owner.work_dir().to_path_buf(), owner.workspace.clone());
            found.push(self.pull.known(&thread));
            if no_project {
                self.pull.places.insert(thread, None);
                continue;
            }
            read.push((thread, folder.0, folder.1));
        }
        self.read_places(read, if fresh { Why::Fresh } else { Why::Asked });
        Response::PullRequests { found }
    }

    /// `Request::PullRequestDetails`: fetch checks and review comments for
    /// `thread`'s pull request off the loop.
    pub(super) fn pull_request_details_asked(
        &mut self,
        reply: Reply,
        thread: String,
    ) -> Result<Option<Response>> {
        let Some(snapshot) = self.threads.get(&thread) else {
            bail!("thread `{thread}` was not found");
        };
        let owner = self.owner(&snapshot.meta);
        if snapshot.meta.no_project || owner.no_project {
            bail!("This thread has no project folder, so it has no pull request.");
        }
        let work_dir = owner.work_dir().to_path_buf();
        let run_as = self.run_as(&owner.project_dir);
        let cached_number = self.pull.known(&thread).pull_request.map(|pr| pr.number);
        let limit = self.pull.times.look;
        self.later(
            reply,
            move || {
                let account = super::github::token_for(run_as.as_ref(), &work_dir, None)?;
                let number = match cached_number {
                    Some(n) => n,
                    None => match git::look_for_pull_request_as(&work_dir, limit, account.as_ref()) {
                        git::PullRequestLook::Found(pr) => pr.number,
                        git::PullRequestLook::Missing => {
                            bail!("The gh program is not installed on this computer.")
                        }
                        git::PullRequestLook::SignedOut => {
                            bail!("Sign in to the GitHub CLI (`gh auth login`) first.")
                        }
                        git::PullRequestLook::None | git::PullRequestLook::Unknown => {
                            bail!("No pull request found for this thread's branch.")
                        }
                    },
                };
                git::pull_request_details(&work_dir, number, account.as_ref())
            },
            |_engine, done| Ok(Response::PullRequestDetails(done?)),
        );
        Ok(None)
    }

    /// `Request::PullRequestRerunFailed`: re-run failed GitHub Actions
    /// workflow runs off the loop and trigger a fresh PR status check.
    pub(super) fn pull_request_rerun_failed_asked(
        &mut self,
        reply: Reply,
        thread: String,
        run_ids: Vec<String>,
    ) -> Result<Option<Response>> {
        if run_ids.is_empty() {
            bail!("No failed workflow runs to re-run.");
        }
        if !run_ids.iter().all(|id| git::github::is_valid_run_id(id)) {
            bail!("Invalid workflow run id: expected digits only.");
        }
        let Some(snapshot) = self.threads.get(&thread) else {
            bail!("thread `{thread}` was not found");
        };
        let owner = self.owner(&snapshot.meta);
        if snapshot.meta.no_project || owner.no_project {
            bail!("This thread has no project folder, so it has no pull request.");
        }
        let work_dir = owner.work_dir().to_path_buf();
        let run_as = self.run_as(&owner.project_dir);
        let asked = thread.clone();
        self.later(
            reply,
            move || {
                let account = super::github::token_for(run_as.as_ref(), &work_dir, None)?;
                git::rerun_failed_checks(&work_dir, &run_ids, account.as_ref())
            },
            move |engine, done| {
                let count = done?;
                engine.pull_request_moved(&asked, Why::Pushed);
                Ok(Response::PullRequestRerun { count })
            },
        );
        Ok(None)
    }

    /// `Request::PrCheckLog`: fetch bounded failing CI check log output for
    /// GitHub Actions workflow `run_id` off the loop.
    pub(super) fn pull_request_check_log_asked(
        &mut self,
        reply: Reply,
        thread: String,
        run_id: u64,
    ) -> Result<Option<Response>> {
        let Some(snapshot) = self.threads.get(&thread) else {
            bail!("thread `{thread}` was not found");
        };
        let owner = self.owner(&snapshot.meta);
        if snapshot.meta.no_project || owner.no_project {
            bail!("This thread has no project folder, so it has no pull request.");
        }
        let work_dir = owner.work_dir().to_path_buf();
        let run_as = self.run_as(&owner.project_dir);
        self.later(
            reply,
            move || {
                let account = super::github::token_for(run_as.as_ref(), &work_dir, None)?;
                git::pr_check_log(&work_dir, run_id, account.as_ref())
            },
            |_engine, done| {
                let (log, truncated) = done?;
                Ok(Response::PrCheckLog { log, truncated })
            },
        );
        Ok(None)
    }

    /// Octet's own Push or Pull request action for `thread` went through:
    /// its pull request is looked for again at once.
    pub(super) fn pull_request_moved(&mut self, thread: &str, why: Why) {
        let Some(snapshot) = self.threads.get(thread) else { return };
        let owner = self.owner(&snapshot.meta);
        if owner.no_project {
            return;
        }
        let read = vec![(thread.to_string(), owner.work_dir().to_path_buf(), owner.workspace.clone())];
        self.read_places(read, why);
    }

    /// The thread now works somewhere else (it was given its own copy): its
    /// branch is read again if a window ever asked for it.
    pub(super) fn pull_request_place_changed(&mut self, thread: &str) {
        if self.pull.places.contains_key(thread) {
            self.pull_request_moved(thread, Why::Asked);
        }
    }

    /// The thread was deleted: what was read of its branch, and what the
    /// windows were told of it, go. (What was found for a branch is kept by
    /// the branch: other threads may be on it.)
    pub(super) fn pull_request_forget(&mut self, thread: &str) {
        self.pull.places.remove(thread);
        self.pull.told.remove(thread);
    }

    /// Read the branches of the threads in `read` (thread, folder, copy)
    /// off this loop; each folder once.
    fn read_places(&mut self, read: Vec<(String, PathBuf, Option<Workspace>)>, why: Why) {
        if read.is_empty() {
            return;
        }
        self.off_loop(
            move || {
                let mut by_folder: HashMap<PathBuf, Option<Place>> = HashMap::new();
                let mut places = Vec::with_capacity(read.len());
                for (thread, dir, workspace) in read {
                    let place = by_folder
                        .entry(dir.clone())
                        .or_insert_with(|| place_of(&dir, workspace.as_ref()))
                        .clone();
                    places.push((thread, place));
                }
                Ok(places)
            },
            move |engine, places| {
                let Ok(places) = places else { return };
                engine.places_read(places, why);
            },
        );
    }

    fn places_read(&mut self, places: Vec<(String, Option<Place>)>, why: Why) {
        let now = Instant::now();
        if why == Why::Opened {
            // The GitHub CLI has just opened a pull request: it works.
            self.pull.resting_until = None;
        }
        let mut due: Vec<(Key, PathBuf)> = Vec::new();
        let mut threads = Vec::with_capacity(places.len());
        for (thread, place) in places {
            // Deleted while its branch was being read: nothing is kept of it.
            if !self.threads.contains_key(&thread) {
                continue;
            }
            if let Some(Place { key: Some(key), look_in: Some(dir), .. }) = &place {
                if !due.iter().any(|(other, _)| other == key) && self.pull.wanted(key, why, now) {
                    due.push((key.clone(), dir.clone()));
                }
            }
            self.pull.places.insert(thread.clone(), place);
            threads.push(thread);
        }
        for (key, dir) in due {
            if self.pull.looking.contains(&key) {
                // A look that began before the push may not see it.
                if matches!(why, Why::Pushed | Why::Opened) {
                    self.pull.again.insert(key);
                }
            } else if !self.pull.waiting.iter().any(|(other, _)| *other == key) {
                if matches!(why, Why::Pushed | Why::Opened) {
                    self.pull.waiting.push_front((key, dir));
                } else {
                    self.pull.waiting.push_back((key, dir));
                }
            }
        }
        for thread in threads {
            self.tell_thread_git(&thread);
        }
        self.start_looks();
    }

    /// Start the looks that wait, while fewer than two run.
    fn start_looks(&mut self) {
        let now = Instant::now();
        if self.pull.resting(now) {
            self.pull.waiting.clear();
            return;
        }
        while self.pull.looking.len() < AT_ONCE {
            let Some((key, dir)) = self.pull.waiting.pop_front() else { break };
            self.pull.looking.insert(key.clone());
            let limit = self.pull.times.look;
            let looked_in = dir.clone();
            // As the GitHub account of the project of a thread on that branch.
            let run_as = self.run_as_for_look(&key);
            self.off_loop(
                move || {
                    Ok(match super::github::token_for(run_as.as_ref(), &looked_in, None) {
                        Ok(account) => git::look_for_pull_request_as(&looked_in, limit, account.as_ref()),
                        // Never as another login in the account's place.
                        Err(_) => git::PullRequestLook::Unknown,
                    })
                },
                move |engine, look| {
                    let look = look.unwrap_or(git::PullRequestLook::Unknown);
                    engine.looked(key, dir, look);
                },
            );
        }
    }

    /// The GitHub account a look for the pull request of `key` runs as: the
    /// account of the project of a thread on that branch, if it has one.
    fn run_as_for_look(&self, key: &Key) -> Option<super::github::RunAs> {
        self.pull.places.iter().find_map(|(thread, place)| {
            if place.as_ref().and_then(|place| place.key.as_ref()) != Some(key) {
                return None;
            }
            let snapshot = self.threads.get(thread)?;
            let owner = self.owner(&snapshot.meta);
            self.run_as(&owner.project_dir)
        })
    }

    fn looked(&mut self, key: Key, dir: PathBuf, look: git::PullRequestLook) {
        let now = Instant::now();
        self.pull.looking.remove(&key);
        let pull_request = match look {
            git::PullRequestLook::Found(pull_request) => Some(Some(pull_request)),
            git::PullRequestLook::None => Some(None),
            git::PullRequestLook::Unknown => {
                // What was known stays, and nobody is told anything; it is
                // looked for again after the fresh time. (No rest, and
                // nothing in the log: the next look may well go through.)
                let before = self.pull.found.remove(&key).and_then(|found| found.pull_request);
                self.pull.found.insert(key.clone(), Found { at: now, pull_request: before, unsure: true });
                if self.pull.again.remove(&key) {
                    self.pull.waiting.push_front((key, dir));
                }
                self.start_looks();
                return;
            }
            git::PullRequestLook::Missing | git::PullRequestLook::SignedOut => {
                // Said once, in Octet's own words: nothing of the GitHub
                // CLI's (which could name the person) goes into the log.
                if !self.pull.resting(now) {
                    let why = if look == git::PullRequestLook::Missing {
                        "the GitHub CLI (gh) could not be started"
                    } else {
                        "the GitHub CLI (gh) says nobody is signed in to it"
                    };
                    eprintln!(
                        "[{}] {why}, so pull requests are not looked for during the next {} minutes",
                        Utc::now(),
                        self.pull.times.rest.as_secs().div_ceil(60)
                    );
                }
                self.pull.resting_until = Some(now + self.pull.times.rest);
                self.pull.again.clear();
                None
            }
        };
        if let Some(pull_request) = pull_request {
            self.pull.found.insert(key.clone(), Found { at: now, pull_request, unsure: false });
            if self.pull.again.remove(&key) {
                self.pull.waiting.push_front((key.clone(), dir));
            }
        }
        let on_it: Vec<String> = self
            .pull
            .places
            .iter()
            .filter(|(_, place)| place.as_ref().and_then(|place| place.key.as_ref()) == Some(&key))
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in on_it {
            self.tell_thread_git(&thread);
        }
        self.start_looks();
    }

    /// Tell every window what is known of `thread`, when that is not what
    /// they were told last.
    fn tell_thread_git(&mut self, thread: &str) {
        let known = self.pull.known(thread);
        let before = self
            .pull
            .told
            .get(thread)
            .cloned()
            .unwrap_or_else(|| ThreadGit { thread: thread.to_string(), ..Default::default() });
        if known == before {
            return;
        }
        self.pull.told.insert(thread.to_string(), known.clone());
        self.broadcast(&Notification::ThreadGit(known));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(branch: &str) -> Key {
        Key { repo: "/work/app/.git".into(), branch: branch.into() }
    }

    fn times() -> Times {
        Times { keep: KEEP, fresh: FRESH, rest: REST, look: LOOK_LIMIT }
    }

    #[test]
    fn a_look_is_due_by_the_age_of_what_was_found() {
        let mut pull = PullRequests { times: times(), ..Default::default() };
        let now = Instant::now();
        let fix = key("octet/fix");
        // Never looked for: due, whatever the reason.
        for why in [Why::Asked, Why::Fresh, Why::Pushed, Why::Opened] {
            assert!(pull.wanted(&fix, why, now), "{why:?}");
        }
        // Just found: only Octet's own push or pull request looks again.
        pull.found.insert(fix.clone(), Found { at: now, pull_request: None, unsure: false });
        assert!(!pull.wanted(&fix, Why::Asked, now));
        assert!(!pull.wanted(&fix, Why::Fresh, now));
        assert!(pull.wanted(&fix, Why::Pushed, now) && pull.wanted(&fix, Why::Opened, now));
        // Older than half a minute: a fresh request looks again, others keep it.
        let later = now + FRESH + Duration::from_secs(1);
        assert!(pull.wanted(&fix, Why::Fresh, later));
        assert!(!pull.wanted(&fix, Why::Asked, later));
        // Older than five minutes: every request looks again.
        let much_later = now + KEEP + Duration::from_secs(1);
        assert!(pull.wanted(&fix, Why::Asked, much_later));

        // While resting nothing is looked for, except after a pull request
        // was opened (the GitHub CLI works then).
        pull.resting_until = Some(much_later + REST);
        for why in [Why::Asked, Why::Fresh, Why::Pushed] {
            assert!(!pull.wanted(&fix, why, much_later), "{why:?}");
        }
        assert!(pull.wanted(&fix, Why::Opened, much_later));
        assert!(pull.wanted(&fix, Why::Asked, much_later + REST + Duration::from_secs(1)));
    }

    #[test]
    fn a_look_that_could_not_tell_is_tried_again_after_the_fresh_time() {
        let mut pull = PullRequests { times: times(), ..Default::default() };
        let now = Instant::now();
        let fix = key("octet/fix");
        pull.found.insert(fix.clone(), Found { at: now, pull_request: None, unsure: true });
        // Not at once ...
        assert!(!pull.wanted(&fix, Why::Asked, now) && !pull.wanted(&fix, Why::Fresh, now));
        // ... but after the fresh time, by any request (not only after five minutes).
        let later = now + FRESH + Duration::from_secs(1);
        assert!(pull.wanted(&fix, Why::Asked, later) && pull.wanted(&fix, Why::Fresh, later));
        assert!(!pull.wanted(&fix, Why::Asked, now + FRESH - Duration::from_secs(1)));
    }

    #[test]
    fn threads_on_one_branch_share_what_was_found() {
        let mut pull = PullRequests { times: times(), ..Default::default() };
        let fix = key("octet/fix");
        let place =
            Place { branch: "octet/fix".into(), key: Some(fix.clone()), look_in: Some("/work/app".into()) };
        pull.places.insert("t1".into(), Some(place.clone()));
        pull.places.insert("t2".into(), Some(place));
        pull.places.insert("t3".into(), None);
        let found = PullRequestInfo {
            number: 7,
            url: "https://github.com/me/app/pull/7".into(),
            title: "Fix".into(),
            state: octet_core::proto::PullRequestState::Open,
        };
        pull.found
            .insert(fix, Found { at: Instant::now(), pull_request: Some(found.clone()), unsure: false });
        for thread in ["t1", "t2"] {
            let known = pull.known(thread);
            assert_eq!(
                (known.branch.as_deref(), known.pull_request.as_ref()),
                (Some("octet/fix"), Some(&found))
            );
        }
        assert_eq!(pull.known("t3"), ThreadGit { thread: "t3".into(), ..Default::default() });
        assert_eq!(
            pull.known("never-asked"),
            ThreadGit { thread: "never-asked".into(), ..Default::default() }
        );
    }
}
