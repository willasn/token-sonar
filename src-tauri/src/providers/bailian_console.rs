//! 百炼 Token Plan 个人版：使用百炼控制台登录凭证读取用量百分比。
//!
//! 凭证来源三类：
//! - 默认浏览器登录回调返回的控制台访问令牌（`access_token`），以 Bearer 走
//!   `bailian-cs.console.aliyun.com/cli/api.json` 网关；临时票据、与浏览器会话绑定；
//! - 手动粘贴的控制台 Cookie（含 `login_aliyunid_ticket` 等），先读取控制台页面里的
//!   `SEC_TOKEN` 再走 `data/api.json` 网关；
//! - 阿里云 AK/SK：现调官方 `GenerateCLIAccessToken` 换取临时控制台令牌再走 `/cli/api.json`，
//!   不落盘、不依赖浏览器会话，多账号互不影响（RAM 子账号需相应只读权限）。
//!
//! 网关返回 `DataV2.data.data` 中的 `per5HourPercentage` / `per1WeekPercentage` /
//! `per1MonthPercentage` 及对应重置时间（毫秒）。数值是 0~1 的比例，展示时换算为百分比；
//! 不推算 Credits 绝对数，也不把百分比当作 Token 或金额。

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::http::Http;
use crate::models::{Metric, ProviderConfig, QuotaWindow, UsageSnapshot};
use crate::providers::util::{now_iso, pick_f64};

const CONSOLE_PAGE: &str = "https://bailian.console.aliyun.com/cn-beijing?tab=plan";
const CONSOLE_GATEWAY: &str = "https://bailian-cs.console.aliyun.com";
const CONSOLE_ORIGIN: &str = "https://bailian.console.aliyun.com";
const USAGE_API: &str = "zeldaHttp.apikeyMgr./tokenplan/personal/api/v2/usage";
const LOGIN_INFO_API: &str = "zeldaEasy.cornerstone-portal.cs-console.loginInfo";

enum Credential {
    Cookie(String),
    Bearer(String),
    AccessKey { ak: String, sk: String },
}

fn parse_credential(owned: &str) -> Result<Credential, String> {
    let raw = owned.trim();
    let explicit_cookie = raw.starts_with("Cookie:") || raw.starts_with("cookie:");
    let raw = raw
        .strip_prefix("Cookie:")
        .or_else(|| raw.strip_prefix("cookie:"))
        .map(str::trim)
        .unwrap_or(raw);
    let explicit_bearer =
        raw.starts_with("Authorization:") || raw.starts_with("authorization:");
    let raw = raw
        .strip_prefix("Authorization:")
        .or_else(|| raw.strip_prefix("authorization:"))
        .map(str::trim)
        .unwrap_or(raw);
    let explicit_bearer = explicit_bearer
        || raw.starts_with("Bearer ")
        || raw.starts_with("bearer ");
    let raw = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .map(str::trim)
        .unwrap_or(raw);
    if raw.len() < 8 || raw.len() > 32768 {
        return Err("百炼控制台登录凭证长度无效，请重新登录后重试".into());
    }
    if raw.bytes().any(|c| !c.is_ascii() || c.is_ascii_control()) {
        return Err("百炼控制台登录凭证包含无效字符，请重新登录后重试".into());
    }
    let cookie_like = explicit_cookie
        || (!explicit_bearer
            && (raw.contains(';') && raw.contains('=')
                || (raw.contains('=') && !raw.starts_with("eyJ"))));
    if cookie_like {
        Ok(Credential::Cookie(raw.to_string()))
    } else {
        Ok(Credential::Bearer(raw.to_string()))
    }
}

