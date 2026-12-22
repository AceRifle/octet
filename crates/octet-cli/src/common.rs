//! Helpers shared by the commands and the terminal UI.

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use octet_core::model::{Account, AccountSpend, ThreadMeta, ThreadStatus};
use octet_core::proto::ThreadSnapshot;
pub use octet_routing::resolve::resolve_target;

/// What a thread's line names as its project: the folder's name, or
/// "No project" for a thread started without one (its own empty folder is
/// not a project).
pub fn project_word(meta: &ThreadMeta) -> String {
    if meta.no_project {
        return "No project".to_string();
    }
    meta.project_dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The short form of an id shown in lists. Ids start with a timestamp, so
/// the end is what tells two of them apart.
pub fn short_id(id: &str) -> &str {
    &id[id.len().saturating_sub(8)..]
}

/// Find a thread by its id, the short form of it, or its exact title.
pub fn find_thread<'a>(threads: &'a [ThreadSnapshot], wanted: &str) -> Result<&'a ThreadSnapshot> {
    let wanted = wanted.trim();
    let matches: Vec<&ThreadSnapshot> = threads
        .iter()
        .filter(|thread| {
            thread.meta.id == wanted
                || (wanted.len() >= 4
                    && (thread.meta.id.ends_with(wanted) || thread.meta.id.starts_with(wanted)))
                || thread.meta.title.eq_ignore_ascii_case(wanted)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("No thread matches `{wanted}`. See them with: octet threads"),
        _ => bail!("More than one thread matches `{wanted}`. Use the id from: octet threads"),
    }
}

/// Find an account by its name, id, or the short form of its id.
pub fn find_account<'a>(accounts: &'a [Account], wanted: &str) -> Result<&'a Account> {
    let wanted = wanted.trim();
    let matches: Vec<&Account> = accounts
        .iter()
        .filter(|account| {
            account.id == wanted
                || (wanted.len() >= 4 && account.id.ends_with(wanted))
                || account.label.eq_ignore_ascii_case(wanted)
                || account.identity.as_deref().is_some_and(|identity| {
                    identity.split_whitespace().next().is_some_and(|who| who.eq_ignore_ascii_case(wanted))
                })
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("No account matches `{wanted}`. See them with: octet account list"),
        _ => bail!("More than one account matches `{wanted}`. Use the id from: octet account list"),
    }
}

pub fn status_word(status: ThreadStatus) -> &'static str {
    match status {
        ThreadStatus::Idle => "idle",
        ThreadStatus::Running => "working",
        ThreadStatus::WaitingApproval => "needs you",
        ThreadStatus::Error => "error",
    }
}

