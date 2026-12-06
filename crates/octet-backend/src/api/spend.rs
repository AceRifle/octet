//! Reading an API-key account's spending or remaining balance from providers
//! that expose a read-only account/key endpoint (`openrouter`, `moonshot-api`).

use std::time::Duration;

use octet_core::model::AccountSpend;
use serde_json::Value;

use super::{http, models, wire};
use crate::ApiAccess;

const SPEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Ask the provider's read-only key/balance endpoint for this account's current
/// spend or remaining balance. Returns `None` when the provider does not offer
/// one, the key is missing, the request fails, or the answer has no usable
/// figures. The key is never logged or formatted into errors.
pub(crate) async fn check(provider: &str, access: &ApiAccess) -> Option<AccountSpend> {
    let spec = crate::provider::api_provider(provider)?;
    if access.key.trim().is_empty() {
        return None;
    }
    let base = models::base_url(spec, access).ok()?;
    let client = http::client(&base).ok()?;
    match provider {
        "openrouter" => {
            let url = wire::join(&base, "key");
            let resp = client
                .get(&url)
                .header("Authorization", format!("Bearer {}", access.key))
                .timeout(SPEND_TIMEOUT)
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let text = resp.text().await.ok()?;
            let body: Value = serde_json::from_str(&text).ok()?;
            parse_openrouter(&body)
        }
        "moonshot-api" => {
            let url = wire::join(&base, "users/me/balance");
            let resp = client
                .get(&url)
                .header("Authorization", format!("Bearer {}", access.key))
                .timeout(SPEND_TIMEOUT)
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let text = resp.text().await.ok()?;
            let body: Value = serde_json::from_str(&text).ok()?;
            parse_moonshot(&body, &base)
        }
        _ => None,
    }
}

fn parse_openrouter(body: &Value) -> Option<AccountSpend> {
    let data = body.get("data")?.as_object()?;
    let non_neg = |k: &str| data.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0);
    let limit = data.get("limit").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
    let limit_remaining = non_neg("limit_remaining");
    let period = data
        .get("limit_reset")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let total_usage = non_neg("usage");
    let period_usage = match period.as_deref() {
        Some("daily") => non_neg("usage_daily"),
        Some("weekly") => non_neg("usage_weekly"),
        Some("monthly") => non_neg("usage_monthly"),
        _ => None,
    };
    if let Some(max) = limit {
        let used = limit_remaining.map(|rem| (max - rem).max(0.0)).or(period_usage).or(total_usage);
        let remaining =
            limit_remaining.map(|rem| rem.clamp(0.0, max)).or_else(|| used.map(|u| (max - u).max(0.0)));
        Some(AccountSpend { used, limit: Some(max), remaining, currency: "USD".into(), period })
    } else {
        let used = total_usage?;
        Some(AccountSpend {
            used: Some(used),
            limit: None,
            remaining: None,
            currency: "USD".into(),
            period: None,
        })
    }
}

fn parse_moonshot(body: &Value, base: &str) -> Option<AccountSpend> {
    if body.get("status").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let balance = body
        .get("data")
        .and_then(|d| d.get("available_balance"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())?;
    let currency = if reqwest::Url::parse(base)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| host.ends_with(".cn"))
    {
        "CNY"
    } else {
        "USD"
    };
    Some(AccountSpend {
        used: None,
        limit: None,
        remaining: Some(balance.max(0.0)),
        currency: currency.into(),
        period: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn openrouter_limited_with_limit_remaining_and_reset() {
        let body = json!({
            "data": {
                "limit": 20.0,
                "limit_remaining": 12.5,
                "limit_reset": "monthly",
                "usage": 100.0,
                "usage_monthly": 7.0
            }
        });
        assert_eq!(
            parse_openrouter(&body),
            Some(AccountSpend {
                used: Some(7.5),
                limit: Some(20.0),
                remaining: Some(12.5),
                currency: "USD".into(),
                period: Some("monthly".into()),
            })
        );
    }

    #[test]
    fn openrouter_limited_without_limit_remaining_falls_back_to_period_then_total() {
        let with_period = json!({
            "data": {
                "limit": 50.0,
                "limit_reset": "monthly",
                "usage": 120.0,
                "usage_monthly": 15.0
            }
        });
        assert_eq!(
            parse_openrouter(&with_period),
            Some(AccountSpend {
                used: Some(15.0),
                limit: Some(50.0),
                remaining: Some(35.0),
                currency: "USD".into(),
                period: Some("monthly".into()),
            })
        );

        let total_only = json!({
            "data": {
                "limit": 50.0,
                "limit_reset": "monthly",
                "usage": 12.0
            }
        });
        assert_eq!(
            parse_openrouter(&total_only),
            Some(AccountSpend {
                used: Some(12.0),
                limit: Some(50.0),
                remaining: Some(38.0),
                currency: "USD".into(),
                period: Some("monthly".into()),
            })
        );
    }

    #[test]
    fn openrouter_unlimited_reports_used_only() {
        let body = json!({
            "data": {
                "limit": null,
                "limit_remaining": null,
                "limit_reset": "monthly",
                "usage": 4.25
            }
        });
        assert_eq!(
            parse_openrouter(&body),
            Some(AccountSpend {
                used: Some(4.25),
                limit: None,
                remaining: None,
                currency: "USD".into(),
                period: None,
            })
        );
    }

    #[test]
    fn openrouter_missing_or_invalid_fields_return_none() {
        assert_eq!(parse_openrouter(&json!({})), None);
        assert_eq!(parse_openrouter(&json!({ "data": null })), None);
        assert_eq!(parse_openrouter(&json!({ "data": {} })), None);
        assert_eq!(parse_openrouter(&json!({ "data": { "limit": 0.0, "usage": -1.0 } })), None);
        assert_eq!(parse_openrouter(&json!({ "data": { "limit": -10.0 } })), None);
        assert_eq!(parse_openrouter(&json!({ "data": { "usage": "not-a-number" } })), None);
    }

    #[test]
    fn moonshot_balance_currency_status_and_clamping() {
        let ok = json!({
            "code": 0,
            "data": { "available_balance": 42.75 },
            "status": true
        });
        assert_eq!(
            parse_moonshot(&ok, "https://api.moonshot.ai/v1"),
            Some(AccountSpend {
                used: None,
                limit: None,
                remaining: Some(42.75),
                currency: "USD".into(),
                period: None,
            })
        );
        assert_eq!(
            parse_moonshot(&ok, "https://api.moonshot.cn/v1"),
            Some(AccountSpend {
                used: None,
                limit: None,
                remaining: Some(42.75),
                currency: "CNY".into(),
                period: None,
            })
        );

        let failed = json!({
            "code": 1,
            "data": { "available_balance": 10.0 },
            "status": false
        });
        assert_eq!(parse_moonshot(&failed, "https://api.moonshot.ai/v1"), None);

        let negative = json!({
            "code": 0,
            "data": { "available_balance": -3.5 },
            "status": true
        });
        assert_eq!(
            parse_moonshot(&negative, "https://api.moonshot.ai/v1"),
            Some(AccountSpend {
                used: None,
                limit: None,
                remaining: Some(0.0),
                currency: "USD".into(),
                period: None,
            })
        );
    }
}
