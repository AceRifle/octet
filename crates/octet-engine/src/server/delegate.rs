//! Sub-agents: a thread hands a job to a child thread, on any model.
//!
//! This only ever happens because the AI in the parent thread called Octet's
//! `delegate` tool, which it may use when it judges that a job is better
//! handed on (and only while sub-agents are switched on in the settings).

use octet_core::model::AgentInfo;
use octet_routing::agents::{self, Agent};
use octet_routing::resolve::{resolve_choice, with_effort, Choice};

use super::*;

impl Engine {
    fn load_agents(&self, project_dir: Option<&Path>) -> Vec<Agent> {
        agents::load(project_dir, &self.paths.agents_dir(), &self.settings.removed_builtins.agents)
    }

    /// The model chosen for an agent in settings, if any.
    fn agent_model(&self, agent: &str) -> Option<&String> {
        self.settings
            .agent_models
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(agent))
            .map(|(_, model)| model)
            .filter(|model| !model.trim().is_empty())
    }

    pub(super) fn agents(&self, project_dir: Option<&Path>) -> Vec<AgentInfo> {
        self.load_agents(project_dir).iter().map(|agent| agent.info(self.agent_model(&agent.name))).collect()
    }

    pub(super) fn delegate(
        &mut self,
        parent: &str,
        agent: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        prompt: String,
    ) -> Result<Response> {
        if !self.settings.sub_agents {
            bail!("Sub-agents are switched off in Octet's settings.");
        }
        let parent_meta = self.thread(parent)?.meta.clone();
        if parent_meta.parent.is_some() {
            bail!("A sub-agent cannot start sub-agents of its own.");
        }
        if prompt.trim().is_empty() {
            bail!("A sub-agent needs a task.");
        }
        // Nothing starts working while the project is being merged.
        self.refuse_start_while_merging(parent)?;
        let wanted = |text: Option<String>| text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());

        let known = self.load_agents(Some(&parent_meta.project_dir));
        let agent = match wanted(agent) {
            Some(name) => Some(agents::find(&known, &name).cloned().ok_or_else(|| {
                let names: Vec<&str> = known.iter().map(|agent| agent.name.as_str()).collect();
                anyhow!("There is no agent called `{name}`. Available agents: {}.", names.join(", "))
            })?),
            None => None,
        };

        // Which model: what was asked for in this call, else the user's
        // setting for the agent, else what the agent's file says, else the
        // same as the thread that is handing the job over.
        let catalogs = self.catalog_list();
        let chosen =
            wanted(model).or_else(|| agent.as_ref().and_then(|a| self.agent_model(&a.name).cloned()));
        let choice = match chosen {
            Some(text) => Some(resolve_choice(&catalogs, &self.profiles, &text)?),
            // An agent file may name a model of a provider that is not
            // connected here; such an agent simply follows its parent.
            None => agent
                .as_ref()
                .and_then(|a| a.model.as_deref())
                .and_then(|text| resolve_choice(&catalogs, &self.profiles, text).ok()),
        };
        let effort = wanted(effort).or_else(|| agent.as_ref().and_then(|a| a.effort.clone()));

        let (profile, target, account) = match choice {
            Some(Choice::Profile(alias)) => {
                let start = self.profile_start(&alias)?;
                (Some(alias), start.target, Some(start.account))
            }
            Some(Choice::Target(target)) => {
                let target = with_effort(target, &catalogs, effort.as_deref());
                let account = match &parent_meta.account {
                    Some(id) if target.provider == parent_meta.target.provider => Some(id.clone()),
                    _ => self.usable_account(&target.provider),
                };
                if account.is_none() {
                    bail!("No {} account is connected.", target.provider);
                }
                (None, target, account)
            }
            None => (
                parent_meta.profile.clone(),
                with_effort(parent_meta.target.clone(), &catalogs, effort.as_deref()),
                parent_meta.account.clone(),
            ),
        };

        let role = agent.as_ref().map_or("sub-agent", |agent| agent.name.as_str());
        let now = Utc::now();
        let meta = ThreadMeta {
            id: octet_core::new_id(),
            title: format!("{role}: {}", title_from(&prompt)),
            project_dir: parent_meta.project_dir.clone(),
            target,
            account,
            permission: parent_meta.permission,
            status: ThreadStatus::Idle,
            backend_sessions: BTreeMap::new(),
            archived: false,
            parent: Some(parent.to_string()),
            profile,
            agent: agent.as_ref().map(|agent| agent.name.clone()),
            read_only: agent.as_ref().is_some_and(|agent| agent.read_only),
            // It works where the thread that started it works, and has no
            // copy of its own.
            isolation: parent_meta.isolation,
            workspace: None,
            pinned: false,
            automation: None,
            unread: false,
            created_at: now,
            updated_at: now,
            carried_on: 0,
            waiting: None,
            title_auto: false,
            // (In the folder of a thread without a project, it has none either.)
            no_project: parent_meta.no_project,
            asks_question: false,
        };
        let id = meta.id.clone();
        self.threads
            .insert(id.clone(), ThreadSnapshot { meta, queue: Vec::new(), usage: None, queue_held: false });
        self.saved(&id);
        let text = agents::brief(agent.as_ref(), &prompt);
        let brief = RunnerCommand::Send {
            text,
            prompt: None,
            attachments: Vec::new(),
            lines: Vec::new(),
            note: None,
            by_octet: false,
        };
        self.command_runner(&id, brief, true)?;
        Ok(Response::Thread(self.thread(&id)?.clone()))
    }
}
