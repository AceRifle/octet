//! What was used, turn by turn.
//!
//! Every thread's log already says what happened (`turn_started` names the
//! model and the account, `turn_completed` the usage). The `usage` table in
//! the engine's database keeps one row per finished turn so that "what did
//! I use this month" does not mean reading every log again. The engine
//! writes a row as each turn finishes. Runners outlive the engine, so a turn
//! can finish while no engine is there to hear of it (during an update, say):
//! every engine therefore reads, when it starts and off its loop, the logs
//! that changed since the newest row it has (all of them when it has none,
//! as with a database from before usage was kept) and writes down what is
//! missing.

use chrono::{Days, TimeZone};
use octet_core::event::Usage;
use octet_core::proto::{UsageDay, UsageHistory, UsageTotal};

use super::*;
use crate::store::UsageRow;

/// The finished turns in a thread's log, undone ones included: going back
/// does not give the usage back. `target` and `account` are what the thread
/// is on now, for a turn whose start is not in the log.
fn turns_in(thread: &str, events: &[Event], target: &Target, account: Option<&str>) -> Vec<UsageRow> {
    let mut turns = Vec::new();
    // Who is doing the turn being read.
    let mut worker: Option<(Target, Option<String>)> = None;
    for event in events {
        match &event.kind {
            EventKind::TurnStarted { target, account } => worker = Some((target.clone(), account.clone())),
            EventKind::TargetChanged { target } => {
                if let Some(worker) = worker.as_mut() {
                    worker.0 = target.clone();
                }
            }
            EventKind::AccountChanged { account } => {
                if let Some(worker) = worker.as_mut() {
                    worker.1 = account.clone();
                }
            }
            EventKind::TurnCompleted { usage, .. } => {
                let (target, account) =
                    worker.take().unwrap_or_else(|| (target.clone(), account.map(str::to_string)));
                turns.push(row(thread, event.ts, &target, account, usage.as_ref()));
            }
            _ => {}
        }
    }
    turns
}

fn row(
    thread: &str,
    ts: DateTime<Utc>,
    target: &Target,
    account: Option<String>,
    usage: Option<&Usage>,
) -> UsageRow {
    UsageRow {
        ts,
        thread: thread.to_string(),
        provider: target.provider.clone(),
        model: target.model.clone(),
        account,
        input_tokens: usage.map_or(0, |usage| usage.input_tokens),
        output_tokens: usage.map_or(0, |usage| usage.output_tokens),
        cost_usd: usage.and_then(|usage| usage.cost_usd),
    }
}

