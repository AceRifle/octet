//! Pop-up lists: the model switcher, the account picker, the permission
//! picker, and the lists of profiles, settings and agents.

use octet_core::model::{PermissionMode, Target};

pub struct Menu {
    pub title: String,
    pub hint: String,
    pub rows: Vec<Row>,
    pub selected: usize,
}

pub struct Row {
    pub label: String,
    pub detail: String,
    pub mark: Mark,
    /// `None` for a heading that cannot be picked.
    pub choice: Option<Choice>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    None,
    /// What is in use right now.
    Current,
    On,
    Off,
}

/// What picking a row does. The model switcher carries the target being put
/// together from step to step: model, then effort, then options.
#[derive(Clone)]
pub enum Choice {
    Model(Target),
    Effort(Target),
    ToggleOption(Target, String),
    Apply(Target),
    Account(String),
    AddAccount(String),
    Permission(PermissionMode),
    /// Follow the Model Profile with this name.
    Profile(String),
    /// Flip one of Octet's switches, by its name.
    ToggleSetting(&'static str),
    /// Switch a skill on or off, by its name.
    ToggleSkill(String),
    /// Put the start of a command in the typing box for the user to finish.
    Prefill(String),
    /// Go back to before the message stored at `seq`; what goes back (the
    /// files too, or the conversation only) is asked next. `files` says
    /// whether the files can be put back at all.
    RewindTo {
        seq: u64,
        text: String,
        files: bool,
    },
    /// Go back to before the message stored at `seq`, and put its text back
    /// in the typing box.
    Rewind {
        seq: u64,
        text: String,
        files: bool,
    },
    /// A row that is only there to be read; picking it closes the list.
    Nothing,
    /// Open the thread with this id (a search result).
    OpenThread(String),
    /// Bring in a chat of Claude Code (`claude`) or Codex (`codex`).
    ImportChat {
        source: String,
        id: String,
    },
}

impl Row {
    pub fn heading(label: impl Into<String>) -> Self {
        Self { label: label.into(), detail: String::new(), mark: Mark::None, choice: None }
    }

    pub fn new(label: impl Into<String>, detail: impl Into<String>, mark: Mark, choice: Choice) -> Self {
        Self { label: label.into(), detail: detail.into(), mark, choice: Some(choice) }
    }
}

impl Menu {
    /// `preferred` is the row to start on; the first row that can be picked
    /// is used when it cannot.
    pub fn new(
        title: impl Into<String>,
        hint: impl Into<String>,
        rows: Vec<Row>,
        preferred: Option<usize>,
    ) -> Self {
        let first = rows.iter().position(|row| row.choice.is_some()).unwrap_or(0);
        let selected = preferred.filter(|index| rows.get(*index).is_some_and(|row| row.choice.is_some()));
        Self { title: title.into(), hint: hint.into(), rows, selected: selected.unwrap_or(first) }
    }

    /// Move the selection, skipping headings and stopping at the ends.
    pub fn step(&mut self, down: bool) {
        let mut index = self.selected;
        loop {
            let next = if down { index + 1 } else { index.wrapping_sub(1) };
            let Some(row) = self.rows.get(next) else { return };
            index = next;
            if row.choice.is_some() {
                self.selected = index;
                return;
            }
        }
    }

    pub fn jump(&mut self, to_end: bool) {
        let mut picks = self.rows.iter().enumerate().filter(|(_, row)| row.choice.is_some()).map(|(i, _)| i);
        if let Some(index) = if to_end { picks.next_back() } else { picks.next() } {
            self.selected = index;
        }
    }

    pub fn choice(&self) -> Option<Choice> {
        self.rows.get(self.selected).and_then(|row| row.choice.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> Menu {
        let pick = |name: &str| Row::new(name, "", Mark::None, Choice::Account(name.into()));
        Menu::new(
            "t",
            "",
            vec![Row::heading("A"), pick("one"), Row::heading("B"), pick("two"), pick("three")],
            None,
        )
    }

    #[test]
    fn selection_skips_headings_and_stops_at_the_ends() {
        let mut menu = menu();
        assert_eq!(menu.selected, 1);
        menu.step(false);
        assert_eq!(menu.selected, 1);
        menu.step(true);
        assert_eq!(menu.selected, 3);
        menu.step(true);
        menu.step(true);
        assert_eq!(menu.selected, 4);
        menu.jump(false);
        assert_eq!(menu.selected, 1);
        menu.jump(true);
        assert_eq!(menu.selected, 4);
    }
}