fn config_access_key(cfg: &ProviderConfig) -> Result<Option<(String, String)>, String> {
    let ak = cfg.access_key_id.as_deref().unwrap_or("").trim();
    let sk = cfg.access_key_secret.as_deref().unwrap_or("").trim();
    if ak.is_empty() && sk.is_empty() {
        return Ok(None);
    }
    if ak.is_empty() || sk.is_empty() {
        return Err("请同时填写阿里云 AccessKey ID 和 AccessKey Secret，或清空两者后使用登录获取".into());
    }
    if ak.len() > 128
        || !ak.bytes().all(|c| c.is_ascii_alphanumeric())
        || sk.len() > 256
        || sk.bytes().any(|c| !c.is_ascii() || c.is_ascii_control())
    {
        return Err("阿里云 AccessKey 凭证格式无效".into());
    }
    Ok(Some((ak.to_string(), sk.to_string())))
}

fn credential(cfg: &ProviderConfig) -> Result<Credential, String> {
    if let Some((ak, sk)) = config_access_key(cfg)? {
        return Ok(Credential::AccessKey { ak, sk });
    }
    let owned = cfg.session().ok_or_else(|| {
        "请点击「登录获取」完成阿里云登录，或填写阿里云 AccessKey ID / Secret 自动换取百炼控制台令牌"
            .to_string()
    })?;
    parse_credential(&owned)
}

fn parse_sec_token(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some(pos) = rest.find("SEC_TOKEN") {
        rest = &rest[pos + "SEC_TOKEN".len()..];
        let after = rest.trim_start();
        let after = after
            .strip_prefix('"')
            .or_else(|| after.strip_prefix('\''))
            .unwrap_or(after)
            .trim_start();
        let Some(after) = after.strip_prefix(':') else {
            continue;
        };
        let after = after.trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            continue;
        }
        let body = &after[quote.len_utf8()..];
        let end = body.find(quote)?;
        let token = &body[..end];
        if !token.is_empty()
            && token.len() <= 2048
            && token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            return Some(token.to_string());
        }
    }
    None
}

fn params_payload(api: &str) -> String {
    json!({
        "Api": api,
        "V": "1.0",
        "Data": {
            "cornerstoneParam": {
                "protocol": "V2",
                "console": "ONE_CONSOLE",
                "productCode": "p_efm",
                "switchUserType": 3,
                "consoleSite": "BAILIAN_ALIYUN"
            }
        }
    })
    .to_string()
}

fn time_ms(value: Option<&Value>) -> Option<String> {
    let ms = match value? {
        Value::Number(n) => n.as_i64()?,
        Value::String(s) => s.trim().parse::<i64>().ok()?,
        _ => return None,
    };
    DateTime::<Utc>::from_timestamp_millis(ms).map(|t| t.to_rfc3339())
}

fn percent(raw: f64) -> Option<f64> {
    if !raw.is_finite() || raw < 0.0 {
        return None;
    }
    let pct = if raw <= 1.0 { raw * 100.0 } else { raw };
    Some(pct.clamp(0.0, 100.0))
}

fn parse_usage(data: &Value) -> Result<Vec<QuotaWindow>, String> {
    let fields = [
        ("per5HourPercentage", "per5HourResetTime", "近 5 小时用量"),
        ("per1WeekPercentage", "per1WeekResetTime", "近一周用量"),
        ("per1MonthPercentage", "per1MonthResetTime", "近一月用量"),
    ];
    let mut quotas = Vec::new();
    for (pct_key, reset_key, label) in fields {
        if data.get(pct_key).is_none_or(Value::is_null) {
            continue;
        }
        let Some(raw) = pick_f64(data, &[pct_key]) else {
            continue;
        };
        let Some(percent) = percent(raw) else {
            continue;
        };
        quotas.push(QuotaWindow {
            label: label.to_string(),
            used: percent,
            quota: 100.0,
            percent,
            reset_at: time_ms(data.get(reset_key)),
            reset_in: None,
        });
    }
    if quotas.is_empty() {
        return Err(
            "该账号未返回 Token Plan 个人版用量数据（可能未订阅个人版或当前账号无权查看），请确认套餐状态后重试"
                .into(),
        );
    }
    Ok(quotas)
}

fn safe_code(value: &Value) -> Option<String> {
    let code = match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    if code.is_empty()
        || code.len() > 120
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return None;
    }
    Some(code)
}