/// Whether a log may hold turns that finished after `latest`: it was changed
/// after that moment. A log whose time cannot be read counts as changed, and
/// so does every log when nothing has been written down yet.
fn changed_since(log: &Path, latest: Option<DateTime<Utc>>) -> bool {
    let Some(latest) = latest else { return true };
    match std::fs::metadata(log).and_then(|about| about.modified()) {
        Ok(modified) => DateTime::<Utc>::from(modified) > latest,
        // No log at all: nothing was ever said in the thread.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

/// The turns added up per provider, model and account, largest first.
fn totals<'a>(turns: impl IntoIterator<Item = &'a UsageRow>) -> Vec<UsageTotal> {
    let mut groups: BTreeMap<(&str, &str, Option<&str>), UsageTotal> = BTreeMap::new();
    for turn in turns {
        let key = (turn.provider.as_str(), turn.model.as_str(), turn.account.as_deref());
        let total = groups.entry(key).or_insert_with(|| UsageTotal {
            provider: turn.provider.clone(),
            model: turn.model.clone(),
            account: turn.account.clone(),
            ..Default::default()
        });
        total.turns += 1;
        total.input_tokens += turn.input_tokens;
        total.output_tokens += turn.output_tokens;
        if let Some(cost) = turn.cost_usd {
            total.cost_usd = Some(total.cost_usd.unwrap_or(0.0) + cost);
        }
    }
    let mut totals: Vec<UsageTotal> = groups.into_values().collect();
    // (A stable sort: equal ones stay in the order of their names.)
    totals.sort_by_key(|total| std::cmp::Reverse((total.input_tokens + total.output_tokens, total.turns)));
    totals
}

/// The usage of the last `days` days up to `now`, today included, by the
/// days of `now`'s clock.
fn history<Tz: TimeZone>(turns: &[UsageRow], days: u32, now: &DateTime<Tz>) -> UsageHistory {
    let today = now.date_naive();
    let first = today.checked_sub_days(Days::new(u64::from(days.max(1)) - 1)).unwrap_or(today);
    let zone = now.timezone();
    let mut by_day: BTreeMap<chrono::NaiveDate, Vec<&UsageRow>> = BTreeMap::new();
    for turn in turns {
        let date = turn.ts.with_timezone(&zone).date_naive();
        if date >= first && date <= today {
            by_day.entry(date).or_default().push(turn);
        }
    }
    UsageHistory {
        totals: totals(by_day.values().flatten().copied()),
        days: by_day
            .into_iter()
            .map(|(date, turns)| UsageDay { date: date.format("%Y-%m-%d").to_string(), rows: totals(turns) })
            .collect(),
    }
}

impl Engine {
    /// A turn of `thread` finished at `ts`: write it down, on the model and
    /// account the thread is on at this moment.
    pub(super) fn record_turn(&mut self, thread: &str, ts: DateTime<Utc>, usage: Option<&Usage>) {
        let Some(meta) = self.threads.get(thread).map(|snapshot| &snapshot.meta) else { return };
        let turn = row(thread, ts, &meta.target, meta.account.clone(), usage);
        let turn_account = turn.account.clone();
        let turn_cost = turn.cost_usd;
        if let Err(err) = self.store.add_usage(&[turn]) {
            eprintln!("could not write down the usage of thread {thread}: {err:#}");
            return;
        }
        if let (Some(account_id), Some(cost)) = (turn_account, turn_cost) {
            if cost.is_finite() && cost >= 0.0 {
                if let Ok(costs) = self.store.account_costs_usd() {
                    self.account_costs = costs;
                }
                if self.accounts.iter().any(|account| {
                    account.id == account_id && account.kind == AccountKind::ApiKey && account.spend.is_none()
                }) {
                    self.accounts_changed();
                }
            }
        }
    }

    /// Write down the turns that finished while no engine was running, or
    /// before usage was kept at all: those in the logs that changed after
    /// the newest turn in the table (in every log when the table is empty).
    /// Reading logs takes a while, so that happens off the loop.
    pub(super) fn backfill_usage(&self) {
        if self.threads.is_empty() {
            return;
        }
        let latest = self.store.usage_latest();
        // Oldest thread first: a fork's log repeats the turns of the thread
        // it came from, and those belong to the thread that did them.
        let mut threads: Vec<&ThreadMeta> = self.threads.values().map(|thread| &thread.meta).collect();
        threads.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        let logs: Vec<(String, PathBuf, Target, Option<String>)> = threads
            .into_iter()
            .map(|meta| {
                (meta.id.clone(), self.paths.events_file(&meta.id), meta.target.clone(), meta.account.clone())
            })
            .collect();
        self.off_loop(
            move || {
                let mut turns = Vec::new();
                for (thread, file, target, account) in logs {
                    if !changed_since(&file, latest) {
                        continue;
                    }
                    // A log that cannot be read is left out, not fatal.
                    let events = eventlog::read(&file, 0).unwrap_or_default();
                    turns.extend(turns_in(&thread, &events, &target, account.as_deref()));
                }
                Ok(turns)
            },
            |engine, turns| {
                // Turns that finished meanwhile are in the table already;
                // they are not written a second time.
                let written = turns.and_then(|turns| engine.store.add_usage(&turns));
                match written {
                    Ok(()) => {
                        if let Ok(costs) = engine.store.account_costs_usd() {
                            engine.account_costs = costs;
                        }
                    }
                    Err(err) => {
                        eprintln!("could not fill in the usage so far: {err:#}");
                    }
                }
            },
        );
    }

    pub(super) fn usage_history(&self, days: u32) -> Result<Response> {
        // A year of days is plenty; the table is asked for a day more than
        // wanted, and the days themselves are cut by this computer's clock.
        let days = days.clamp(1, 3660);
        let now = chrono::Local::now();
        let since = now.with_timezone(&Utc) - chrono::Duration::days(i64::from(days) + 1);
        let turns = self.store.usage_since(since)?;
        Ok(Response::UsageHistory(history(&turns, days, &now)))
    }
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

    fn turn(ts: &str, provider: &str, model: &str, account: Option<&str>, cost: Option<f64>) -> UsageRow {
        UsageRow {
            ts: ts.parse().unwrap(),
            thread: "t1".into(),
            provider: provider.into(),
            model: model.into(),
            account: account.map(str::to_string),
            input_tokens: 1000,
            output_tokens: 10,
            cost_usd: cost,
        }
    }

    #[test]
    fn days_are_cut_at_midnight_by_this_computers_clock() {
        // Two hours ahead of UTC: midnight there is 22:00 UTC.
        let zone = FixedOffset::east_opt(2 * 3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 3, 10, 12, 0, 0).unwrap();
        let turns = [
            turn("2026-03-09T21:59:59Z", "claude", "opus", Some("a1"), Some(0.25)),
            turn("2026-03-09T22:00:01Z", "claude", "opus", Some("a1"), Some(0.5)),
            turn("2026-03-10T09:00:00Z", "codex", "gpt", None, None),
        ];
        let found = history(&turns, 30, &now);
        let dates: Vec<&str> = found.days.iter().map(|day| day.date.as_str()).collect();
        assert_eq!(dates, ["2026-03-09", "2026-03-10"], "oldest first, only days with usage");
        assert_eq!(found.days[0].rows.len(), 1);
        assert_eq!((found.days[0].rows[0].turns, found.days[0].rows[0].cost_usd), (1, Some(0.25)));
        let second: Vec<(&str, u64)> =
            found.days[1].rows.iter().map(|total| (total.provider.as_str(), total.turns)).collect();
        assert_eq!(second, [("claude", 1), ("codex", 1)]);

        // The same turns seen from UTC all fall on other days.
        let utc = Utc.with_ymd_and_hms(2026, 3, 10, 12, 0, 0).unwrap();
        let found = history(&turns, 30, &utc);
        assert_eq!(found.days[0].rows[0].turns, 2);
        assert_eq!(found.days[1].rows.len(), 1);

        // Only the days asked for: today alone, then today and yesterday.
        let today = history(&turns, 1, &now);
        assert_eq!(today.days.len(), 1);
        assert_eq!(today.days[0].date, "2026-03-10");
        assert_eq!(today.totals.iter().map(|total| total.turns).sum::<u64>(), 2);
        assert_eq!(history(&turns, 2, &now).days.len(), 2);
        assert_eq!(history(&turns, 0, &now).days.len(), 1, "no days at all means today");
        assert!(history(&[], 30, &now).days.is_empty());
    }

    #[test]
    fn only_logs_changed_since_the_newest_turn_are_read_again() {
        let dir = std::env::temp_dir().join(format!("octet-usage-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("events.jsonl");
        std::fs::write(&log, "{}\n").unwrap();
        let written = DateTime::<Utc>::from(std::fs::metadata(&log).unwrap().modified().unwrap());
        assert!(changed_since(&log, None), "nothing written down yet: every log");
        assert!(changed_since(&log, Some(written - chrono::Duration::seconds(5))));
        assert!(!changed_since(&log, Some(written + chrono::Duration::seconds(5))));
        assert!(!changed_since(&dir.join("none.jsonl"), Some(written)), "a thread nothing was said in");
        assert!(changed_since(&dir.join("none.jsonl"), None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn totals_add_up_per_model_and_account_largest_first() {
        let turns = [
            turn("2026-03-10T09:00:00Z", "codex", "gpt", Some("b"), None),
            turn("2026-03-10T09:01:00Z", "claude", "opus", Some("a"), Some(0.25)),
            turn("2026-03-10T09:02:00Z", "claude", "opus", Some("a"), None),
            turn("2026-03-10T09:03:00Z", "claude", "opus", None, None),
            turn("2026-03-10T09:04:00Z", "claude", "opus", Some("a"), Some(0.5)),
        ];
        let found = totals(&turns);
        let brief: Vec<_> = found
            .iter()
            .map(|total| {
                (
                    total.provider.as_str(),
                    total.account.as_deref(),
                    total.turns,
                    total.input_tokens,
                    total.output_tokens,
                    total.cost_usd,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                ("claude", Some("a"), 3, 3000, 30, Some(0.75)),
                // No turn of these said what it cost: no cost, not zero.
                ("claude", None, 1, 1000, 10, None),
                ("codex", Some("b"), 1, 1000, 10, None),
            ]
        );
    }

    #[test]
    fn every_finished_turn_in_a_log_counts_undone_ones_too() {
        let stored = |seq: u64, kind: EventKind| Event {
            seq: Some(seq),
            ts: Utc.with_ymd_and_hms(2026, 3, 10, 9, seq as u32, 0).unwrap(),
            kind,
        };
        let usage = |input| {
            Some(Usage { input_tokens: input, output_tokens: 5, cost_usd: Some(0.5), ..Default::default() })
        };
        let done = |usage| EventKind::TurnCompleted { stop: StopReason::Completed, usage };
        let opus = Target::new("claude", "opus");
        let gpt = Target::new("codex", "gpt");
        let events = vec![
            stored(1, EventKind::TurnStarted { target: opus.clone(), account: Some("a".into()) }),
            stored(2, done(usage(100))),
            // Moved to another model and account in the middle of the turn.
            stored(3, EventKind::TurnStarted { target: opus.clone(), account: Some("a".into()) }),
            stored(4, EventKind::TargetChanged { target: gpt.clone() }),
            stored(5, EventKind::AccountChanged { account: Some("b".into()) }),
            stored(6, done(usage(200))),
            stored(7, EventKind::Rewound { to_seq: 1, files: false }),
            // A turn closed without its start in the log, and without usage.
            stored(8, done(None)),
        ];
        let turns = turns_in("t9", &events, &Target::new("claude", "haiku"), Some("now"));
        let brief: Vec<_> = turns
            .iter()
            .map(|turn| {
                (
                    turn.provider.as_str(),
                    turn.model.as_str(),
                    turn.account.as_deref(),
                    turn.input_tokens,
                    turn.cost_usd,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                ("claude", "opus", Some("a"), 100, Some(0.5)),
                ("codex", "gpt", Some("b"), 200, Some(0.5)),
                ("claude", "haiku", Some("now"), 0, None),
            ]
        );
        assert!(turns.iter().all(|turn| turn.thread == "t9"));
        assert_eq!(turns[1].ts, events[5].ts);
    }
}