/// `3m ago`, `2h ago`, `5d ago`.
pub fn ago(when: DateTime<Utc>) -> String {
    let seconds = (Utc::now() - when).num_seconds().max(0);
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86_399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

/// `in 2h 5m`, or `now` when the moment has passed.
pub fn until(when: DateTime<Utc>) -> String {
    let minutes = (when - Utc::now()).num_minutes();
    match minutes {
        i64::MIN..=0 => "now".to_string(),
        1..=59 => format!("in {minutes}m"),
        60..=1439 => format!("in {}h {}m", minutes / 60, minutes % 60),
        _ => format!("in {}d", minutes / 1440),
    }
}

/// Convert a provider's used percentage (0–100) into remaining percentage (0–100).
pub fn remaining_percent(used_percent: f64) -> f64 {
    (100.0 - used_percent).clamp(0.0, 100.0)
}

/// Format a monetary amount with its currency symbol, matching Desktop `costText`:
/// `"USD"` (or empty) -> `$`, `"CNY"` -> `¥`, other codes -> `"<CODE> "`.
/// Positive values under `0.01` render as `<$0.01` (with the currency prefix).
pub fn format_money(amount: f64, currency: &str) -> String {
    let value = if amount.is_finite() { amount.max(0.0) } else { 0.0 };
    let code = currency.trim().to_ascii_uppercase();
    let prefix = match code.as_str() {
        "" | "USD" => "$".to_string(),
        "CNY" => "¥".to_string(),
        other => format!("{other} "),
    };
    if value > 0.0 && value < 0.01 {
        format!("<{prefix}0.01")
    } else {
        format!("{prefix}{value:.2}")
    }
}

/// One API-key account's spend or balance in plain words:
/// - `used` + `limit > 0` -> `"Used $12.34 / $50.00"`
/// - `used` only -> `"Used $12.34"`
/// - `remaining` only -> `"$42.50 left"`
pub fn spend_summary(spend: &AccountSpend) -> Option<String> {
    let used = spend.used.filter(|v| v.is_finite() && *v >= 0.0);
    let limit = spend.limit.filter(|v| v.is_finite() && *v > 0.0);
    let remaining = spend.remaining.filter(|v| v.is_finite() && *v >= 0.0);
    match (used, limit, remaining) {
        (Some(u), Some(l), _) => {
            Some(format!("Used {} / {}", format_money(u, &spend.currency), format_money(l, &spend.currency),))
        }
        (Some(u), None, _) => Some(format!("Used {}", format_money(u, &spend.currency))),
        (None, _, Some(r)) => Some(format!("{} left", format_money(r, &spend.currency))),
        (None, _, None) => None,
    }
}

/// One account's usage in a few words, e.g. `5 hour 58% left · weekly 90% left`.
pub fn usage_summary(account: &Account) -> String {
    if account.paused {
        return "set aside (not used until you resume it)".to_string();
    }
    if account.signed_out {
        return "signed out — sign in again".to_string();
    }
    let now = Utc::now();
    if let Some(until_time) = account.exhausted_until.filter(|until_time| *until_time > now) {
        return format!("limit reached, back {}", until(until_time));
    }
    let parts: Vec<String> = account
        .usage
        .iter()
        .filter(|window| !window.resets_at.is_some_and(|at| at <= now))
        .map(|window| match window.used_percent {
            Some(used) => format!("{} {:.0}% left", window.name, remaining_percent(used).round()),
            None => window.name.clone(),
        })
        .collect();
    if !parts.is_empty() {
        parts.join(" · ")
    } else if let Some(spend) = account.spend.as_ref().and_then(spend_summary) {
        spend
    } else if account.usage_check_failed {
        "no answer to the last check".to_string()
    } else {
        "no usage reported yet".to_string()
    }
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use octet_core::model::{AccountKind, RateWindow};

    use super::*;

    fn sample_account() -> Account {
        Account {
            id: "acc-1".into(),
            provider: "claude".into(),
            kind: AccountKind::Subscription,
            label: "Work".into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until: None,
            limit_resets_at: None,
            paused: false,
            base_url: None,
            created_at: Utc::now(),
            sharing: None,
            usage_checked_at: None,
            usage_check: false,
            plan: None,
            spend: None,
            signed_out: false,
            usage_check_failed: false,
        }
    }

    #[test]
    fn short_ids_are_the_tail() {
        assert_eq!(short_id("0123456789abcdef"), "89abcdef");
        assert_eq!(short_id("abc"), "abc");
    }

    #[test]
    fn remaining_percent_clamps_and_inverts() {
        assert_eq!(remaining_percent(0.0), 100.0);
        assert_eq!(remaining_percent(22.0), 78.0);
        assert_eq!(remaining_percent(100.0), 0.0);
        assert_eq!(remaining_percent(7.5), 92.5);
        assert_eq!(remaining_percent(7.5).round(), 93.0);
        assert_eq!(remaining_percent(-15.0), 100.0);
        assert_eq!(remaining_percent(130.0), 0.0);
    }

    #[test]
    fn format_money_handles_currencies_and_tiny_values() {
        assert_eq!(format_money(12.5, "USD"), "$12.50");
        assert_eq!(format_money(12.5, ""), "$12.50");
        assert_eq!(format_money(42.0, "cny"), "¥42.00");
        assert_eq!(format_money(9.99, "eur"), "EUR 9.99");
        assert_eq!(format_money(0.0, "USD"), "$0.00");
        assert_eq!(format_money(0.004, "USD"), "<$0.01");
        assert_eq!(format_money(0.004, "CNY"), "<¥0.01");
        assert_eq!(format_money(0.004, "EUR"), "<EUR 0.01");
        assert_eq!(format_money(-5.0, "USD"), "$0.00");
        assert_eq!(format_money(f64::NAN, "USD"), "$0.00");
    }

    #[test]
    fn spend_summary_formats_known_fields() {
        let used_and_limit = AccountSpend {
            used: Some(12.34),
            limit: Some(50.0),
            remaining: Some(37.66),
            currency: "USD".into(),
            period: None,
        };
        assert_eq!(spend_summary(&used_and_limit).as_deref(), Some("Used $12.34 / $50.00"));

        let used_only = AccountSpend {
            used: Some(12.34),
            limit: None,
            remaining: None,
            currency: String::new(),
            period: None,
        };
        assert_eq!(spend_summary(&used_only).as_deref(), Some("Used $12.34"));

        let remaining_only = AccountSpend {
            used: None,
            limit: None,
            remaining: Some(42.5),
            currency: "CNY".into(),
            period: None,
        };
        assert_eq!(spend_summary(&remaining_only).as_deref(), Some("¥42.50 left"));

        let empty = AccountSpend {
            used: None,
            limit: Some(0.0),
            remaining: None,
            currency: "USD".into(),
            period: None,
        };
        assert_eq!(spend_summary(&empty), None);
    }

    #[test]
    fn usage_summary_shows_remaining_skips_stale_and_falls_back_to_spend() {
        let now = Utc::now();

        let mut account = sample_account();
        assert_eq!(usage_summary(&account), "no usage reported yet");

        account.usage = vec![
            RateWindow {
                name: "5 hour".into(),
                used_percent: Some(22.0),
                resets_at: Some(now + Duration::hours(2)),
            },
            RateWindow {
                name: "stale".into(),
                used_percent: Some(90.0),
                resets_at: Some(now - Duration::minutes(5)),
            },
            RateWindow { name: "weekly".into(), used_percent: Some(7.5), resets_at: None },
        ];
        assert_eq!(usage_summary(&account), "5 hour 78% left · weekly 93% left");

        // All windows stale -> falls back to API-key spend if present.
        account.usage = vec![RateWindow {
            name: "5 hour".into(),
            used_percent: Some(50.0),
            resets_at: Some(now - Duration::seconds(1)),
        }];
        account.spend = Some(AccountSpend {
            used: Some(4.25),
            limit: Some(20.0),
            remaining: None,
            currency: "USD".into(),
            period: Some("monthly".into()),
        });
        assert_eq!(usage_summary(&account), "Used $4.25 / $20.00");

        // No windows, no spend -> fallback message.
        account.usage.clear();
        account.spend = None;
        assert_eq!(usage_summary(&account), "no usage reported yet");
    }

    #[test]
    fn usage_summary_reports_failed_check_only_without_windows_or_spend() {
        let mut account = sample_account();
        account.usage_check_failed = true;
        assert_eq!(usage_summary(&account), "no answer to the last check");

        // Old usage windows are still worth showing.
        account.usage = vec![RateWindow { name: "5 hour".into(), used_percent: Some(25.0), resets_at: None }];
        assert_eq!(usage_summary(&account), "5 hour 75% left");

        // Signed-out takes precedence over usage_check_failed.
        account.usage.clear();
        account.signed_out = true;
        assert_eq!(usage_summary(&account), "signed out — sign in again");
    }
}
