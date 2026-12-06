//! What the commands use, filled once the program has started.
//!
//! Tauri builds the window of the config before it runs the setup hook
//! (`start`), so the page can call a command before the program is there.
//! The holder is registered on the builder, before any window exists; `start`
//! fills it. A command that arrives early waits for it: no panic, no "not
//! managed", no error to the page. A start that failed is said in one plain
//! sentence instead of leaving the command waiting for ever.

use std::sync::OnceLock;

use tokio::sync::Notify;

/// What a waiting command is told when the program could not start.
pub(crate) fn could_not_start(why: &str) -> String {
    format!("Octet could not start on this phone: {why}")
}

pub(crate) struct Started<T> {
    value: OnceLock<Result<T, String>>,
    filled: Notify,
}

impl<T> Default for Started<T> {
    fn default() -> Self {
        Self { value: OnceLock::new(), filled: Notify::new() }
    }
}

impl<T> Started<T> {
    /// The program has started (`Ok`), or could not (`Err`, the reason). Only
    /// the first filling counts.
    pub(crate) fn fill(&self, value: Result<T, String>) {
        let _ = self.value.set(value.map_err(|why| could_not_start(&why)));
        self.filled.notify_waiters();
    }

    /// What the program holds, waiting until it has started.
    pub(crate) async fn get(&self) -> Result<&T, String> {
        loop {
            let filled = self.filled.notified();
            tokio::pin!(filled);
            // Listening before looking: a filling in between is not missed.
            filled.as_mut().enable();
            if let Some(value) = self.value.get() {
                return value.as_ref().map_err(Clone::clone);
            }
            filled.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn asked_before_it_is_filled_it_waits_and_then_answers() {
        let started = Arc::new(Started::<u32>::default());
        let asking = tokio::spawn({
            let started = started.clone();
            async move { started.get().await.copied() }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!asking.is_finished(), "it answered before the program had started");
        started.fill(Ok(7));
        let answer = tokio::time::timeout(Duration::from_secs(5), asking).await.expect("it never answered");
        assert_eq!(answer.unwrap(), Ok(7));
    }

    #[tokio::test]
    async fn filled_first_it_answers_at_once() {
        let started = Started::<u32>::default();
        started.fill(Ok(3));
        let answer = tokio::time::timeout(Duration::from_millis(50), started.get()).await.expect("it waited");
        assert_eq!(answer.copied(), Ok(3));
        // A second filling changes nothing.
        started.fill(Ok(4));
        assert_eq!(started.get().await.copied(), Ok(3));
    }

    #[tokio::test]
    async fn a_start_that_failed_gives_the_sentence_to_everyone_waiting() {
        let started = Arc::new(Started::<u32>::default());
        let waiting: Vec<_> = (0..3)
            .map(|_| {
                let started = started.clone();
                tokio::spawn(async move { started.get().await.copied() })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(50)).await;
        started.fill(Err("no folder for its data".into()));
        for one in waiting {
            let answer = tokio::time::timeout(Duration::from_secs(5), one).await.expect("it hung");
            assert_eq!(
                answer.unwrap(),
                Err("Octet could not start on this phone: no folder for its data".to_string())
            );
        }
        // And one that asks afterwards.
        assert_eq!(started.get().await.copied(), Err(could_not_start("no folder for its data")));
    }
}