fn is_ok_code(code: &str) -> bool {
    matches!(code, "SUCCESS" | "200" | "201" | "0")
}

fn sanitize_message(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(collapsed.chars().take(120).collect())
}

fn safe_message(value: &Value) -> Option<String> {
    ["errorMsg", "message", "msg"]
        .into_iter()
        .find_map(|key| value.get(key).and_then(Value::as_str))
        .and_then(sanitize_message)
}

fn failed_ret(value: &Value) -> Option<String> {
    value["data"]["DataV2"]["ret"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|entry| !entry.starts_with("SUCCESS::"))
        .map(|entry| entry.to_string())
}

fn error_message(status: u16, value: &Value) -> String {
    let data = &value["data"];
    let inner = &data["DataV2"]["data"];
    let code = data
        .get("errorCode")
        .and_then(safe_code)
        .or_else(|| inner.get("errorCode").and_then(safe_code))
        .or_else(|| inner.get("code").and_then(safe_code))
        .or_else(|| inner.get("codeEnum").and_then(safe_code))
        .or_else(|| data.get("code").and_then(safe_code))
        .or_else(|| failed_ret(value).and_then(|r| safe_code(&Value::String(r))))
        .filter(|c| !is_ok_code(c))
        .unwrap_or_default();
    let lower = code.to_ascii_lowercase();
    if lower.contains("notauthorised")
        || lower.contains("notauthorized")
        || lower.contains("nopermission")
    {
        return "当前登录账号未加入百炼业务空间或无权读取 Token Plan 用量，请先在百炼控制台开通/加入业务空间".into();
    }
    if lower.contains("notlogined")
        || lower.contains("needlogin")
        || lower.contains("notlogin")
        || lower.contains("loginexpired")
        || matches!(status, 401 | 403)
    {
        return "百炼控制台登录凭证无效或已过期，请重新登录百炼控制台并更新 Cookie 或 Console access_token"
            .into();
    }
    if code.is_empty() {
        let message = safe_message(data)
            .or_else(|| safe_message(inner))
            .or_else(|| failed_ret(value).and_then(|r| sanitize_message(&r)));
        match message {
            Some(msg) => format!(
                "百炼控制台网关返回 HTTP {status}（{msg}），请检查登录凭证及网络后重试"
            ),
            None => format!("百炼控制台网关返回 HTTP {status}，请检查登录凭证及网络后重试"),
        }
    } else {
        format!("百炼控制台网关返回错误（HTTP {status} / {code}），请检查登录凭证及账号权限")
    }
}

fn unwrap_data(value: &Value) -> Option<&Value> {
    let candidates = [
        &value["data"]["DataV2"]["data"]["data"],
        &value["data"]["DataV2"]["data"],
        &value["data"]["data"],
        &value["DataV2"]["data"]["data"],
        &value["data"],
    ];
    candidates
        .into_iter()
        .find(|v| {
            v.is_object()
                && (v.get("per5HourPercentage").is_some()
                    || v.get("per1WeekPercentage").is_some()
                    || v.get("per1MonthPercentage").is_some())
        })
        .or_else(|| candidates.into_iter().find(|v| v.is_object()))
}

fn decode_envelope(status: u16, value: Value) -> Result<Value, String> {
    let outer_ok = match value.get("code") {
        None => true,
        Some(v) => v.as_str() == Some("200") || v.as_u64() == Some(200),
    };
    let data = &value["data"];
    let inner = &data["DataV2"]["data"];
    let success = data.get("success").and_then(Value::as_bool) != Some(false)
        && data.get("successResponse").and_then(Value::as_bool) != Some(false)
        && value.get("successResponse").and_then(Value::as_bool) != Some(false)
        && inner.get("success").and_then(Value::as_bool) != Some(false)
        && inner.get("failed").and_then(Value::as_bool) != Some(true);
    // 网关成功响应会带 `"errorCode": ""` / `"errorMsg": ""`，空字符串不算错误。
    let has_error = data
        .get("errorCode")
        .and_then(safe_code)
        .is_some_and(|c| !is_ok_code(&c))
        || inner
            .get("errorCode")
            .and_then(safe_code)
            .is_some_and(|c| !is_ok_code(&c))
        || inner
            .get("code")
            .and_then(safe_code)
            .is_some_and(|c| !is_ok_code(&c))
        || failed_ret(&value).is_some();
    if !(200..300).contains(&status) || !outer_ok || !success || has_error {
        return Err(error_message(status, &value));
    }
    unwrap_data(&value)
        .cloned()
        .ok_or_else(|| "百炼控制台响应缺少用量数据".to_string())
}

