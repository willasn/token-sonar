//! 应用内嵌 MCP Server。
//!
//! 把本机缓存的用量快照以只读工具暴露给 Claude / Cursor / Qoder 等 AI 客户端：
//! - Streamable HTTP，仅监听 `127.0.0.1`，每个请求校验 Bearer Token
//! - 只返回脱敏后的用量数据，绝不包含 API Key / 密码 / 会话凭证
//! - 生命周期跟随应用，可在设置页随时启停、改端口、重置令牌

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use rmcp::{tool, tool_handler, tool_router, ServerHandler};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::models::{LedgerEntry, McpConfig, ProviderConfig, UsageSnapshot};
use crate::storage::AppStore;

const BIND_HOST: &str = "127.0.0.1";
const PORT_FALLBACK: u16 = 10;
const DEFAULT_DAYS: usize = 30;
const MAX_DAYS: usize = 90;

// ---------------------------------------------------------------------------
// 运行状态
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub enabled: bool,
    pub running: bool,
    /// 实际监听端口（配置端口被占用时会顺延）
    pub port: u16,
    pub url: String,
    pub token: String,
    pub error: Option<String>,
}

struct RunningServer {
    port: u16,
    stop: oneshot::Sender<()>,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct Runtime {
    running: Option<RunningServer>,
    error: Option<String>,
}

struct ManagerInner {
    store: AppStore,
    runtime: Mutex<Runtime>,
}

#[derive(Clone)]
pub struct McpManager {
    inner: Arc<ManagerInner>,
}

impl McpManager {
    pub fn new(store: AppStore) -> Self {
        McpManager {
            inner: Arc::new(ManagerInner {
                store,
                runtime: Mutex::new(Runtime::default()),
            }),
        }
    }

    fn status_from(cfg: &McpConfig, runtime: &Runtime) -> McpStatus {
        let port = runtime.running.as_ref().map(|r| r.port).unwrap_or(cfg.port);
        McpStatus {
            enabled: cfg.enabled,
            running: runtime.running.is_some(),
            port,
            url: format!("http://{BIND_HOST}:{port}/mcp"),
            token: cfg.token.clone(),
            error: runtime.error.clone(),
        }
    }

    pub async fn status(&self, cfg: &McpConfig) -> McpStatus {
        let runtime = self.inner.runtime.lock().await;
        Self::status_from(cfg, &runtime)
    }

    /// 按最新配置重启服务；返回含实际端口与错误信息的状态。
    pub async fn apply(&self, cfg: &McpConfig) -> McpStatus {
        let mut runtime = self.inner.runtime.lock().await;

        if let Some(run) = runtime.running.take() {
            let _ = run.stop.send(());
            run.cancel.cancel();
            let mut task = run.task;
            if tokio::time::timeout(Duration::from_secs(2), &mut task)
                .await
                .is_err()
            {
                task.abort();
            }
        }
        runtime.error = None;

        if !cfg.enabled {
            return Self::status_from(cfg, &runtime);
        }

        if cfg.token.trim().is_empty() {
            runtime.error = Some("MCP 访问令牌为空，请在设置中重置令牌".into());
            return Self::status_from(cfg, &runtime);
        }

        let Some((listener, port)) = bind_listener(cfg.port).await else {
            runtime.error = Some(format!(
                "端口 {}~{} 都被占用，无法启动 MCP 服务",
                cfg.port,
                cfg.port.saturating_add(PORT_FALLBACK - 1)
            ));
            return Self::status_from(cfg, &runtime);
        };

        let cancel = CancellationToken::new();
        let store = self.inner.store.clone();
        let service = StreamableHttpService::new(
            move || Ok(TokenSonarMcp::new(store.clone())),
            LocalSessionManager::default().into(),
            StreamableHttpServerConfig::default().with_cancellation_token(cancel.child_token()),
        );

        let token = cfg.token.clone();
        let router = Router::new()
            .route_service("/mcp", service)
            .layer(middleware::from_fn_with_state(token, require_bearer));

        let (stop_tx, stop_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.await;
                })
                .await;
        });

        runtime.running = Some(RunningServer {
            port,
            stop: stop_tx,
            cancel,
            task,
        });
        Self::status_from(cfg, &runtime)
    }
}

