//! Reading an account's limits without a thread (`Request::UsageCheck`).
//!
//! For subscriptions, only the vendor's own program is asked, started for
//! nothing else and ended afterwards, the way the model list and the signed-in
//! name are asked: Codex's `account/rateLimits/read` (documented), Claude
//! Code's `initialize` and `get_usage` control requests (undocumented; tried
//! against Claude Code 2.1.339: never signed in and expired/refused-renewal
//! logins both answer `initialize` with `account.tokenSource: "none"` →
//! [`Reading::SignedOut`] without asking `get_usage`; a login refused by the
//! service but not yet expired locally names `subscriptionType` with no
//! `tokenSource` and `rate_limits: null` → `None`; a healthy login returns its
//! `rate_limits` windows), and Antigravity's own status line (`agy --settings`,
//! stage 12; see `agy_status`). No message is sent to a model and no login,
//! token or cookie is read. For API keys, providers with a documented
//! read-only key/balance endpoint (`openrouter`, `moonshot-api`) are asked
//! over HTTP using that account's key (`api::spend`).

use std::path::Path;

use octet_core::event::EventKind;
use octet_core::model::{AccountKind, AccountSpend, RateWindow};
use octet_core::paths::Paths;

use crate::provider::{ANTIGRAVITY, CLAUDE, CODEX};
use crate::ApiAccess;

/// What a usage or spend check returned for an account.
#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    RateLimit {
        windows: Vec<RateWindow>,
        limited: bool,
    },
    UsageWindows {
        windows: Vec<RateWindow>,
    },
    Spend(AccountSpend),
    /// The program answered that nobody is signed in to this account's profile.
    SignedOut,
}

/// Whether the limits or spend of an account of this provider and kind can be
/// read without a thread: a Claude Code or Codex subscription, an Antigravity
/// subscription when its program is known to take a status line for one
/// session (`agy_status::offered`; not known yet counts as no), or an
/// `openrouter` / `moonshot-api` API key.
pub fn can_check(provider: &str, kind: AccountKind) -> bool {
    match kind {
        AccountKind::Subscription => {
            provider == CLAUDE.id
                || provider == CODEX.id
                || (provider == ANTIGRAVITY.id && crate::agy_status::offered() == Some(true))
        }
        AccountKind::ApiKey => provider == "openrouter" || provider == "moonshot-api",
    }
}

/// Ask the account's program (or spend endpoint for supported API keys) for
/// its current limits or balance. `None` when it could not be asked, refused,
/// or had nothing to show. Dropping the future ends any started program.
pub async fn check_reading(
    provider: &str,
    profile_dir: Option<&Path>,
    api: Option<&ApiAccess>,
    paths: &Paths,
) -> Option<Reading> {
    if provider == CODEX.id {
        crate::codex::limits_now(profile_dir).await
    } else if provider == CLAUDE.id {
        crate::claude::usage_now(profile_dir).await
    } else if provider == ANTIGRAVITY.id {
        crate::agy_status::read_reading(paths).await
    } else if matches!(provider, "openrouter" | "moonshot-api") {
        crate::api::spend::check(provider, api?).await.map(Reading::Spend)
    } else {
        None
    }
}

/// Ask the account's program for its limits now: Codex's as during a
/// thread (`EventKind::RateLimit`, which may say the limit is reached),
/// Claude Code's as after a turn and Antigravity's status line
/// (`EventKind::UsageWindows`, shown only). `None` when it could not be
/// asked, refused, or had nothing to show. Dropping the future ends the
/// program and what it started.
pub async fn check(provider: &str, profile_dir: Option<&Path>, paths: &Paths) -> Option<EventKind> {
    match check_reading(provider, profile_dir, None, paths).await? {
        Reading::RateLimit { windows, limited } => Some(EventKind::RateLimit { windows, limited }),
        Reading::UsageWindows { windows } => Some(EventKind::UsageWindows { windows }),
        Reading::Spend(_) | Reading::SignedOut => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_subscriptions_and_spend_api_keys_can_be_checked() {
        assert!(can_check("claude", AccountKind::Subscription));
        assert!(can_check("codex", AccountKind::Subscription));
        assert!(!can_check("claude", AccountKind::ApiKey));
        assert!(!can_check("openai", AccountKind::ApiKey));
        assert!(!can_check("openai-api", AccountKind::ApiKey));
        assert!(!can_check("anthropic-api", AccountKind::ApiKey));
        assert!(!can_check("cursor", AccountKind::Subscription));
        // Antigravity only once its help was read (never here).
        assert_eq!(
            can_check("antigravity", AccountKind::Subscription),
            crate::agy_status::offered() == Some(true)
        );
        assert!(!can_check("antigravity", AccountKind::ApiKey));
        // API-key providers with read-only balance/key endpoints.
        assert!(can_check("openrouter", AccountKind::ApiKey));
        assert!(can_check("moonshot-api", AccountKind::ApiKey));
        assert!(!can_check("openrouter", AccountKind::Subscription));
        assert!(!can_check("moonshot-api", AccountKind::Subscription));
    }
}
