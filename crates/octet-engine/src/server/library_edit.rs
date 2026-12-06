//! Changing, adding and removing agents, skills and commands (capability
//! `library_edit`): the requests. What is written where is decided in
//! `octet_routing::library`; here the settings it changes are kept, every
//! window is told, and live threads are given their new instructions.
//!
//! The person's own files are shared with their other machines as before
//! (see `shared`); which of Octet's own were removed is kept per machine.

use octet_core::model::{LibraryAgent, LibraryKind};
use octet_core::paths::user_home;
use octet_routing::library::{self, Save};

use super::*;

impl Engine {
    pub(super) fn library_read(
        &self,
        kind: LibraryKind,
        name: &str,
        project: Option<&Path>,
    ) -> Result<Response> {
        let home = user_home();
        let item = library::read(
            &self.paths,
            home.as_deref(),
            &self.settings.removed_builtins,
            kind,
            name,
            project,
        )?;
        Ok(Response::LibraryItem(item))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn library_save(
        &mut self,
        kind: LibraryKind,
        name: &str,
        was: Option<&str>,
        new: bool,
        description: &str,
        body: &str,
        agent: Option<&LibraryAgent>,
    ) -> Result<Response> {
        let home = user_home();
        let mut next = self.settings.clone();
        let ask = Save { kind, name, was, new, description, body, agent };
        let item = library::save(&self.paths, home.as_deref(), &mut next, ask)?;
        self.library_changed(next)?;
        Ok(Response::LibraryItem(item))
    }

    pub(super) fn library_delete(
        &mut self,
        kind: LibraryKind,
        name: &str,
        project: Option<&Path>,
    ) -> Result<Response> {
        let home = user_home();
        let mut next = self.settings.clone();
        library::delete(&self.paths, home.as_deref(), &mut next, kind, name, project)?;
        self.library_changed(next)?;
        Ok(Response::Ok)
    }

    pub(super) fn library_restore(&mut self, kind: LibraryKind, name: Option<&str>) -> Result<Response> {
        let mut next = self.settings.clone();
        library::restore(&self.paths, &mut next, kind, name)?;
        self.library_changed(next)?;
        Ok(Response::Ok)
    }

    /// After a change: the settings it changed are kept and every window is
    /// told of them; the person's own files changed, so their other machines
    /// are told; live threads get their standing instructions again (the
    /// skills they are offered).
    fn library_changed(&mut self, next: Settings) -> Result<()> {
        if next != self.settings {
            self.store.set_setting("settings", &next)?;
            let before = std::mem::replace(&mut self.settings, next);
            self.broadcast(&Notification::Settings(self.settings.clone()));
            // A renamed agent's model, a renamed skill's switch.
            self.shared_switches_changed(&before);
        }
        self.shared_changed();
        let live: Vec<String> = self.runners.keys().cloned().collect();
        for thread in live {
            self.refresh_instructions(&thread);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_at(home: &Path) -> Engine {
        let paths = Paths::at(home.to_path_buf());
        paths.ensure().unwrap();
        let (inbox, _) = mpsc::unbounded_channel();
        Engine::load(paths, inbox).unwrap()
    }

    // (The commands' list reads the home folder's Codex prompts, so it is
    // tried in `octet-cli`'s tests, with a scratch home.)
    #[tokio::test]
    async fn only_the_library_requests_change_what_was_removed() {
        let home = std::env::temp_dir().join(format!("octet-library-engine-{}", octet_core::new_id()));
        let mut engine = engine_at(&home);
        engine.library_delete(LibraryKind::Agent, "planner", None).unwrap();
        engine.library_delete(LibraryKind::Skill, "tdd", None).unwrap();
        assert!(engine.settings.removed_builtins.agents.contains("planner"));
        assert!(engine.agents(None).iter().all(|agent| agent.name != "planner"));
        assert!(engine.skill_list(None).iter().all(|skill| skill.name != "tdd"));

        // A window sends back an older copy of the settings, or one with a
        // list of its own: the list stays as the library requests left it.
        let older = Settings { failover: true, ..Settings::default() };
        engine.set_settings(older).unwrap();
        assert!(engine.settings.failover);
        let mut other = engine.settings.clone();
        other.removed_builtins.agents.insert("debugger".into());
        other.removed_builtins.skills.clear();
        let Response::Settings(answered) = engine.set_settings(other).unwrap() else { panic!() };
        assert_eq!(answered.removed_builtins.agents.iter().collect::<Vec<_>>(), ["planner"]);
        assert_eq!(answered.removed_builtins.skills.iter().collect::<Vec<_>>(), ["tdd"]);

        // Kept when the engine starts again.
        drop(engine);
        let mut engine = engine_at(&home);
        assert!(engine.settings.removed_builtins.agents.contains("planner"));
        assert!(engine.agents(None).iter().all(|agent| agent.name != "planner"));

        // Changing one of Octet's own, then the lists.
        let Response::LibraryItem(item) =
            engine.library_save(LibraryKind::Skill, "debug", None, false, "Mine.", "My way.", None).unwrap()
        else {
            panic!()
        };
        assert!(item.builtin && item.changed);
        let debug = engine.skill_list(None).into_iter().find(|skill| skill.name == "debug").unwrap();
        assert_eq!((debug.source.as_str(), debug.builtin, debug.changed), ("user", true, true));

        engine.library_restore(LibraryKind::Agent, None).unwrap();
        assert!(engine.settings.removed_builtins.agents.is_empty());
        assert!(engine.settings.removed_builtins.skills.contains("tdd"));
        drop(engine);
        let _ = std::fs::remove_dir_all(&home);
    }
}
