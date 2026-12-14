//! OpenCode Go 编程订阅适配器。
//!
//! 只有 `api` 一种接入方式：填入 OpenCode 控制台创建的个人 API Key
//! （或服务账号 Key，需被 Go 订阅覆盖），读取：
//!
//! | 数据 | 接口 |
//! |---|---|
//! | 5 小时 `rolling` / 每周 `weekly` / 每月 `monthly` 共享额度使用率与重置时间 | `GET /inference/go/v1/usage` |
//! | 各付费模型的月度美元额度（5 小时 20%、每周 50%、每月 100%） | `GET /inference/go/v1/models` 的 `go.monthly_usage` |
//!
//! 官方用量接口只返回百分比，不返回已用美元金额，也不提供按模型的实际用量与调用次数；
//! 这里不推算、不伪造这些数据，只展示官方给出的窗口百分比与模型限额。
//! Go / Go Plus / Go Teams 的模型月额度不同，接口不返回当前档位，按用户选择的档位换算。

use chrono::{DateTime, Local};
use serde_json::Value;

use crate::http::Http;
use crate::models::{Metric, ModelQuota, ProviderConfig, ProviderPlan, QuotaWindow, UsageSnapshot};
use crate::providers::util::*;

const ORIGIN: &str = "https://opencode.ai";
const USAGE_PATH: &str = "/inference/go/v1/usage";
const MODELS_PATH: &str = "/inference/go/v1/models";

fn token(cfg: &ProviderConfig) -> Result<&str, String> {
    let key = cfg.token.as_deref().unwrap_or("").trim();
    if key.is_empty() {
        return Err("请填写 OpenCode 个人 API Key（控制台创建，Go 订阅后可用）".to_string());
    }
    Ok(key)
}

/// 模型列表里 `go.monthly_usage` 的键：go / go-plus / go-teams。
fn plan_key(cfg: &ProviderConfig) -> &'static str {
    match cfg.plan_type.unwrap_or(ProviderPlan::OpencodeGo) {
        ProviderPlan::OpencodeGoPlus => "go-plus",
        ProviderPlan::OpencodeGoTeams => "go-teams",
        _ => "go",
    }
}

fn plan_label(cfg: &ProviderConfig) -> &'static str {
    match cfg.plan_type.unwrap_or(ProviderPlan::OpencodeGo) {
        ProviderPlan::OpencodeGoPlus => "Go Plus（$40/月）",
        ProviderPlan::OpencodeGoTeams => "Go Teams（$20/人/月）",
        _ => "Go（$10/月）",
    }
}

fn truncate(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        out.push('…');
    }
    out
}

fn auth_hint(e: String) -> String {
    if e.contains("HTTP 401") {
        "API Key 无效或已撤销（HTTP 401）：请填写 OpenCode 控制台创建的个人 API Key".to_string()
    } else if e.contains("HTTP 403") {
        "该 API Key 未被 OpenCode Go 覆盖（HTTP 403）：请确认工作区已订阅 Go / Go Plus / Go Teams"
            .to_string()
    } else {
        e
    }
}

fn reset_in_text(ms: i64) -> String {
    let diff = ms - chrono::Utc::now().timestamp_millis();
    if diff <= 0 {
        return "即将重置".to_string();
    }
    let mins = diff / 60_000;
    let (h, m) = (mins / 60, mins % 60);
    if h >= 24 {
        format!("{}天{}小时后重置", h / 24, h % 24)
    } else if h > 0 {
        format!("{h}小时{m}分后重置")
    } else {
        format!("{m}分后重置")
    }
}

/// `resetsAt` 是 ISO 8601 时间，换算成本地时间与「多久后重置」。
fn reset_fields(iso: &str) -> (Option<String>, Option<String>) {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return (None, None);
    };
    let reset_at = dt
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    (Some(reset_at), Some(reset_in_text(dt.timestamp_millis())))
}

/// `usage.rolling/weekly/monthly` → 三个额度窗口；顺带返回已限流的窗口名。
fn parse_usage(v: &Value) -> (Vec<QuotaWindow>, Vec<String>) {
    let usage = v.get("usage").unwrap_or(v);
    let windows = [
        ("rolling", "近 5 小时用量"),
        ("weekly", "近一周用量"),
        ("monthly", "近一月用量"),
    ];

    let mut quotas = Vec::new();
    let mut limited = Vec::new();
    for (key, label) in windows {
        let Some(w) = usage.get(key) else { continue };
        let Some(pct) = pick_f64(w, &["percent"]) else {
            continue;
        };
        let percent = pct.clamp(0.0, 100.0);
        let (reset_at, reset_in) = pick_string(w, &["resetsAt"])
            .map(|s| reset_fields(&s))
            .unwrap_or((None, None));
        if pick_string(w, &["status"]).as_deref() == Some("rate-limited") {
            limited.push(label.to_string());
        }
        quotas.push(QuotaWindow {
            label: label.to_string(),
            used: percent,
            quota: 100.0,
            percent,
            reset_at,
            reset_in,
        });
    }
    (quotas, limited)
}