async fn query_bearer(http: &Http, token: &str, api: &str) -> Result<Value, String> {
    let params = params_payload(api);
    let extra = [
        ("origin", CONSOLE_ORIGIN),
        ("referer", CONSOLE_PAGE),
        ("accept", "application/json"),
    ];
    let url = format!(
        "{CONSOLE_GATEWAY}/cli/api.json?action=BroadScopeAspnGateway&product=sfm_bailian&api={}",
        super::encode(api)
    );
    let form = [("params", params.as_str()), ("region", "cn-beijing")];
    let (status, value) = http
        .post_form_h(&url, &form, Some(token), None, &extra)
        .await
        .map_err(|_| "百炼控制台网关请求失败或响应不是合法 JSON".to_string())?;
    decode_envelope(status, value)
}

async fn query_api(
    http: &Http,
    cred: &Credential,
    api: &str,
) -> Result<Value, String> {
    let params = params_payload(api);
    let extra = [
        ("origin", CONSOLE_ORIGIN),
        ("referer", CONSOLE_PAGE),
        ("accept", "application/json"),
    ];
    match cred {
        Credential::Cookie(cookie) => {
            let (status, html) = http
                .get_text_h(CONSOLE_PAGE, None, Some(cookie), &[])
                .await
                .map_err(|_| "无法读取百炼控制台页面，请检查网络或 Cookie 后重试".to_string())?;
            if !(200..300).contains(&status) {
                return Err("百炼控制台 Cookie 无效或已过期，请重新登录后重试".into());
            }
            let sec_token = parse_sec_token(&html).ok_or_else(|| {
                "百炼控制台页面未返回 SEC_TOKEN，Cookie 可能已过期或页面结构已变化".to_string()
            })?;
            let url = format!(
                "{CONSOLE_GATEWAY}/data/api.json?action=BroadScopeAspnGateway&product=sfm_bailian&api={}",
                super::encode(api)
            );
            let form = [
                ("product", "sfm_bailian"),
                ("action", "BroadScopeAspnGateway"),
                ("region", "cn-beijing"),
                ("sec_token", sec_token.as_str()),
                ("params", params.as_str()),
            ];
            let (status, value) = http
                .post_form_h(&url, &form, None, Some(cookie), &extra)
                .await
                .map_err(|_| "百炼控制台网关请求失败或响应不是合法 JSON".to_string())?;
            decode_envelope(status, value)
        }
        Credential::Bearer(token) => query_bearer(http, token, api).await,
        Credential::AccessKey { ak, sk } => {
            let token = super::generate_cli_access_token(http, ak, sk).await?;
            query_bearer(http, &token, api).await.map_err(|e| {
                if e.starts_with("百炼控制台登录凭证无效或已过期") {
                    "AK/SK 已换取控制台令牌，但百炼网关仍判定未登录；请确认 AK/SK 对应的阿里云账号并检查 RAM 权限后重试".to_string()
                } else {
                    e
                }
            })
        }
    }
}

async fn query_credential(http: &Http, cred: &Credential) -> Result<Value, String> {
    query_api(http, cred, USAGE_API).await
}

async fn query_usage(http: &Http, cfg: &ProviderConfig) -> Result<Value, String> {
    let cred = credential(cfg)?;
    query_credential(http, &cred).await
}

fn login_status(data: &Value) -> Option<&str> {
    data.get("loginStatus")
        .and_then(Value::as_str)
        .or_else(|| data["data"].get("loginStatus").and_then(Value::as_str))
}

