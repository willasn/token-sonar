//! 小米 MiMo 开放平台适配器 —— 官方账务查询 OpenAPI（V2.2.0，2026-11-03 上线）。
//!
//! 走普通 API Key（`sk-`）Bearer 鉴权，不再依赖网页登录 Cookie。
//!
//! | 接口 | 内容 |
//! |---|---|
//! | `GET /v1/platform/balance` | 现金 / 赠金 / 冻结 / 授信余额、总可用余额、币种 |
//! | `GET /v1/platform/usage/daily?start_date&end_date` | 按日按模型 / 插件的折后消费、请求数、Token 明细 |
//! | `GET /v1/platform/billing/daily?start_date&end_date` | 按日账单：原价、折扣减免、赠金抵扣、实付 |
//!
//! 限制：日期为 UTC 自然日闭区间，跨度 ≤ 31 天；最早可查 2026-09-01；无分页。
//! Token Plan 套餐余量、账号信息、API Key 列表官方未开放接口，仅控制台可见。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::http::Http;
use crate::models::{DailyUsage, Metric, ModelUsage, PeriodUsage, ProviderConfig, UsageSnapshot};
use crate::providers::util::*;

fn platform_url(cfg: &ProviderConfig, path: &str) -> String {
    format!("{}/v1/platform{}", api_base(cfg), path)
}

fn friendly(e: String) -> String {
    if e.contains("HTTP 401") || e.contains("HTTP 403") {
        "API Key 无效或无权限，请在编辑账号里检查后重试".to_string()
    } else {
        e
    }
}

/// 官方账务接口统一 GET（Bearer API Key）。
async fn get(cfg: &ProviderConfig, http: &Http, path: &str) -> Result<Value, String> {
    let key = api_token(cfg).map_err(|_| "请先在编辑账号里填写 API Key（sk- 开头）".to_string())?;
    http.get_json(&platform_url(cfg, path), Some(&key), None)
        .await
        .map_err(friendly)
}

/// 查询区间：近 `days` 天（UTC 日，闭区间 ≤ 31 天）。
fn date_range(days: usize) -> (String, String) {
    use chrono::{Duration, Utc};
    let end = Utc::now().date_naive();
    let start = end - Duration::days(days.min(31) as i64 - 1);
    (
        start.format("%Y-%m-%d").to_string(),
        end.format("%Y-%m-%d").to_string(),
    )
}