/// `data[].go.monthly_usage[plan]` → 各付费模型的月 / 5 小时 / 每周美元额度。
fn parse_models(v: &Value, plan: &str) -> Vec<ModelQuota> {
    let items = v
        .get("data")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();

    let mut quotas = Vec::new();
    for item in items {
        let Some(go) = item.get("go") else { continue };
        let Some(limits) = pick(go, &["monthly_usage"]) else {
            continue;
        };
        let Some(monthly) = pick_f64(limits, &[plan]) else {
            continue;
        };
        if monthly <= 0.0 {
            continue;
        }
        let id = pick_string(&item, &["id"]).unwrap_or_default();
        let model = pick_string(&item, &["name"])
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| id.clone());
        quotas.push(ModelQuota {
            model,
            model_id: id,
            monthly_limit: monthly,
            five_hour_limit: monthly * 0.2,
            weekly_limit: monthly * 0.5,
        });
    }
    quotas
}

pub async fn fetch(cfg: &ProviderConfig, http: &Http) -> UsageSnapshot {
    let mut snap = UsageSnapshot::empty(cfg);
    snap.fetched_at = now_iso();
    snap.currency = "USD".to_string();

    let result = async {
        let key = token(cfg)?;
        let usage = http
            .get_json(&format!("{ORIGIN}{USAGE_PATH}"), Some(key), None)
            .await
            .map_err(auth_hint)?;
        let (windows, limited) = parse_usage(&usage);
        if windows.is_empty() {
            return Err("用量接口未返回 rolling / weekly / monthly 窗口".to_string());
        }
        snap.quotas = windows;
        snap.metrics.push(Metric {
            label: "套餐档位".to_string(),
            value: plan_label(cfg).to_string(),
            hint: Some("接口不返回当前档位，按所选档位换算各模型月额度".to_string()),
        });
        snap.metrics.push(Metric {
            label: "用量数据来源".to_string(),
            value: "OpenCode 官方接口".to_string(),
            hint: Some(format!("GET {USAGE_PATH}")),
        });
        if !limited.is_empty() {
            snap.metrics.push(Metric {
                label: "窗口状态".to_string(),
                value: "已触发限流".to_string(),
                hint: Some(format!(
                    "{} 已用完；开启 Extra Usage 后将按余额继续",
                    limited.join(" / ")
                )),
            });
        }

        match http
            .get_json(&format!("{ORIGIN}{MODELS_PATH}"), Some(key), None)
            .await
        {
            Ok(models) => {
                let list = parse_models(&models, plan_key(cfg));
                if list.is_empty() {
                    snap.metrics.push(Metric {
                        label: "按模型额度".to_string(),
                        value: "未识别到模型额度".to_string(),
                        hint: Some(format!("GET {MODELS_PATH}")),
                    });
                } else {
                    let n = list.len();
                    snap.model_quotas = list;
                    snap.metrics.push(Metric {
                        label: "按模型额度数据来源".to_string(),
                        value: format!("{n} 个付费模型"),
                        hint: Some(format!("GET {MODELS_PATH} · go.monthly_usage")),
                    });
                }
            }
            Err(e) => snap.metrics.push(Metric {
                label: "按模型额度读取失败".to_string(),
                value: truncate(&e, 80),
                hint: Some(e),
            }),
        }

        snap.ok = true;
        Ok::<(), String>(())
    }
    .await;

    if let Err(e) = result {
        snap.error = Some(e);
    }
    snap
}

pub async fn probe(cfg: &ProviderConfig, http: &Http) -> Result<String, String> {
    let key = token(cfg)?;
    http.get_json(&format!("{ORIGIN}{USAGE_PATH}"), Some(key), None)
        .await
        .map_err(auth_hint)?;
    Ok("连接成功，OpenCode Go 订阅有效（5 小时 / 周 / 月额度可读）".to_string())
}

/// 读取 OpenCode Go 的 OpenAI 兼容模型列表（失败返回空）。
pub async fn list_models(cfg: &ProviderConfig, http: &Http) -> Vec<String> {
    let Ok(key) = token(cfg) else {
        return Vec::new();
    };
    fetch_model_ids(http, ORIGIN, key, "/zen/go/v1/models").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_three_windows_and_rate_limit() {
        let v = json!({
            "usage": {
                "rolling": {"status": "ok", "percent": 30, "resetsAt": "2026-12-11T15:00:00.000Z"},
                "weekly": {"status": "rate-limited", "percent": 100, "resetsAt": "2026-12-14T00:00:00.000Z"},
                "monthly": {"status": "ok", "percent": 50, "resetsAt": "2026-12-15T04:29:48.000Z"}
            }
        });
        let (windows, limited) = parse_usage(&v);
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[0].percent, 30.0);
        assert_eq!(windows[1].percent, 100.0);
        assert!(windows[2].reset_at.is_some());
        assert_eq!(limited, vec!["近一周用量"]);
    }

    #[test]
    fn derives_model_limits_from_plan() {
        let v = json!({
            "data": [
                {"id": "deepseek-v4.1-flash", "name": "DeepSeek V4.1 Flash",
                 "go": {"monthly_usage": {"go": 100, "go-plus": 200, "go-teams": 105}}},
                {"id": "free-model", "go": {"monthly_usage": null}}
            ]
        });
        let list = parse_models(&v, "go");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].model, "DeepSeek V4.1 Flash");
        assert_eq!(list[0].monthly_limit, 100.0);
        assert_eq!(list[0].five_hour_limit, 20.0);
        assert_eq!(list[0].weekly_limit, 50.0);
    }
}