/// 校验默认浏览器登录回调返回的控制台访问令牌登录态；用量数据由后续查询单独校验，
/// 避免账号未订阅 Token Plan 个人版时连登录凭证也无法保存。
pub(super) async fn verify_token(http: &Http, token: &str) -> Result<(), String> {
    let cred = parse_credential(token)?;
    if !matches!(cred, Credential::Bearer(_)) {
        return Err("阿里云登录未返回有效的控制台访问令牌，请重试".into());
    }
    let data = query_api(http, &cred, LOGIN_INFO_API).await?;
    match login_status(&data) {
        Some("ALIYUN_LOGINED") => Ok(()),
        Some(_) => Err("当前百炼控制台会话未处于阿里云登录状态，请重新登录后重试".into()),
        None => Err("百炼控制台登录状态响应异常，请稍后重试".into()),
    }
}

pub async fn fetch(cfg: &ProviderConfig, http: &Http) -> UsageSnapshot {
    let mut snap = UsageSnapshot::empty(cfg);
    snap.fetched_at = now_iso();
    snap.metrics.push(Metric {
        label: "数据范围".into(),
        value: "Token Plan 个人版 · 5 小时 / 周 / 月 Credits 用量百分比".into(),
        hint: Some("来自百炼控制台只读接口；百分比不是 Credits 绝对数、金额或 Token 数".into()),
    });
    let result = async {
        let data = query_usage(http, cfg).await?;
        let quotas = parse_usage(&data)?;
        snap.quotas = quotas;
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
    let data = query_usage(http, cfg).await?;
    let quotas = parse_usage(&data)?;
    let summary = quotas
        .iter()
        .map(|q| format!("{} {:.2}%", q.label, q.percent))
        .collect::<Vec<_>>()
        .join("，");
    Ok(format!(
        "百炼控制台登录凭证验证成功，Token Plan 个人版已读取 {} 个用量窗口（{summary}）",
        quotas.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg(session: Option<&str>, mode: Option<crate::models::AccessMode>) -> ProviderConfig {
        let value = json!({
            "id": "demo",
            "name": "百炼演示",
            "kind": "bailian",
            "planType": "tokenPlanPersonal",
            "sessionToken": session,
            "accessMode": mode
        });
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn extracts_sec_token_from_console_html() {
        let html = r#"<script>window.ALIYUN_CONSOLE_CONFIG = {"SEC_TOKEN": "IlXr3OdG12345_abc.def"};</script>"#;
        assert_eq!(
            parse_sec_token(html).as_deref(),
            Some("IlXr3OdG12345_abc.def")
        );
        assert_eq!(parse_sec_token("no token here"), None);
        assert_eq!(parse_sec_token("SEC_TOKEN: \"bad value\""), None);
    }

    #[test]
    fn classifies_cookie_and_bearer_credentials() {
        let c = cfg(
            Some("login_aliyunid_ticket=abc123; sec_token=xyz"),
            Some(crate::models::AccessMode::Login),
        );
        assert!(matches!(credential(&c).unwrap(), Credential::Cookie(_)));
        let c = cfg(
            Some("Cookie: login_aliyunid_ticket=abc123"),
            Some(crate::models::AccessMode::Login),
        );
        assert!(matches!(credential(&c).unwrap(), Credential::Cookie(_)));
        let c = cfg(
            Some("Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig"),
            Some(crate::models::AccessMode::Login),
        );
        assert!(matches!(credential(&c).unwrap(), Credential::Bearer(_)));
        let c = cfg(
            Some("Bearer abcdefgh="),
            Some(crate::models::AccessMode::Login),
        );
        assert!(matches!(credential(&c).unwrap(), Credential::Bearer(_)));
        assert!(matches!(
            credential(&cfg(
                Some("some-console-token-1234"),
                Some(crate::models::AccessMode::Login)
            ))
            .unwrap(),
            Credential::Bearer(_)
        ));
        assert!(credential(&cfg(None, None)).is_err());
        assert!(credential(&cfg(Some("a b"), Some(crate::models::AccessMode::Login))).is_err());
    }

    #[test]
    fn parses_percentage_windows_and_converts_ratio() {
        let data = json!({
            "per5HourPercentage": 0.5,
            "per5HourResetTime": 1786000000000_i64,
            "per1WeekPercentage": 0.25,
            "per1WeekResetTime": 1786100000000_i64,
            "per1MonthPercentage": 0.1874060507,
            "per1MonthResetTime": 1796832000000_i64
        });
        let quotas = parse_usage(&data).unwrap();
        assert_eq!(quotas.len(), 3);
        assert_eq!(quotas[0].label, "近 5 小时用量");
        assert!((quotas[0].percent - 50.0).abs() < 1e-9);
        assert_eq!(quotas[0].quota, 100.0);
        assert_eq!(quotas[0].used, quotas[0].percent);
        assert!(quotas[0].reset_at.is_some());
        assert!((quotas[1].percent - 25.0).abs() < 1e-9);
        assert!((quotas[2].percent - 18.74060507).abs() < 1e-6);
        assert!(quotas[2].reset_at.is_some());
    }

    #[test]
    fn parses_single_week_window_and_rejects_empty_or_invalid() {
        let quotas = parse_usage(&json!({
            "per1WeekPercentage": 0.7913113,
            "per1WeekResetTime": 1786716480000_i64
        }))
        .unwrap();
        assert_eq!(quotas.len(), 1);
        assert_eq!(quotas[0].label, "近一周用量");
        assert!((quotas[0].percent - 79.13113).abs() < 1e-5);
        assert!(parse_usage(&json!({})).is_err());
        assert!(parse_usage(&json!({"per5HourPercentage": -0.1})).is_err());
        assert!(parse_usage(&json!({"per5HourPercentage": "unknown"})).is_err());
        let zero = parse_usage(&json!({"per1WeekPercentage": 0})).unwrap();
        assert_eq!(zero[0].percent, 0.0);
    }

    #[test]
    fn decodes_success_envelope_with_empty_error_code() {
        let value = json!({
            "code": "200",
            "data": {
                "DataV2": {
                    "ret": ["SUCCESS::接口调用成功"],
                    "data": {
                        "msg": "Success.",
                        "code": "SUCCESS",
                        "requestId": "fixture",
                        "success": true
                    }
                },
                "success": true,
                "httpStatus": 200,
                "errorCode": "",
                "api": USAGE_API,
                "errorMsg": ""
            },
            "httpStatusCode": "200",
            "successResponse": true
        });
        let data = decode_envelope(200, value).unwrap();
        let err = parse_usage(&data).unwrap_err();
        assert!(err.contains("未返回 Token Plan 个人版用量数据"), "{err}");
        assert!(!err.contains("HTTP"));
    }

    #[test]
    fn surfaces_service_message_when_failure_has_no_error_code() {
        let value = json!({
            "code": "200",
            "data": {
                "DataV2": {
                    "ret": ["SUCCESS::ok"],
                    "data": { "success": false, "message": "  额度接口暂不可用 " }
                },
                "success": true,
                "errorCode": ""
            },
            "successResponse": true
        });
        let err = decode_envelope(200, value).unwrap_err();
        assert!(err.contains("额度接口暂不可用"), "{err}");

        let failed_ret = json!({
            "data": { "DataV2": { "ret": ["FAIL::denied"], "data": { "success": true } } }
        });
        let err = decode_envelope(200, failed_ret).unwrap_err();
        assert!(err.contains("FAIL::denied"), "{err}");
    }

    #[test]
    fn login_status_comes_from_console_envelope() {
        let value = json!({
            "code": 0,
            "success": true,
            "data": { "loginStatus": "ALIYUN_LOGINED" }
        });
        assert_eq!(login_status(&value), Some("ALIYUN_LOGINED"));
        assert_eq!(login_status(&json!({})), None);
    }

    #[test]
    fn decodes_double_envelope_and_maps_auth_errors() {
        let ok = json!({
            "code": "200",
            "data": {
                "success": true,
                "DataV2": { "data": { "data": {
                    "per5HourPercentage": 0.5,
                    "per1WeekPercentage": 0.25
                } } }
            },
            "httpStatusCode": "200"
        });
        let data = decode_envelope(200, ok).unwrap();
        assert_eq!(parse_usage(&data).unwrap().len(), 2);

        let not_logined = json!({
            "code": "200",
            "data": {
                "success": false,
                "httpStatus": 200,
                "errorCode": "BailianGateway.Login.NotLogined"
            },
            "httpStatusCode": "200"
        });
        let e = decode_envelope(200, not_logined).unwrap_err();
        assert!(e.contains("登录凭证无效或已过期"));
        assert!(!e.contains("BailianGateway"));

        let team = json!({
            "code": "200",
            "data": { "success": false, "errorCode": "BailianGateway.Team.NotAuthorised" }
        });
        let e = decode_envelope(200, team).unwrap_err();
        assert!(e.contains("业务空间"));

        let success_false = json!({
            "code": "200",
            "data": { "success": false, "DataV2": { "data": { "data": { "per1WeekPercentage": 0.1 } } } }
        });
        assert!(decode_envelope(200, success_false).is_err());
    }

    #[test]
    fn success_envelope_with_inner_success_and_msg_shape() {
        let value = json!({
            "code": "200",
            "data": {
                "DataV2": {
                    "ret": ["SUCCESS::接口调用成功"],
                    "data": {
                        "msg": "Success.",
                        "code": "SUCCESS",
                        "data": {"per1WeekResetTime": 1786716480000_i64, "per1WeekPercentage": 0.7913113},
                        "success": true
                    }
                },
                "success": true,
                "api": USAGE_API
            },
            "successResponse": true
        });
        let data = decode_envelope(200, value).unwrap();
        assert_eq!(parse_usage(&data).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn missing_login_credential_never_claims_success() {
        let http = Http::new().unwrap();
        let snap = fetch(&cfg(None, Some(crate::models::AccessMode::Login)), &http).await;
        assert!(!snap.ok && snap.error.as_deref().unwrap().contains("登录获取"));
        assert!(snap.quotas.is_empty());
        assert!(
            probe(&cfg(None, Some(crate::models::AccessMode::Login)), &http)
                .await
                .is_err()
        );
    }

    #[test]
    fn access_key_pair_takes_precedence_over_console_tokens() {
        let mut c = cfg(
            Some("eyJlogin-token.payload.sig"),
            Some(crate::models::AccessMode::Login),
        );
        c.access_key_id = Some("LTAIdemo".into());
        c.access_key_secret = Some("demo-secret".into());
        assert!(matches!(
            credential(&c).unwrap(),
            Credential::AccessKey { .. }
        ));
        c.access_key_secret = None;
        assert!(credential(&c).err().is_some_and(|e| e.contains("同时填写")));
        c.access_key_id = None;
        assert!(matches!(credential(&c).unwrap(), Credential::Bearer(_)));
        c.access_key_id = Some("bad key".into());
        c.access_key_secret = Some("demo-secret".into());
        assert!(credential(&c).err().is_some_and(|e| e.contains("格式无效")));
    }

    #[tokio::test]
    async fn incomplete_access_key_pair_fails_without_network() {
        let http = Http::new().unwrap();
        let mut c = cfg(None, Some(crate::models::AccessMode::Login));
        c.access_key_id = Some("LTAIdemo".into());
        let snap = fetch(&c, &http).await;
        assert!(!snap.ok);
        assert!(snap.error.as_deref().unwrap().contains("同时填写"));
        assert!(probe(&c, &http).await.is_err());
    }

    #[tokio::test]
    async fn verify_token_rejects_cookie_credentials_before_network() {
        let http = Http::new().unwrap();
        let err = verify_token(&http, "login_aliyunid_ticket=abc123; sec_token=xyz")
            .await
            .unwrap_err();
        assert!(err.contains("访问令牌"));
    }
}
