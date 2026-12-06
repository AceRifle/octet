//! Telling the user about things that happen while they look elsewhere.

use super::*;

impl Engine {
    /// Tell every window, and the desktop, when notifications are on.
    pub(super) fn alert(&self, thread: Option<&str>, title: &str, text: &str) {
        if !self.settings.notifications {
            return;
        }
        self.broadcast(&Notification::Alert {
            thread: thread.map(str::to_string),
            title: title.to_string(),
            text: text.to_string(),
        });
        crate::notify::show(title, text);
    }

    pub(super) fn approval_wanted(&mut self, thread: &str, summary: &str) {
        // It will wait for as long as nobody looks: that is something to look at.
        self.ended_unwatched(thread);
        let Some(snapshot) = self.threads.get(thread) else { return };
        self.hook(hooks::APPROVAL_NEEDED, thread, summary);
        self.alert(Some(thread), &format!("Needs your answer: {}", snapshot.meta.title), summary);
    }

    pub(super) fn turn_ended(&mut self, thread: &str, stop: StopReason) {
        // What its project has to merge may have changed (`project_merge`).
        self.project_work_changed_for(thread);
        let started = self.turn_started.remove(thread);
        let already_told = self.out_of_usage.remove(thread).is_some();
        // Nobody saw it end: it goes on the list of things to look at. And
        // what an automation did by itself is always worth telling.
        let unattended = self.ended_unwatched(thread);
        let Some(snapshot) = self.threads.get(thread) else { return };
        // A sub-agent reports to the thread that started it, not to the user.
        if snapshot.meta.parent.is_some() {
            return;
        }
        let title = snapshot.meta.title.clone();
        // The user's hooks hear of every turn that ends, whether or not it
        // is worth an alert.
        match stop {
            StopReason::Completed => {
                self.hook(hooks::THREAD_FINISHED, thread, "The AI is done and waiting for you.")
            }
            StopReason::Failed if !already_told => {
                self.hook(hooks::THREAD_FAILED, thread, "The thread stopped with a problem.")
            }
            _ => {}
        }
        match stop {
            StopReason::Failed if !already_told => self.alert(
                Some(thread),
                &format!("Stopped with a problem: {title}"),
                "Open the thread to see why.",
            ),
            // More queued messages means it is not done yet; a quick answer
            // was probably watched as it came.
            StopReason::Completed
                if snapshot.queue.is_empty()
                    && (unattended || started.is_some_and(|at| at.elapsed() >= self.alert_after)) =>
            {
                self.alert(Some(thread), &format!("Finished: {title}"), "The AI is done and waiting for you.")
            }
            _ => {}
        }
    }
}