async fn bind_listener(base: u16) -> Option<(TcpListener, u16)> {
    for offset in 0..PORT_FALLBACK {
        let port = base.saturating_add(offset);
        if port == 0 {
            continue;
        }
        if let Ok(listener) = TcpListener::bind((BIND_HOST, port)).await {
            return Some((listener, port));
        }
    }
    None
}

async fn require_bearer(State(token): State<String>, req: Request<Body>, next: Next) -> Response {
    let authorized = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(|value| secure_eq(value.trim(), token.trim()))
        .unwrap_or(false);

    if authorized {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response()
    }
}

fn secure_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn new_token() -> String {
    format!("ts_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

// ---------------------------------------------------------------------------
// Tauri 命令
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyMcpInput {
    pub enabled: bool,
    pub port: u16,
    #[serde(default)]
    pub regenerate_token: bool,
}

#[tauri::command]
pub async fn get_mcp_status(
    store: tauri::State<'_, AppStore>,
    manager: tauri::State<'_, McpManager>,
) -> Result<McpStatus, String> {
    let cfg = store.load_mcp_config();
    Ok(manager.status(&cfg).await)
}

#[tauri::command]
pub async fn apply_mcp_config(
    store: tauri::State<'_, AppStore>,
    manager: tauri::State<'_, McpManager>,
    input: ApplyMcpInput,
) -> Result<McpStatus, String> {
    if input.port < 1024 {
        return Err("端口需在 1024~65535 之间".into());
    }

    let mut cfg = store.load_mcp_config();
    cfg.enabled = input.enabled;
    cfg.port = input.port;
    if cfg.token.trim().is_empty() || input.regenerate_token {
        cfg.token = new_token();
    }
    store.save_mcp_config(&cfg)?;
    Ok(manager.apply(&cfg).await)
}

// ---------------------------------------------------------------------------
// MCP 工具实现（只读）
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct TokenSonarMcp {
    store: AppStore,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct UsageArgs {
    /// 账号 id；省略时返回全部账号
    #[serde(default)]
    provider_id: Option<String>,
    /// 最近多少天的逐日用量，默认 30，最大 90
    #[serde(default)]
    days: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct LedgerArgs {
    #[serde(default)]
    provider_id: Option<String>,
    /// 最多返回条数，默认 50，最大 500
    #[serde(default)]
    limit: Option<usize>,
}

#[tool_router]
impl TokenSonarMcp {
    fn new(store: AppStore) -> Self {
        Self { store }
    }

    #[tool(
        description = "List every AI provider account monitored by TokenSonar with its cached balance, today's and this month's usage, and refresh freshness. API keys and credentials are never returned.",
        annotations(read_only_hint = true)
    )]
    fn list_accounts(&self) -> Result<String, String> {
        let providers = self.store.load_providers();
        let snapshots = self.store.load_snapshots();

        let accounts: Vec<Value> = providers
            .iter()
            .map(|p| {
                let snap = snapshots.get(&p.id);
                json!({
                    "providerId": p.id,
                    "name": p.name,
                    "kind": p.kind.as_str(),
                    "enabled": p.enabled,
                    "currency": currency_of(p, snap),
                    "account": snap.and_then(|s| s.account.clone()),
                    "balance": snap.and_then(|s| s.balance),
                    "today": snap.and_then(|s| s.today.clone()),
                    "month": snap.and_then(|s| s.month.clone()),
                    "fetchedAt": snap.map(|s| s.fetched_at.clone()).unwrap_or_default(),
                    "lastRefreshOk": snap.map(|s| s.ok),
                    "lastRefreshError": snap.and_then(|s| s.error.clone()),
                    "quotaCount": snap.map(|s| s.quotas.len()).unwrap_or(0),
                })
            })
            .collect();

        to_json(json!({
            "accounts": accounts,
            "count": accounts.len(),
            "dataSource": "Last refresh snapshot cached on this device. Call refresh in the TokenSonar app to update.",
        }))
    }

    #[tool(
        description = "Aggregate usage across all accounts, grouped by currency: balances, today's and this month's requests/tokens/cost, top models and per-account cost ranking. Never add different currency groups together.",
        annotations(read_only_hint = true)
    )]
    fn get_overview(&self) -> Result<String, String> {
        let providers = self.store.load_providers();
        let snapshots = self.store.load_snapshots();

        #[derive(Default)]
        struct Group {
            currency: String,
            accounts: usize,
            enabled: usize,
            failed: usize,
            balance: f64,
            balance_known: usize,
            today_requests: f64,
            today_tokens: f64,
            today_cost: f64,
            month_requests: f64,
            month_tokens: f64,
            month_cost: f64,
            models: HashMap<String, (f64, f64, f64)>,
            ranking: Vec<(f64, f64, f64, String)>,
        }

        let mut groups: HashMap<String, Group> = HashMap::new();
        for p in &providers {
            let snap = snapshots.get(&p.id);
            let currency = currency_of(p, snap);
            let group = groups.entry(currency.clone()).or_insert_with(|| Group {
                currency,
                ..Default::default()
            });
            group.accounts += 1;
            if p.enabled {
                group.enabled += 1;
            }
            let Some(s) = snap else { continue };
            if !s.ok {
                group.failed += 1;
            }
            if let Some(balance) = s.balance {
                group.balance += balance;
                group.balance_known += 1;
            }
            if let Some(t) = &s.today {
                group.today_requests += t.requests;
                group.today_tokens += t.tokens;
                group.today_cost += t.cost;
                group
                    .ranking
                    .push((t.cost, t.tokens, t.requests, p.name.clone()));
            }
            if let Some(m) = &s.month {
                group.month_requests += m.requests;
                group.month_tokens += m.tokens;
                group.month_cost += m.cost;
            }
            for model in &s.models {
                let entry = group
                    .models
                    .entry(model.model.clone())
                    .or_insert((0.0, 0.0, 0.0));
                entry.0 += model.tokens;
                entry.1 += model.cost;
                entry.2 += model.requests;
            }
        }

        let mut currency_groups: Vec<Value> = groups
            .into_values()
            .map(|mut g| {
                g.ranking
                    .sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
                let ranking: Vec<Value> = g
                    .ranking
                    .iter()
                    .take(10)
                    .map(|(cost, tokens, requests, name)| {
                        json!({
                            "name": name,
                            "todayCost": cost,
                            "todayTokens": tokens,
                            "todayRequests": requests,
                        })
                    })
                    .collect();
                let mut models: Vec<(String, (f64, f64, f64))> = g.models.into_iter().collect();
                models.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
                let top_models: Vec<Value> = models
                    .iter()
                    .take(10)
                    .map(|(model, (tokens, cost, requests))| {
                        json!({
                            "model": model,
                            "tokens": tokens,
                            "cost": cost,
                            "requests": requests,
                        })
                    })
                    .collect();
                json!({
                    "currency": g.currency,
                    "accounts": g.accounts,
                    "enabledAccounts": g.enabled,
                    "failedAccounts": g.failed,
                    "balance": if g.balance_known > 0 { json!(g.balance) } else { Value::Null },
                    "knownBalanceAccounts": g.balance_known,
                    "today": {
                        "requests": g.today_requests,
                        "tokens": g.today_tokens,
                        "cost": g.today_cost,
                    },
                    "month": {
                        "requests": g.month_requests,
                        "tokens": g.month_tokens,
                        "cost": g.month_cost,
                    },
                    "topModels": top_models,
                    "ranking": ranking,
                })
            })
            .collect();
        currency_groups.sort_by(|a, b| {
            a["currency"]
                .as_str()
                .unwrap_or_default()
                .cmp(b["currency"].as_str().unwrap_or_default())
        });

        to_json(json!({
            "generatedAt": chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            "currencyGroups": currency_groups,
            "notes": [
                "Amounts are grouped by currency; do not add values across currency groups.",
                "Values come from the last refresh snapshot cached by TokenSonar and may be stale; see fetchedAt on each account.",
                "Costs are provider-reported amounts, not estimates made by TokenSonar."
            ],
        }))
    }

    #[tool(
        description = "Get detailed cached usage for one account or all accounts: balance, totals, today/month summary, quota windows, model breakdown, metrics and recent daily usage. Never includes credentials.",
        annotations(read_only_hint = true)
    )]
    fn get_usage(&self, Parameters(args): Parameters<UsageArgs>) -> Result<String, String> {
        let providers = self.store.load_providers();
        let snapshots = self.store.load_snapshots();
        let days = args.days.unwrap_or(DEFAULT_DAYS).clamp(1, MAX_DAYS);

        let selected: Vec<&ProviderConfig> = match args.provider_id.as_deref() {
            Some(id) => providers.iter().filter(|p| p.id == id).collect(),
            None => providers.iter().collect(),
        };
        if selected.is_empty() {
            if let Some(id) = args.provider_id {
                return Err(format!(
                    "unknown providerId `{id}`; call list_accounts to see valid ids"
                ));
            }
        }

        let accounts: Vec<Value> = selected
            .iter()
            .map(|p| {
                let snap = snapshots.get(&p.id);
                let mut days_slice = snap.map(|s| s.days.clone()).unwrap_or_default();
                if days_slice.len() > days {
                    days_slice = days_slice.split_off(days_slice.len() - days);
                }
                json!({
                    "providerId": p.id,
                    "name": p.name,
                    "kind": p.kind.as_str(),
                    "currency": currency_of(p, snap),
                    "account": snap.and_then(|s| s.account.clone()),
                    "balance": snap.and_then(|s| s.balance),
                    "balanceRaw": snap.and_then(|s| s.balance_raw),
                    "granted": snap.and_then(|s| s.granted),
                    "used": snap.and_then(|s| s.used),
                    "requestsTotal": snap.and_then(|s| s.requests_total),
                    "tokensTotal": snap.and_then(|s| s.tokens_total),
                    "today": snap.and_then(|s| s.today.clone()),
                    "month": snap.and_then(|s| s.month.clone()),
                    "quotas": snap.map(|s| s.quotas.clone()).unwrap_or_default(),
                    "models": snap.map(|s| s.models.clone()).unwrap_or_default(),
                    "metrics": snap.map(|s| s.metrics.clone()).unwrap_or_default(),
                    "days": days_slice,
                    "fetchedAt": snap.map(|s| s.fetched_at.clone()).unwrap_or_default(),
                    "lastRefreshOk": snap.map(|s| s.ok),
                    "lastRefreshError": snap.and_then(|s| s.error.clone()),
                    "supportsUsageApi": snap.map(|s| s.supports_usage_api).unwrap_or(false),
                })
            })
            .collect();

        to_json(json!({
            "accounts": accounts,
            "count": accounts.len(),
            "days": days,
        }))
    }

    #[tool(
        description = "List plan/quota windows (for example 5-hour, weekly or monthly limits) across accounts, sorted by usage percentage, including reset times.",
        annotations(read_only_hint = true)
    )]
    fn list_quotas(&self) -> Result<String, String> {
        let providers = self.store.load_providers();
        let snapshots = self.store.load_snapshots();

        let mut quotas: Vec<Value> = Vec::new();
        for p in &providers {
            let Some(snap) = snapshots.get(&p.id) else {
                continue;
            };
            let currency = currency_of(p, Some(snap));
            for q in &snap.quotas {
                quotas.push(json!({
                    "providerId": p.id,
                    "providerName": p.name,
                    "currency": currency,
                    "label": q.label,
                    "used": q.used,
                    "quota": q.quota,
                    "percent": q.percent,
                    "resetAt": q.reset_at,
                    "resetIn": q.reset_in,
                }));
            }
        }
        quotas.sort_by(|a, b| {
            b["percent"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&a["percent"].as_f64().unwrap_or(0.0))
        });

        to_json(json!({
            "quotas": quotas,
            "count": quotas.len(),
        }))
    }

    #[tool(
        description = "List local ledger entries (manually recorded usage for providers without a usage API), newest first.",
        annotations(read_only_hint = true)
    )]
    fn get_ledger(&self, Parameters(args): Parameters<LedgerArgs>) -> Result<String, String> {
        let providers = self.store.load_providers();
        let names: HashMap<String, String> = providers
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let limit = args.limit.unwrap_or(50).clamp(1, 500);

        let mut entries: Vec<LedgerEntry> = self
            .store
            .load_ledger()
            .into_iter()
            .filter(|e| {
                args.provider_id
                    .as_deref()
                    .map(|id| e.provider_id == id)
                    .unwrap_or(true)
            })
            .collect();
        entries.sort_by(|a, b| b.date.cmp(&a.date).then(b.created_at.cmp(&a.created_at)));
        let total = entries.len();
        entries.truncate(limit);

        let items: Vec<Value> = entries
            .iter()
            .map(|e| {
                json!({
                    "id": e.id,
                    "providerId": e.provider_id,
                    "providerName": names.get(&e.provider_id).cloned().unwrap_or_default(),
                    "date": e.date,
                    "model": e.model,
                    "promptTokens": e.prompt_tokens,
                    "completionTokens": e.completion_tokens,
                    "requests": e.requests,
                    "cost": e.cost,
                    "note": e.note,
                })
            })
            .collect();

        to_json(json!({
            "entries": items,
            "count": items.len(),
            "total": total,
        }))
    }
}