fn rows(v: &Value) -> Vec<Value> {
    v.get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 抓取入口
// ---------------------------------------------------------------------------

pub async fn fetch(cfg: &ProviderConfig, http: &Http) -> UsageSnapshot {
    let mut snap = UsageSnapshot::empty(cfg);
    snap.fetched_at = now_iso();

    let mut notices: Vec<String> = Vec::new();

    // 1) 余额（现金 / 赠金 / 冻结 / 授信 + 币种）
    match get(cfg, http, "/balance").await {
        Ok(v) => apply_balance(&mut snap, &v),
        Err(e) => notices.push(e),
    }

    let (start, end) = date_range(crate::providers::WINDOW_DAYS);
    let query = format!("?start_date={start}&end_date={end}");

    // 2) 逐日逐模型用量
    match get(cfg, http, &format!("/usage/daily{query}")).await {
        Ok(v) => {
            let list = rows(&v);
            if !list.is_empty() {
                apply_usage(&mut snap, &list);
                snap.supports_usage_api = true;
            }
        }
        Err(e) => notices.push(e),
    }

    // 3) 逐日账单（原价 / 折扣 / 赠金抵扣 / 实付）
    match get(cfg, http, &format!("/billing/daily{query}")).await {
        Ok(v) => apply_billing(&mut snap, &rows(&v)),
        Err(e) => notices.push(e),
    }

    // 手动录入的 API Key 仍然展示（官方无查询接口）
    snap.api_keys = merge_keys(Vec::new(), cfg);
    if !snap.api_keys.is_empty() {
        snap.metrics.push(Metric {
            label: "API Keys".to_string(),
            value: format!("{} 个", snap.api_keys.len()),
            hint: Some("均为手动录入，官方未开放 Key 列表接口".to_string()),
        });
    }

    let has_data = snap.balance.is_some()
        || snap.month.is_some()
        || snap.days.iter().any(|d| d.cost > 0.0 || d.tokens > 0.0);

    if has_data {
        snap.ok = true;
        if let Some(e) = notices.first() {
            snap.metrics.push(Metric {
                label: "读取提示".to_string(),
                value: truncate(e, 60),
                hint: None,
            });
        }
    } else {
        snap.ok = false;
        snap.error = Some(
            notices
                .first()
                .cloned()
                .unwrap_or_else(|| "未能读取到任何数据".to_string()),
        );
    }

    snap
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

// ---------------------------------------------------------------------------
// 余额
// ---------------------------------------------------------------------------

fn apply_balance(snap: &mut UsageSnapshot, v: &Value) {
    let info = v
        .get("balance_infos")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(Value::Null);

    let currency = pick_string(&info, &["currency"]).unwrap_or_else(|| "CNY".to_string());
    snap.currency = currency.clone();

    let total = pick_f64(&info, &["totalAvailable", "total_available"]);
    let cash = pick_f64(&info, &["cashBalance", "cash_balance"]);
    let gift = pick_f64(&info, &["giftBalance", "gift_balance"]);
    let frozen = pick_f64(&info, &["frozenBalance", "frozen_balance"]);
    let credit_limit = pick_f64(&info, &["creditLimit", "credit_limit"]);
    let credit_available = pick_f64(&info, &["creditAvailable", "credit_available"]);

    snap.balance = total;
    snap.granted = gift;

    if let Some(t) = total {
        snap.metrics.insert(
            0,
            Metric {
                label: format!("总可用余额（{currency}）"),
                value: format!("{t:.2}"),
                hint: Some("现金 + 赠金 + 可用授信（官方 /platform/balance）".to_string()),
            },
        );
    }
    if let Some(v) = cash {
        snap.metrics.push(Metric {
            label: "现金余额".to_string(),
            value: format!("{v:.2}"),
            hint: None,
        });
    }
    if let Some(v) = gift {
        snap.metrics.push(Metric {
            label: "赠金余额".to_string(),
            value: format!("{v:.2}"),
            hint: None,
        });
    }
    if let Some(v) = frozen {
        snap.metrics.push(Metric {
            label: "冻结金额".to_string(),
            value: format!("{v:.2}"),
            hint: None,
        });
    }
    if let (Some(limit), Some(avail)) = (credit_limit, credit_available) {
        if limit > 0.0 {
            snap.metrics.push(Metric {
                label: "可用授信额度".to_string(),
                value: format!("{avail:.2}"),
                hint: Some(format!("授信总额 {limit:.2}")),
            });
        }
    }
    if let Some(ok) = v
        .get("isAvailable")
        .or_else(|| v.get("is_available"))
        .and_then(|b| b.as_bool())
    {
        snap.metrics.push(Metric {
            label: "余额可用状态".to_string(),
            value: if ok { "可用" } else { "不足" }.to_string(),
            hint: None,
        });
    }
}

// ---------------------------------------------------------------------------
// 逐日逐模型用量
// ---------------------------------------------------------------------------

fn apply_usage(snap: &mut UsageSnapshot, list: &[Value]) {
    let window_start = recent_dates(crate::providers::WINDOW_DAYS)
        .first()
        .cloned()
        .unwrap_or_default();

    let mut days: BTreeMap<String, DailyUsage> = BTreeMap::new();
    let mut models: BTreeMap<String, ModelUsage> = BTreeMap::new();
    let mut month_cost = 0.0;
    let mut month_tokens = 0.0;
    let mut month_requests = 0.0;
    let mut plugin_cost = 0.0;
    let mut plugin_requests = 0.0;
    let month_key = today_str()[..7].to_string();
    let currency = if snap.currency.trim().is_empty() {
        "CNY".to_string()
    } else {
        snap.currency.clone()
    };

    for r in list {
        let Some(date) = pick_string(r, &["date"]) else {
            continue;
        };
        if !window_start.is_empty() && date < window_start {
            continue;
        }
        let cost = pick_f64(r, &["consumedAmount", "consumed_amount"]).unwrap_or(0.0);
        let requests = pick_f64(r, &["requestCount", "request_count"]).unwrap_or(0.0);
        let is_plugin =
            pick_string(r, &["resourceType", "resource_type"]).as_deref() == Some("plugin");
        let tokens = pick_f64(r, &["totalTokens", "total_tokens"]).unwrap_or(0.0);

        let day = days.entry(date.clone()).or_insert(DailyUsage {
            date: date.clone(),
            requests: 0.0,
            tokens: 0.0,
            cost: 0.0,
        });
        day.cost += cost;
        day.tokens += tokens;
        day.requests += requests;

        if date.starts_with(&month_key) {
            month_cost += cost;
            month_tokens += tokens;
            month_requests += requests;
        }

        if is_plugin {
            if date.starts_with(&month_key) {
                plugin_cost += cost;
                plugin_requests += requests;
            }
            continue;
        }

        if let Some(name) = pick_string(r, &["name", "model"]) {
            let m = models.entry(name.clone()).or_insert(ModelUsage {
                model: name,
                requests: 0.0,
                tokens: 0.0,
                cost: 0.0,
            });
            m.requests += requests;
            m.tokens += tokens;
            m.cost += cost;
        }
    }

    snap.days = days.into_values().collect();
    snap.models = models.into_values().collect();
    snap.models.sort_by(|a, b| {
        b.cost
            .partial_cmp(&a.cost)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    if month_cost > 0.0 || month_tokens > 0.0 {
        snap.month = Some(PeriodUsage {
            requests: month_requests,
            tokens: month_tokens,
            cost: month_cost,
            from: format!("{month_key}-01"),
            to: today_str(),
        });
        snap.metrics.push(Metric {
            label: format!("本月消费（{currency}）"),
            value: format!("{:.2}", month_cost),
            hint: Some(format!("{} ~ {} · 折后口径", month_key, today_str())),
        });
        snap.metrics.push(Metric {
            label: "本月 Token".to_string(),
            value: format!("{}", month_tokens.round() as i64),
            hint: Some(format!("{} 次请求", month_requests.round() as i64)),
        });
    }
    if plugin_cost > 0.0 || plugin_requests > 0.0 {
        snap.metrics.push(Metric {
            label: format!("本月插件调用（{currency}）"),
            value: format!("{:.2}", plugin_cost),
            hint: Some(format!("{} 次请求", plugin_requests.round() as i64)),
        });
    }

    let today = today_str();
    snap.today = snap
        .days
        .iter()
        .find(|d| d.date == today)
        .map(|d| PeriodUsage {
            requests: d.requests,
            tokens: d.tokens,
            cost: d.cost,
            from: today.clone(),
            to: today,
        });
}

// ---------------------------------------------------------------------------
// 逐日账单
// ---------------------------------------------------------------------------

fn apply_billing(snap: &mut UsageSnapshot, list: &[Value]) {
    let month_key = today_str()[..7].to_string();
    let mut original = 0.0;
    let mut discount = 0.0;
    let mut gift = 0.0;
    let mut paid = 0.0;
    for r in list {
        let Some(date) = pick_string(r, &["date"]) else {
            continue;
        };
        if !date.starts_with(&month_key) {
            continue;
        }
        original += pick_f64(r, &["originalAmount", "original_amount"]).unwrap_or(0.0);
        discount += pick_f64(r, &["discountAmount", "discount_amount"]).unwrap_or(0.0);
        gift += pick_f64(r, &["giftAmount", "gift_amount"]).unwrap_or(0.0);
        paid += pick_f64(r, &["finalPaidAmount", "final_paid_amount"]).unwrap_or(0.0);
    }
    if original > 0.0 || discount > 0.0 || gift > 0.0 || paid > 0.0 {
        let currency = if snap.currency.trim().is_empty() {
            "CNY".to_string()
        } else {
            snap.currency.clone()
        };
        snap.metrics.push(Metric {
            label: format!("本月账单（{currency}）"),
            value: format!("{:.2}", paid),
            hint: Some(format!(
                "原价 {original:.2} · 折扣减免 {discount:.2} · 赠金抵扣 {gift:.2}"
            )),
        });
    }
}

// ---------------------------------------------------------------------------
// 手动录入的 API Keys
// ---------------------------------------------------------------------------

fn merge_keys(
    remote: Vec<crate::models::ApiKeyInfo>,
    cfg: &ProviderConfig,
) -> Vec<crate::models::ApiKeyInfo> {
    let mut out: Vec<crate::models::ApiKeyInfo> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for k in cfg.api_keys.clone().unwrap_or_default() {
        let name = k.name.trim().to_string();
        if name.is_empty() || seen.contains(&name) {
            continue;
        }
        seen.insert(name.clone());
        let mut k = k;
        k.name = name;
        k.source = "manual".to_string();
        if k.masked.clone().unwrap_or_default().trim().is_empty() {
            k.masked = k.secret.as_deref().map(mask_secret);
        }
        k.secret = None;
        out.push(k);
    }
    for k in remote {
        let name = k.name.trim().to_string();
        if name.is_empty() || seen.contains(&name) {
            continue;
        }
        seen.insert(name);
        out.push(k);
    }
    out
}

fn mask_secret(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return "—".to_string();
    }
    if s.contains('*') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

// ---------------------------------------------------------------------------
// 连通性测试
// ---------------------------------------------------------------------------

pub async fn probe(cfg: &ProviderConfig, http: &Http) -> Result<String, String> {
    let v = get(cfg, http, "/balance").await?;
    let info = v
        .get("balance_infos")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(Value::Null);
    let currency = pick_string(&info, &["currency"]).unwrap_or_else(|| "CNY".to_string());
    let total = pick_f64(&info, &["totalAvailable", "total_available"]).unwrap_or(0.0);
    Ok(format!("连接成功，账户总可用余额 {currency} {total:.2}"))
}

/// 读取 OpenAI 兼容的 `/v1/models`（失败返回空，由前端回落到手动输入）。
pub async fn list_models(cfg: &ProviderConfig, http: &Http) -> Vec<String> {
    let Ok(key) = api_token(cfg) else {
        return Vec::new();
    };
    let base = api_base(cfg);
    let path = if base.ends_with("/v1") {
        "/models"
    } else {
        "/v1/models"
    };
    fetch_model_ids(http, &base, &key, path).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg() -> ProviderConfig {
        ProviderConfig {
            id: "t".into(),
            name: "t".into(),
            kind: crate::models::ProviderKind::Mimo,
            plan_type: None,
            cli_profile: None,
            enabled: true,
            base_url: None,
            auth_type: None,
            access_mode: None,
            token: None,
            credential_name: None,
            access_key_id: None,
            access_key_secret: None,
            session_token: None,
            username: None,
            password: None,
            platform_token: None,
            api_keys: None,
            icon: None,
            accent: None,
            currency: "CNY".into(),
            quota_per_unit: 500_000.0,
            display_in_currency: true,
            notes: None,
            card_view: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn parses_balance() {
        let mut snap = UsageSnapshot::empty(&cfg());
        apply_balance(
            &mut snap,
            &json!({
                "object": "balance",
                "is_available": true,
                "balance_infos": [{
                    "currency": "CNY",
                    "cash_balance": "100.50",
                    "gift_balance": "20.00",
                    "frozen_balance": "0.00",
                    "credit_limit": "500.00",
                    "credit_available": "380.00",
                    "total_available": "500.50"
                }]
            }),
        );
        assert_eq!(snap.balance, Some(500.50));
        assert_eq!(snap.granted, Some(20.0));
        assert_eq!(snap.currency, "CNY");
        assert!(snap.metrics.iter().any(|m| m.label == "总可用余额（CNY）"));
    }

    #[test]
    fn parses_usage_and_billing() {
        let mut snap = UsageSnapshot::empty(&cfg());
        snap.currency = "CNY".into();
        let today = today_str();
        let list = vec![
            json!({
                "date": today,
                "resource_type": "model",
                "name": "mimo-v2.6-pro",
                "currency": "CNY",
                "consumed_amount": "0.012345",
                "total_tokens": 1000,
                "request_count": 2
            }),
            json!({
                "date": today,
                "resource_type": "plugin",
                "name": "web-search",
                "currency": "CNY",
                "consumed_amount": "0.000500",
                "request_count": 1
            }),
        ];
        apply_usage(&mut snap, &list);
        assert_eq!(snap.days.len(), 1);
        assert_eq!(snap.models.len(), 1);
        assert_eq!(snap.models[0].model, "mimo-v2.6-pro");
        assert!(snap.supports_usage_api || snap.today.is_some());
        assert!(snap.today.as_ref().unwrap().requests >= 3.0);

        apply_billing(
            &mut snap,
            &[json!({
                "date": today,
                "currency": "CNY",
                "original_amount": "10.01",
                "discount_amount": "0.50",
                "gift_amount": "1.00",
                "final_paid_amount": "8.51"
            })],
        );
        assert!(snap.metrics.iter().any(|m| m.label == "本月账单（CNY）"));
    }
}
