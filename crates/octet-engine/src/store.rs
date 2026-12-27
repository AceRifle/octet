//! What the engine remembers between runs: threads, accounts and settings.
//!
//! A small SQLite file. Only the engine writes it. Each row is a JSON
//! document, so new fields can be added without a migration; conversations
//! themselves live in the per-thread event logs, not here.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use octet_core::model::{Account, ThreadDraft};
use octet_core::proto::ThreadSnapshot;
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;

pub struct Store {
    db: Connection,
}

/// One finished turn, as the `usage` table keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageRow {
    /// When the turn finished.
    pub ts: DateTime<Utc>,
    pub thread: String,
    pub provider: String,
    pub model: String,
    pub account: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// What the vendor said the turn cost, when it said.
    pub cost_usd: Option<f64>,
}

/// A moment as the `usage` table writes it: always the same width, so that
/// the text sorts the way the moments do.
fn stamp(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL keeps the file consistent if the engine is killed mid-write.
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS threads  (id  TEXT PRIMARY KEY, data  TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS accounts (id  TEXT PRIMARY KEY, data  TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS usage (
                 id INTEGER PRIMARY KEY, ts TEXT, thread TEXT, provider TEXT, model TEXT, account TEXT,
                 input_tokens INTEGER, output_tokens INTEGER, cost_usd REAL NULL);
             CREATE INDEX IF NOT EXISTS usage_by_thread ON usage (thread, ts);
             CREATE INDEX IF NOT EXISTS usage_by_time   ON usage (ts);
             CREATE TABLE IF NOT EXISTS requests (
                 id INTEGER PRIMARY KEY, scope TEXT NOT NULL, request_id TEXT NOT NULL,
                 fingerprint TEXT NOT NULL, answer TEXT NULL, UNIQUE (scope, request_id));
             CREATE TABLE IF NOT EXISTS thread_drafts (
                 thread_id TEXT PRIMARY KEY, text TEXT NOT NULL, updated_at TEXT NOT NULL);",
        )?;
        Ok(Self { db })
    }

    // ───────────────────────── usage ─────────────────────────

    /// Write down finished turns. A turn that is already there is not
    /// written twice, so the same turns can be handed in again without harm.
    /// It is already there when the same thread has a turn at that moment,
    /// or when another thread has one at that moment on the same model with
    /// the same token counts: a fork's log carries copies of the turns of
    /// the thread it came from, and those were used only once.
    pub fn add_usage(&self, turns: &[UsageRow]) -> Result<()> {
        let all = self.db.unchecked_transaction()?;
        {
            let mut insert = all.prepare_cached(
                "INSERT INTO usage (ts, thread, provider, model, account, input_tokens, output_tokens, cost_usd)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
                 WHERE NOT EXISTS (
                     SELECT 1 FROM usage WHERE ts = ?1 AND (thread = ?2 OR (
                         provider = ?3 AND model = ?4 AND input_tokens = ?6 AND output_tokens = ?7)))",
            )?;
            for turn in turns {
                insert.execute(params![
                    stamp(turn.ts),
                    turn.thread,
                    turn.provider,
                    turn.model,
                    turn.account,
                    turn.input_tokens as i64,
                    turn.output_tokens as i64,
                    turn.cost_usd,
                ])?;
            }
        }
        all.commit()?;
        Ok(())
    }

    /// When the newest turn that was written down finished. `None` when
    /// there is none yet.
    pub fn usage_latest(&self) -> Option<DateTime<Utc>> {
        let newest: Option<String> =
            self.db.query_row("SELECT MAX(ts) FROM usage", [], |row| row.get(0)).ok().flatten();
        DateTime::parse_from_rfc3339(&newest?).ok().map(|ts| ts.with_timezone(&Utc))
    }

    /// The turns that finished at `since` or later, oldest first.
    pub fn usage_since(&self, since: DateTime<Utc>) -> Result<Vec<UsageRow>> {
        let mut statement = self.db.prepare_cached(
            "SELECT ts, thread, provider, model, account, input_tokens, output_tokens, cost_usd
             FROM usage WHERE ts >= ?1 ORDER BY ts, id",
        )?;
        let rows = statement.query_map(params![stamp(since)], |row| {
            Ok((
                row.get::<_, String>(0)?,
                UsageRow {
                    ts: DateTime::<Utc>::MIN_UTC,
                    thread: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    provider: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    model: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    account: row.get(4)?,
                    input_tokens: row.get::<_, Option<i64>>(5)?.unwrap_or(0).max(0) as u64,
                    output_tokens: row.get::<_, Option<i64>>(6)?.unwrap_or(0).max(0) as u64,
                    cost_usd: row.get(7)?,
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (ts, mut turn) = row?;
            // A row whose time cannot be read is left out, not fatal.
            if let Ok(ts) = DateTime::parse_from_rfc3339(&ts) {
                turn.ts = ts.with_timezone(&Utc);
                out.push(turn);
            }
        }
        Ok(out)
    }

    /// Total tracked spend per account in USD across finished turns.
    pub fn account_costs_usd(&self) -> Result<HashMap<String, f64>> {
        let mut statement = self.db.prepare_cached(
            "SELECT account, SUM(cost_usd) FROM usage
             WHERE account IS NOT NULL AND cost_usd IS NOT NULL
             GROUP BY account",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (account, total) = row?;
            if total.is_finite() && total >= 0.0 {
                out.insert(account, total);
            }
        }
        Ok(out)
    }

    // ───────────────────────── requests that may be repeated ─────────────────────────

    /// The named requests remembered for a scope (a thread's id, or
    /// nothing for the engine as a whole), oldest first: the name, what
    /// the request was (as a fingerprint), and the answer it was given.
    /// No answer: it was still being done when the engine stopped.
    pub fn requests(&self, scope: &str) -> Result<Vec<(String, String, Option<String>)>> {
        let mut statement = self.db.prepare_cached(
            "SELECT request_id, fingerprint, answer FROM requests WHERE scope = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![scope], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Write down that a named request is being done.
    pub fn begin_request(&self, scope: &str, request_id: &str, fingerprint: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO requests (scope, request_id, fingerprint) VALUES (?1, ?2, ?3)
             ON CONFLICT (scope, request_id) DO UPDATE SET fingerprint = ?3, answer = NULL",
            params![scope, request_id, fingerprint],
        )?;
        Ok(())
    }

    /// Write down the answer a named request was given.
    pub fn finish_request(&self, scope: &str, request_id: &str, answer: &str) -> Result<()> {
        self.db.execute(
            "UPDATE requests SET answer = ?3 WHERE scope = ?1 AND request_id = ?2",
            params![scope, request_id, answer],
        )?;
        Ok(())
    }

    /// Forget a named request (the oldest make way for new ones).
    pub fn forget_request(&self, scope: &str, request_id: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM requests WHERE scope = ?1 AND request_id = ?2",
            params![scope, request_id],
        )?;
        Ok(())
    }

    fn rows<T: DeserializeOwned>(&self, table: &str) -> Result<Vec<T>> {
        let mut statement = self.db.prepare(&format!("SELECT data FROM {table} ORDER BY id"))?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            // A row written by a newer version that this one cannot read is
            // left alone rather than treated as fatal.
            if let Ok(value) = serde_json::from_str(&row?) {
                out.push(value);
            }
        }
        Ok(out)
    }

    fn put<T: Serialize>(&self, table: &str, id: &str, value: &T) -> Result<()> {
        self.db.execute(
            &format!(
                "INSERT INTO {table} (id, data) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET data = ?2"
            ),
            params![id, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn threads(&self) -> Result<Vec<ThreadSnapshot>> {
        self.rows("threads")
    }

    pub fn put_thread(&self, thread: &ThreadSnapshot) -> Result<()> {
        self.put("threads", &thread.meta.id, thread)
    }

    /// Forget a thread for good: its row, its unsent draft, and the named
    /// requests remembered with it, together. The turns it used stay in
    /// `usage`: they were spent, and the history of what was spent stays true.
    pub fn delete_thread(&self, id: &str) -> Result<()> {
        let all = self.db.unchecked_transaction()?;
        all.execute("DELETE FROM threads WHERE id = ?1", params![id])?;
        all.execute("DELETE FROM requests WHERE scope = ?1", params![id])?;
        all.execute("DELETE FROM thread_drafts WHERE thread_id = ?1", params![id])?;
        all.commit()?;
        Ok(())
    }

    // ───────────────────────── synced thread drafts ─────────────────────────

    /// Read a thread's stored draft row (including an empty tombstone).
    pub fn thread_draft(&self, thread_id: &str) -> Result<Option<(String, DateTime<Utc>)>> {
        let row: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT text, updated_at FROM thread_drafts WHERE thread_id = ?1",
                params![thread_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((text, ts)) = row else { return Ok(None) };
        let Ok(parsed) = DateTime::parse_from_rfc3339(&ts) else { return Ok(None) };
        Ok(Some((text, parsed.with_timezone(&Utc))))
    }

    /// Persist a thread's unsent draft (or empty tombstone) with its timestamp.
    pub fn put_thread_draft(&self, thread_id: &str, text: &str, updated_at: DateTime<Utc>) -> Result<()> {
        let ts = updated_at.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        self.db.execute(
            "INSERT INTO thread_drafts (thread_id, text, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(thread_id) DO UPDATE SET text = ?2, updated_at = ?3",
            params![thread_id, text, ts],
        )?;
        Ok(())
    }

    /// Load all non-empty synced drafts for hydrating thread snapshots on startup.
    pub fn thread_drafts(&self) -> Result<HashMap<String, ThreadDraft>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT thread_id, text, updated_at FROM thread_drafts WHERE text != ''")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (thread_id, text, ts) = row?;
            if let Ok(parsed) = DateTime::parse_from_rfc3339(&ts) {
                out.insert(thread_id, ThreadDraft { text, updated_at: parsed.with_timezone(&Utc) });
            }
        }
        Ok(out)
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.rows("accounts")
    }

    pub fn put_account(&self, account: &Account) -> Result<()> {
        self.put("accounts", &account.id, account)
    }

    pub fn delete_account(&self, id: &str) -> Result<()> {
        self.db.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let text: Option<String> = self
            .db
            .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |row| row.get(0))
            .optional()
            .ok()
            .flatten();
        serde_json::from_str(&text?).ok()
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use octet_core::model::{AccountKind, Target, ThreadMeta};

    #[test]
    fn remembers_threads_accounts_and_settings() {
        let dir = std::env::temp_dir().join(format!("octet-store-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("octet.db");

        let thread = ThreadSnapshot {
            meta: ThreadMeta {
                id: "t1".into(),
                title: "First".into(),
                project_dir: dir.clone(),
                target: Target::new("claude", "opus"),
                account: None,
                permission: Default::default(),
                status: Default::default(),
                backend_sessions: Default::default(),
                archived: false,
                parent: None,
                profile: None,
                agent: None,
                read_only: false,
                isolation: Default::default(),
                workspace: None,
                pinned: false,
                automation: None,
                unread: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                carried_on: 0,
                waiting: None,
                title_auto: false,
                no_project: false,
                asks_question: false,
                last_stop: None,
                extra_dirs: Vec::new(),
                side_of: None,
                side_history_seq: None,
                muted: false,
                failed_over_from: None,
                last_turn_completed_at: None,
                compacting_since: None,
                remote_helpers: Vec::new(),
            },
            queue: Vec::new(),
            usage: None,
            // A held queue is still held when Octet starts again.
            queue_held: true,
            draft: None,
        };
        let account = Account {
            id: "a1".into(),
            provider: "claude".into(),
            kind: AccountKind::Subscription,
            label: "Personal".into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until: None,
            paused: false,
            base_url: None,
            created_at: Utc::now(),
            limit_resets_at: None,
            sharing: None,
            usage_checked_at: None,
            usage_check: false,
            plan: None,
            spend: None,
            signed_out: false,
            usage_check_failed: false,
        };
        {
            let store = Store::open(&path).unwrap();
            store.put_thread(&thread).unwrap();
            store.put_account(&account).unwrap();
            store.set_setting("answer", &42).unwrap();
            let mut renamed = thread.clone();
            renamed.meta.title = "Renamed".into();
            store.put_thread(&renamed).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.threads().unwrap()[0].meta.title, "Renamed");
        assert_eq!(store.accounts().unwrap(), vec![account]);
        assert_eq!(store.setting::<i32>("answer"), Some(42));
        assert_eq!(store.setting::<i32>("missing"), None);
        store.delete_account("a1").unwrap();
        assert!(store.accounts().unwrap().is_empty());
        store.delete_thread("t1").unwrap();
        assert!(store.threads().unwrap().is_empty());
    }

    #[test]
    fn remembers_named_requests_per_scope_in_order() {
        let dir = std::env::temp_dir().join(format!("octet-store-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("octet.db");
        {
            let store = Store::open(&path).unwrap();
            store.begin_request("t1", "r1", "aa").unwrap();
            store.begin_request("t1", "r2", "bb").unwrap();
            store.begin_request("", "r1", "cc").unwrap();
            store.finish_request("t1", "r1", r#"{"ok":"ok"}"#).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.requests("t1").unwrap(),
            [
                ("r1".to_string(), "aa".to_string(), Some(r#"{"ok":"ok"}"#.to_string())),
                ("r2".to_string(), "bb".to_string(), None),
            ]
        );
        assert_eq!(store.requests("").unwrap(), [("r1".to_string(), "cc".to_string(), None)]);
        store.forget_request("t1", "r1").unwrap();
        assert_eq!(store.requests("t1").unwrap().len(), 1);
        assert!(store.requests("t2").unwrap().is_empty());

        // A deleted thread takes what was remembered with it, and only that.
        store.delete_thread("t1").unwrap();
        assert!(store.requests("t1").unwrap().is_empty());
        assert_eq!(store.requests("").unwrap().len(), 1);
        // Deleting twice is deleting once.
        store.delete_thread("t1").unwrap();
    }

    #[test]
    fn remembers_finished_turns_once_each() {
        let dir = std::env::temp_dir().join(format!("octet-store-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("octet.db")).unwrap();
        assert_eq!(store.usage_latest(), None);

        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let turn = |ts: &str, thread: &str, cost| UsageRow {
            ts: at(ts),
            thread: thread.into(),
            provider: "claude".into(),
            model: "opus".into(),
            account: Some("a1".into()),
            input_tokens: 1200,
            output_tokens: 40,
            cost_usd: cost,
        };
        let turns = [
            turn("2026-03-01T10:00:00.250Z", "t1", Some(0.5)),
            turn("2026-03-02T10:00:00Z", "t1", None),
            turn("2026-03-02T11:00:00Z", "t2", None),
        ];
        store.add_usage(&turns).unwrap();
        // Handing the same turns in again changes nothing.
        store.add_usage(&turns).unwrap();
        assert_eq!(store.usage_latest(), Some(at("2026-03-02T11:00:00Z")));
        assert_eq!(store.usage_since(at("2026-01-01T00:00:00Z")).unwrap(), turns);
        // From a moment on, that moment included.
        let later = store.usage_since(at("2026-03-02T10:00:00Z")).unwrap();
        assert_eq!(later, turns[1..]);
        assert!(store.usage_since(at("2026-03-02T11:00:00.000001Z")).unwrap().is_empty());

        // A fork's log holds copies of its source's turns: the same moment,
        // model and tokens under another thread is the same turn.
        let copy = turn("2026-03-01T10:00:00.250Z", "fork", Some(0.5));
        // The same moment with other tokens, or on another model, is not.
        let mut other_tokens = copy.clone();
        other_tokens.output_tokens = 41;
        other_tokens.thread = "t3".into();
        let mut other_model = copy.clone();
        other_model.model = "sonnet".into();
        other_model.thread = "t4".into();
        // And the fork's own turns, later, count as its own.
        let own = turn("2026-03-03T09:00:00Z", "fork", None);
        store.add_usage(&[copy, other_tokens, other_model, own.clone()]).unwrap();
        let threads: Vec<String> = store
            .usage_since(at("2026-01-01T00:00:00Z"))
            .unwrap()
            .into_iter()
            .map(|turn| turn.thread)
            .collect();
        assert_eq!(threads, ["t1", "t3", "t4", "t1", "t2", "fork"]);
        assert_eq!(store.usage_latest(), Some(own.ts));
    }

    #[test]
    fn sums_tracked_costs_per_account_ignoring_missing_accounts_and_costs() {
        let dir = std::env::temp_dir().join(format!("octet-store-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("octet.db")).unwrap();

        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let turn = |ts: &str, account: Option<&str>, cost: Option<f64>| UsageRow {
            ts: at(ts),
            thread: "t1".into(),
            provider: "openai-api".into(),
            model: "gpt-5".into(),
            account: account.map(str::to_string),
            input_tokens: 100,
            output_tokens: 20,
            cost_usd: cost,
        };
        store
            .add_usage(&[
                turn("2026-03-01T10:00:00Z", Some("a1"), Some(0.25)),
                turn("2026-03-01T10:01:00Z", Some("a1"), Some(0.75)),
                turn("2026-03-01T10:02:00Z", Some("a1"), None),
                turn("2026-03-01T10:03:00Z", Some("a2"), Some(2.5)),
                turn("2026-03-01T10:04:00Z", Some("a3"), None),
                turn("2026-03-01T10:05:00Z", None, Some(9.99)),
            ])
            .unwrap();

        let costs = store.account_costs_usd().unwrap();
        assert_eq!(costs.len(), 2);
        assert_eq!(costs.get("a1"), Some(&1.0));
        assert_eq!(costs.get("a2"), Some(&2.5));
        assert!(!costs.contains_key("a3"));
    }

    #[test]
    fn remembers_thread_drafts_tombstones_and_cleans_up_on_delete() {
        let dir = std::env::temp_dir().join(format!("octet-store-drafts-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("octet.db")).unwrap();

        let t1 = Utc::now();
        store.put_thread_draft("th-1", "hello draft", t1).unwrap();
        assert_eq!(store.thread_draft("th-1").unwrap(), Some(("hello draft".into(), t1)));
        assert_eq!(
            store.thread_drafts().unwrap().get("th-1"),
            Some(&ThreadDraft { text: "hello draft".into(), updated_at: t1 })
        );

        // Empty text acts as a tombstone: kept by `thread_draft`, omitted by `thread_drafts`.
        let t2 = t1 + chrono::Duration::seconds(5);
        store.put_thread_draft("th-1", "", t2).unwrap();
        assert_eq!(store.thread_draft("th-1").unwrap(), Some((String::new(), t2)));
        assert!(!store.thread_drafts().unwrap().contains_key("th-1"));

        // Deleting a thread cleans up its draft row.
        store.delete_thread("th-1").unwrap();
        assert_eq!(store.thread_draft("th-1").unwrap(), None);
    }
}