#[tool_handler(
    name = "token-sonar",
    instructions = "TokenSonar exposes locally cached AI provider usage. All tools are read-only. Amounts may be in different currencies and must not be summed across currency groups. Data freshness is reported per account via fetchedAt / lastRefreshOk."
)]
impl ServerHandler for TokenSonarMcp {}

fn currency_of(provider: &ProviderConfig, snapshot: Option<&UsageSnapshot>) -> String {
    snapshot
        .map(|s| s.currency.clone())
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| provider.currency.clone())
}

fn to_json(value: Value) -> Result<String, String> {
    serde_json::to_string_pretty(&value).map_err(|e| format!("serialize failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_shape() {
        let token = new_token();
        assert!(token.starts_with("ts_"));
        assert_eq!(token.len(), 3 + 64);
    }

    #[test]
    fn constant_time_compare_works() {
        assert!(secure_eq("abc", "abc"));
        assert!(!secure_eq("abc", "abd"));
        assert!(!secure_eq("abc", "ab"));
    }

    fn free_port() -> u16 {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap().port()
    }

    fn seed_store(store: &AppStore) {
        store
            .save_providers(&[serde_json::from_value(json!({
                "id": "p1",
                "name": "Test Relay",
                "kind": "newapi",
                "enabled": true,
                "currency": "CNY",
                "token": "sk-server-secret",
            }))
            .unwrap()])
            .unwrap();

        let mut snapshots = HashMap::new();
        snapshots.insert(
            "p1".to_string(),
            serde_json::from_value(json!({
                "providerId": "p1",
                "providerName": "Test Relay",
                "kind": "newapi",
                "currency": "CNY",
                "fetchedAt": "2026-12-07 10:00:00",
                "ok": true,
                "balance": 123.45,
                "today": { "requests": 3, "tokens": 1000, "cost": 1.2 },
                "month": { "requests": 10, "tokens": 5000, "cost": 6 },
                "days": [{ "date": "2026-12-07", "requests": 3, "tokens": 1000, "cost": 1.2 }],
                "models": [{ "model": "test-model", "requests": 3, "tokens": 1000, "cost": 1.2 }],
                "quotas": [{
                    "label": "5h",
                    "used": 100,
                    "quota": 500,
                    "percent": 20,
                    "resetAt": "2026-12-07 15:00",
                    "resetIn": "5 小时后重置"
                }],
                "apiKeys": [{ "name": "manual", "secret": "sk-hidden-secret", "source": "manual" }]
            }))
            .unwrap(),
        );
        store.save_snapshots(&snapshots).unwrap();
    }

    async fn rpc(
        client: &reqwest::Client,
        url: &str,
        token: &str,
        session: Option<&str>,
        body: Value,
    ) -> reqwest::Response {
        let mut req = client
            .post(url)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&body);
        if let Some(session) = session {
            req = req.header("Mcp-Session-Id", session);
        }
        req.send().await.unwrap()
    }

    #[tokio::test]
    async fn serves_tools_over_streamable_http() {
        let dir = std::env::temp_dir().join(format!("token-sonar-mcp-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = AppStore::for_test(dir.clone());
        seed_store(&store);

        let manager = McpManager::new(store);
        let cfg = McpConfig {
            enabled: true,
            port: free_port(),
            token: new_token(),
        };
        let status = manager.apply(&cfg).await;
        assert!(status.running, "server failed to start: {:?}", status.error);
        let url = status.url.clone();
        let client = reqwest::Client::new();

        // 未带令牌必须被拒绝
        let denied = client
            .post(&url)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(&json!({ "jsonrpc": "2.0", "id": 0, "method": "tools/list" }))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        let init = rpc(
            &client,
            &url,
            &cfg.token,
            None,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "token-sonar-test", "version": "1" }
                }
            }),
        )
        .await;
        assert_eq!(init.status(), StatusCode::OK);
        let session = init
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let init_body = init.text().await.unwrap();
        assert!(
            init_body.contains("token-sonar"),
            "unexpected init body: {init_body}"
        );

        let session = session.as_deref();

        let list = rpc(
            &client,
            &url,
            &cfg.token,
            session,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .await;
        let list_body = list.text().await.unwrap();
        for tool in [
            "list_accounts",
            "get_overview",
            "get_usage",
            "list_quotas",
            "get_ledger",
        ] {
            assert!(list_body.contains(tool), "tool {tool} missing: {list_body}");
        }

        let call = rpc(
            &client,
            &url,
            &cfg.token,
            session,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "get_overview", "arguments": {} }
            }),
        )
        .await;
        assert_eq!(call.status(), StatusCode::OK);
        let call_body = call.text().await.unwrap();
        assert!(
            call_body.contains("currencyGroups"),
            "unexpected tool body: {call_body}"
        );
        assert!(call_body.contains("test-model"));
        for secret in ["sk-server-secret", "sk-hidden-secret"] {
            assert!(!call_body.contains(secret), "leaked credential: {secret}");
        }

        let usage = rpc(
            &client,
            &url,
            &cfg.token,
            session,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "get_usage",
                    "arguments": { "providerId": "p1", "days": 7 }
                }
            }),
        )
        .await;
        assert_eq!(usage.status(), StatusCode::OK);
        let usage_body = usage.text().await.unwrap();
        assert!(
            usage_body.contains("123.45"),
            "unexpected usage body: {usage_body}"
        );
        for secret in ["sk-server-secret", "sk-hidden-secret"] {
            assert!(!usage_body.contains(secret), "leaked credential: {secret}");
        }

        let stopped = manager
            .apply(&McpConfig {
                enabled: false,
                ..cfg.clone()
            })
            .await;
        assert!(!stopped.running);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
