//! `/automations`: what Octet does by itself on a schedule, when each runs
//! next, and the threads that are waiting to be looked at.

use super::*;
use crate::automation::{inbox, last_words, next_words, schedule_words};

impl App {
    pub(super) async fn open_automations_menu(&mut self) -> Result<()> {
        let automations = self.client.automations().await?;
        let waiting = inbox(&self.threads);
        if automations.is_empty() && waiting.is_empty() {
            self.say(
                "No automations yet. Create one in a terminal: \
                 octet automation add --name \"Morning summary\" --at 09:00 -- <what to do>",
            );
            return Ok(());
        }
        let mut rows = Vec::new();
        for automation in &automations {
            let mut detail = format!("{} · {}", schedule_words(&automation.schedule), next_words(automation));
            if let Some(last) = last_words(automation) {
                detail.push_str(&format!(" · {last}"));
            }
            let mark = if automation.enabled { Mark::On } else { Mark::Off };
            // Enter goes to what its latest run did, when there is one.
            let choice = match &automation.last_thread {
                Some(thread) => Choice::OpenThread(thread.clone()),
                None => Choice::Nothing,
            };
            rows.push(Row::new(automation.name.clone(), detail, mark, choice));
        }
        if !waiting.is_empty() {
            rows.push(Row::heading("To look at"));
        }
        for thread in waiting {
            let detail = ago(thread.meta.updated_at);
            rows.push(Row::new(
                thread.meta.title.clone(),
                detail,
                Mark::None,
                Choice::OpenThread(thread.meta.id.clone()),
            ));
        }
        let hint = "↑↓ move · Enter open the latest run · Esc close · change them with: octet automation";
        self.menu = Some(Menu::new("Automations", hint, rows, None));
        Ok(())
    }
}
