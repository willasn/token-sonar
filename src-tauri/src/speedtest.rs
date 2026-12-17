//! 大模型测速：流式调用 OpenAI 兼容接口，统计首 Token 延迟（TTFT）与生成吞吐。

use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::http::Http;

pub const DEFAULT_PROMPT: &str = "请用大约 200 字介绍一下你自己，输出中文。";
pub const DEFAULT_MAX_TOKENS: u32 = 256;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestResult {
    /// 实际调用的模型 ID
    pub model: String,
    /// 实际调用的接口地址
    pub endpoint: String,
    /// 是否收到流式（SSE）响应
    pub streamed: bool,
    /// 首 Token 延迟（毫秒）；非流式响应按总耗时计
    pub ttft_ms: u64,
    /// 从发起到结束的总耗时（毫秒）
    pub total_ms: u64,
    /// 生成阶段耗时（首 Token → 最后一个 Token，毫秒）
    pub generation_ms: u64,
    /// 输出 Token 数
    pub output_tokens: u64,
    /// 输入 Token 数（接口返回 usage 时才有）
    pub input_tokens: Option<u64>,
    /// 生成吞吐（Token / 秒）
    pub tokens_per_sec: f64,
    /// 输出字符数
    pub chars: u64,
    /// Token 数是否为估算值（接口未返回 usage）
    pub estimated_tokens: bool,
    /// 输出内容预览（截断）
    pub preview: String,
}

/// 测速支持的接口协议：决定请求体格式、鉴权头与流式响应解析方式。
/// 接口地址一律按用户填写的完整端点原样使用，不做路径补全。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    OpenAi,
    OpenAiResponses,
    Anthropic,
    Gemini,
}

impl Protocol {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "openai" => Ok(Self::OpenAi),
            "responses" | "openai-responses" | "openai_responses" => Ok(Self::OpenAiResponses),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            other => Err(format!("不支持的接口协议: {other}")),
        }
    }
}

/// 把用户填写的接口地址补全成可直接请求的完整端点。
///
/// 完整端点原样使用；只填基址时按协议补上路径。
/// Gemini 的模型写在 URL 里，因此始终以 `model` 参数为准替换旧模型。
fn resolve_endpoint(raw: &str, model: &str, protocol: Protocol) -> String {
    let raw = raw.trim();
    let (base, query) = match raw.split_once('?') {
        Some((b, q)) => (b.trim_end_matches('/'), Some(q)),
        None => (raw.trim_end_matches('/'), None),
    };
    if base.is_empty() {
        return raw.to_string();
    }
    let path = url_path(base);
    let has_path = !path.is_empty() && path != "/";

    match protocol {
        Protocol::OpenAi => {
            if base.ends_with("/chat/completions") {
                return raw.to_string();
            }
            let suffix = if has_path {
                "/chat/completions"
            } else {
                "/v1/chat/completions"
            };
            with_query(format!("{base}{suffix}"), query)
        }
        Protocol::OpenAiResponses => {
            if base.ends_with("/responses") {
                return raw.to_string();
            }
            let suffix = if has_path {
                "/responses"
            } else {
                "/v1/responses"
            };
            with_query(format!("{base}{suffix}"), query)
        }
        Protocol::Anthropic => {
            if base.ends_with("/messages") {
                return raw.to_string();
            }
            let suffix = if has_path {
                "/messages"
            } else {
                "/v1/messages"
            };
            with_query(format!("{base}{suffix}"), query)
        }
        Protocol::Gemini => {
            let prefix = if let Some(i) = base.find("/models/") {
                format!("{}/", &base[..i + "/models".len()])
            } else if base.ends_with("/models") {
                format!("{base}/")
            } else if base.ends_with("/v1beta") || base.ends_with("/v1") {
                format!("{base}/models/")
            } else {
                format!("{base}/v1beta/models/")
            };
            let q = match query {
                Some(q) if q.contains("alt=") => q.to_string(),
                Some(q) => format!("{q}&alt=sse"),
                None => "alt=sse".to_string(),
            };
            format!("{prefix}{model}:streamGenerateContent?{q}")
        }
    }
}

/// 取 URL 里的路径部分（不含协议与主机）。
fn url_path(url: &str) -> &str {
    let after = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    match after.find('/') {
        Some(i) => &after[i..],
        None => "",
    }
}

fn with_query(url: String, query: Option<&str>) -> String {
    match query {
        Some(q) if !q.is_empty() => format!("{url}?{q}"),
        _ => url,
    }
}

pub async fn run(
    url: &str,
    api_key: &str,
    model: &str,
    prompt: &str,
    max_tokens: u32,
    protocol: Protocol,
) -> Result<SpeedTestResult, String> {
    let endpoint = resolve_endpoint(url, model, protocol);
    let url = endpoint.as_str();

    let body = match protocol {
        Protocol::OpenAi => serde_json::json!({
            "model": model,
            "messages": [{ "role": "user", "content": prompt }],
            "temperature": 0.7,
            "max_tokens": max_tokens,
            "stream": true,
            "stream_options": { "include_usage": true },
        }),
        Protocol::OpenAiResponses => serde_json::json!({
            "model": model,
            "input": prompt,
            "max_output_tokens": max_tokens,
            "stream": true,
        }),
        Protocol::Anthropic => serde_json::json!({
            "model": model,
            "max_tokens": max_tokens,
            "messages": [{ "role": "user", "content": prompt }],
            "stream": true,
        }),
        Protocol::Gemini => serde_json::json!({
            "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
            "generationConfig": { "maxOutputTokens": max_tokens },
        }),
    };

    let mut bearer = None;
    let mut extra_headers: Vec<(&str, &str)> = Vec::new();
    match protocol {
        Protocol::OpenAi | Protocol::OpenAiResponses => bearer = Some(api_key),
        Protocol::Anthropic => {
            extra_headers.push(("x-api-key", api_key));
            extra_headers.push(("anthropic-version", "2023-06-01"));
        }
        Protocol::Gemini => extra_headers.push(("x-goog-api-key", api_key)),
    }

    let http = Http::new()?;
    let started = Instant::now();

    // 个别渠道不认识 stream_options，400 / 422 时去掉该参数重试一次
    let mut res = match http
        .post_stream_with(url, &body, bearer, &extra_headers)
        .await
    {
        Ok(r) => r,
        Err(e) if e.starts_with("HTTP 400") || e.starts_with("HTTP 422") => {
            let mut retry = body.clone();
            if let Some(obj) = retry.as_object_mut() {
                obj.remove("stream_options");
            }
            http.post_stream_with(url, &retry, bearer, &extra_headers)
                .await?
        }
        Err(e) => return Err(e),
    };

    let mut buf: Vec<u8> = Vec::new();
    let mut raw = String::new();

    let mut streamed = false;
    let mut finished = false;
    let mut first_at: Option<Duration> = None;
    let mut last_at = Duration::ZERO;
    let mut chars: u64 = 0;
    let mut text = String::new();
    let mut preview = String::new();
    let mut input_tokens: Option<u64> = None;
    let mut output_tokens: Option<u64> = None;
    let mut error_msg: Option<String> = None;

    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|e| format!("读取响应失败: {e}"))?
    {
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']).trim_start();
            if line.is_empty() {
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                // 部分渠道忽略 stream 参数，直接返回普通 JSON
                raw.push_str(line);
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                finished = true;
                break;
            }
            let Ok(v) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            streamed = true;
            if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
                error_msg = Some(error_text(err));
                continue;
            }
            // Responses API 的失败事件把错误放在 response.error 里
            if error_msg.is_none()
                && v.get("type").and_then(Value::as_str) == Some("response.failed")
            {
                if let Some(err) = v.get("response").and_then(|r| r.get("error")) {
                    error_msg = Some(error_text(err));
                }
            }
            let (in_tok, out_tok) = usage_of(protocol, &v);
            input_tokens = in_tok.or(input_tokens);
            output_tokens = out_tok.or(output_tokens);
            let (piece, visible) = delta_of(protocol, &v);
            if piece.is_empty() {
                continue;
            }
            chars += piece.chars().count() as u64;
            if text.chars().count() < 20_000 {
                text.push_str(&piece);
            }
            if preview.chars().count() < 240 {
                preview.push_str(&visible);
            }
            if first_at.is_none() {
                first_at = Some(started.elapsed());
            }
            last_at = started.elapsed();
        }
        if finished {
            break;
        }
    }

    // 收尾：非流式整体 JSON 常常没有行尾换行，缓冲区剩余内容按原始文本处理
    if !streamed && !buf.is_empty() {
        raw.push_str(String::from_utf8_lossy(&buf).trim());
    }

    // 非流式响应兜底：直接从完整 JSON 里取内容
    if !streamed && !raw.trim().is_empty() {
        if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
            let (full, in_tok, out_tok) = full_of(protocol, &v);
            if !full.is_empty() {
                text = full;
                preview = text.chars().take(240).collect();
                chars = text.chars().count() as u64;
            }
            input_tokens = in_tok.or(input_tokens);
            output_tokens = out_tok.or(output_tokens);
            if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
                error_msg = Some(error_text(err));
            }
        }
    }

    let total = started.elapsed();

    if text.is_empty() {
        return Err(
            error_msg.unwrap_or_else(|| "模型未返回内容，请检查模型 ID 与接口地址".to_string())
        );
    }

    let ttft = first_at.unwrap_or(total);
    let mut generation = last_at.saturating_sub(ttft);
    if generation.is_zero() {
        generation = total;
    }
    let estimated_tokens = output_tokens.is_none();
    let output = output_tokens.unwrap_or_else(|| estimate_tokens(&text));
    let tokens_per_sec = output as f64 / generation.as_secs_f64().max(0.001);

    Ok(SpeedTestResult {
        model: model.to_string(),
        endpoint: url.to_string(),
        streamed,
        ttft_ms: ttft.as_millis() as u64,
        total_ms: total.as_millis() as u64,
        generation_ms: generation.as_millis() as u64,
        output_tokens: output,
        input_tokens,
        tokens_per_sec: (tokens_per_sec * 10.0).round() / 10.0,
        chars,
        estimated_tokens,
        preview: preview.trim().to_string(),
    })
}

/// 取单条流式事件里的增量文本：`(全部文本, 可见文本)`。
/// 全部文本含推理内容（用于字符统计），可见文本只含正式回答（用于预览）。
fn delta_of(protocol: Protocol, v: &Value) -> (String, String) {
    match protocol {
        Protocol::OpenAi => {
            let Some(delta) = v
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("delta"))
            else {
                return (String::new(), String::new());
            };
            let answer = delta.get("content").map(text_of).unwrap_or_default();
            let reasoning = delta
                .get("reasoning_content")
                .map(text_of)
                .unwrap_or_default();
            (format!("{reasoning}{answer}"), answer)
        }
        Protocol::OpenAiResponses => {
            // 只有 response.output_text.delta 事件带正文增量
            if v.get("type").and_then(Value::as_str) != Some("response.output_text.delta") {
                return (String::new(), String::new());
            }
            let text = v
                .get("delta")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            (text.clone(), text)
        }
        Protocol::Anthropic => {
            let text = v
                .get("delta")
                .and_then(|d| d.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            (text.clone(), text)
        }
        Protocol::Gemini => {
            let text = gemini_text(v);
            (text.clone(), text)
        }
    }
}

/// 取 usage：`(输入 Token, 输出 Token)`，按协议区分字段位置。
fn usage_of(protocol: Protocol, v: &Value) -> (Option<u64>, Option<u64>) {
    let pick =
        |root: Option<&Value>, key: &str| root.and_then(|u| u.get(key)).and_then(Value::as_u64);
    match protocol {
        Protocol::OpenAi => (
            pick(v.get("usage"), "prompt_tokens"),
            pick(v.get("usage"), "completion_tokens"),
        ),
        Protocol::OpenAiResponses => {
            let usage = v
                .get("usage")
                .or_else(|| v.get("response").and_then(|r| r.get("usage")));
            (pick(usage, "input_tokens"), pick(usage, "output_tokens"))
        }
        Protocol::Anthropic => {
            let message_usage = v.get("message").and_then(|m| m.get("usage"));
            let input = pick(message_usage, "input_tokens")
                .or_else(|| pick(v.get("usage"), "input_tokens"));
            let output = pick(v.get("usage"), "output_tokens")
                .or_else(|| pick(message_usage, "output_tokens"));
            (input, output)
        }
        Protocol::Gemini => (
            pick(v.get("usageMetadata"), "promptTokenCount"),
            pick(v.get("usageMetadata"), "candidatesTokenCount"),
        ),
    }
}

/// 非流式整体响应解析：`(全文, 输入 Token, 输出 Token)`。
fn full_of(protocol: Protocol, v: &Value) -> (String, Option<u64>, Option<u64>) {
    match protocol {
        Protocol::OpenAi => {
            let text = v
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"))
                .map(text_of)
                .unwrap_or_default();
            let (input, output) = usage_of(protocol, v);
            (text, input, output)
        }
        Protocol::OpenAiResponses => {
            // 整体响应：output[].content[].text；部分兼容层也直接给 output_text
            let text = match v.get("output_text").and_then(Value::as_str) {
                Some(s) => s.to_string(),
                None => v
                    .get("output")
                    .and_then(Value::as_array)
                    .map(|items| {
                        let mut out = String::new();
                        for item in items {
                            let Some(content) = item.get("content").and_then(Value::as_array)
                            else {
                                continue;
                            };
                            for c in content {
                                if let Some(t) = c.get("text").and_then(Value::as_str) {
                                    out.push_str(t);
                                }
                            }
                        }
                        out
                    })
                    .unwrap_or_default(),
            };
            let (input, output) = usage_of(protocol, v);
            (text, input, output)
        }
        Protocol::Anthropic => {
            let text = v
                .get("content")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|it| it.get("text").and_then(Value::as_str))
                        .collect::<String>()
                })
                .unwrap_or_default();
            let (input, output) = usage_of(protocol, v);
            (text, input, output)
        }
        Protocol::Gemini => match v {
            // 未开 SSE 时 Gemini 会返回数组，逐条合并
            Value::Array(items) => {
                let mut text = String::new();
                let mut input = None;
                let mut output = None;
                for item in items {
                    let (part, i, o) = full_of(protocol, item);
                    text.push_str(&part);
                    input = i.or(input);
                    output = o.or(output);
                }
                (text, input, output)
            }
            _ => {
                let (input, output) = usage_of(protocol, v);
                (gemini_text(v), input, output)
            }
        },
    }
}

fn gemini_text(v: &Value) -> String {
    v.get("candidates")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|c| c.get("content"))
                .map(parts_text)
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn parts_text(content: &Value) -> String {
    content
        .get("parts")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .unwrap_or_default()
}

/// delta.content 可能是字符串，也可能是 `[{ "text": "..." }]` 数组。
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|i| i.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}

fn error_text(err: &Value) -> String {
    if let Some(s) = err.as_str() {
        return format!("接口返回错误: {s}");
    }
    let msg = err
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| err.get("msg").and_then(Value::as_str))
        .unwrap_or("未知错误");
    format!("接口返回错误: {msg}")
}

/// 粗略估算 Token：CJK 一个字约 1 token，其余 4 字符约 1 token。
fn estimate_tokens(text: &str) -> u64 {
    let mut cjk: u64 = 1;
    let mut other: u64 = 0;
    for ch in text.chars() {
        let c = ch as u32;
        let is_cjk = (0x3040..=0x30ff).contains(&c)      // 日文假名
            || (0x3400..=0x4dbf).contains(&c)            // 中文扩展 A
            || (0x4e00..=0x9fff).contains(&c)            // 中文常用
            || (0xf900..=0xfaff).contains(&c)            // 中文兼容
            || (0xac00..=0xd7af).contains(&c); // 韩文
        if is_cjk {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// 极简本地 HTTP/1.1 服务：按请求序号返回预设的 SSE 或 JSON 响应，
    /// 用于在不消耗真实凭证的情况下验证测速链路。
    enum Reply {
        Sse {
            /// 首包前的延迟，用来验证 TTFT 确实包含等待时间
            delay_ms: u64,
            /// 原样写入的 SSE 行（每条自带结尾空白，可为 `data: ...` 或 `event: ...`）
            events: Vec<String>,
        },
        Json(u16, String),
    }

    fn sse(value: serde_json::Value) -> String {
        format!("data: {value}\n\n")
    }

    fn mock_server(
        handler: impl Fn(usize, &str) -> Reply + Send + Sync + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口失败");
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = Arc::new(AtomicUsize::new(0));
        let reqs = Arc::clone(&requests);
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let handler = Arc::clone(&handler);
                let reqs = Arc::clone(&reqs);
                let idx = seen.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut stream = conn;
                    stream.set_read_timeout(Some(Duration::from_secs(3))).ok();
                    let req = read_request(&mut stream);
                    reqs.lock().unwrap().push(req.clone());
                    match handler(idx, &req) {
                        Reply::Sse { delay_ms, events } => {
                            write_sse(&mut stream, delay_ms, &events)
                        }
                        Reply::Json(code, body) => write_json(&mut stream, code, &body),
                    }
                });
            }
        });
        (
            format!("http://127.0.0.1:{port}/v1/chat/completions"),
            requests,
        )
    }

    fn read_request(stream: &mut TcpStream) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                if data.len() >= pos + 4 + content_length(&data[..pos]) {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    fn content_length(head: &[u8]) -> usize {
        String::from_utf8_lossy(head)
            .to_lowercase()
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }

    fn write_sse(stream: &mut TcpStream, delay_ms: u64, events: &[String]) {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
              Cache-Control: no-cache\r\nConnection: close\r\n\r\n",
        );
        let _ = stream.flush();
        std::thread::sleep(Duration::from_millis(delay_ms));
        for event in events {
            let _ = stream.write_all(event.as_bytes());
            let _ = stream.flush();
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = stream.shutdown(Shutdown::Write);
    }

    fn write_json(stream: &mut TcpStream, code: u16, body: &str) {
        let _ = write!(
            stream,
            "HTTP/1.1 {code} ERR\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
    }

    #[tokio::test]
    async fn measures_ttft_and_usage_from_stream() {
        let (url, requests) = mock_server(|_, _| Reply::Sse {
            delay_ms: 80,
            events: vec![
                sse(serde_json::json!({ "choices": [{ "delta": { "content": "你好" } }] })),
                sse(serde_json::json!({ "choices": [{ "delta": { "content": "，" } }] })),
                sse(serde_json::json!({ "choices": [{ "delta": { "content": "世界" } }] })),
                sse(serde_json::json!({
                    "choices": [],
                    "usage": { "prompt_tokens": 7, "completion_tokens": 42 }
                })),
                "data: [DONE]\n\n".to_string(),
            ],
        });

        let r = run(&url, "sk-test", "demo-model", "hi", 32, Protocol::OpenAi)
            .await
            .expect("流式请求应成功");

        assert!(r.streamed, "应识别为流式响应");
        assert_eq!(r.model, "demo-model");
        assert_eq!(r.endpoint, url);
        assert_eq!(r.input_tokens, Some(7));
        assert_eq!(r.output_tokens, 42);
        assert!(!r.estimated_tokens, "接口返回 usage 时不应标记为估算");
        assert!(
            r.ttft_ms >= 40,
            "TTFT 应包含服务端首包延迟，实际 {}ms",
            r.ttft_ms
        );
        assert!(r.total_ms >= r.ttft_ms, "总耗时不应小于 TTFT");
        assert_eq!(r.preview, "你好，世界");
        assert_eq!(r.chars, 5);
        assert!(r.tokens_per_sec > 0.0, "吞吐应为正数");

        let req = requests.lock().unwrap();
        assert!(req[0].contains("\"stream\":true"), "应请求流式输出");
        assert!(req[0].contains("include_usage"), "应请求 usage 统计");
        assert!(req[0].contains("Bearer sk-test"), "应带上 Bearer 凭证");
    }

    #[tokio::test]
    async fn retries_without_stream_options_on_400() {
        let (url, requests) = mock_server(|idx, _| {
            if idx == 0 {
                Reply::Json(
                    400,
                    r#"{"error":{"message":"stream_options not supported"}}"#.to_string(),
                )
            } else {
                Reply::Sse {
                    delay_ms: 10,
                    events: vec![
                        sse(serde_json::json!({ "choices": [{ "delta": { "content": "ok" } }] })),
                        sse(serde_json::json!({
                            "choices": [],
                            "usage": { "prompt_tokens": 2, "completion_tokens": 1 }
                        })),
                    ],
                }
            }
        });

        let r = run(&url, "sk-test", "m", "hi", 16, Protocol::OpenAi)
            .await
            .expect("去掉 stream_options 重试后应成功");
        assert!(r.streamed);

        let req = requests.lock().unwrap();
        assert_eq!(req.len(), 2, "400 后应重试一次");
        assert!(req[0].contains("stream_options"));
        assert!(
            !req[1].contains("stream_options"),
            "重试请求应去掉 stream_options"
        );
    }

    #[tokio::test]
    async fn falls_back_to_non_stream_json() {
        let body = serde_json::json!({
            "choices": [{ "message": { "content": "你好，世界" } }],
            "usage": { "prompt_tokens": 3, "completion_tokens": 5 }
        })
        .to_string();
        let (url, _) = mock_server(move |_, _| Reply::Json(200, body.clone()));

        let r = run(&url, "sk-test", "m", "hi", 16, Protocol::OpenAi)
            .await
            .expect("整体 JSON 也应解析成功");

        assert!(!r.streamed, "整体 JSON 应标记为非流式");
        assert_eq!(r.preview, "你好，世界");
        assert_eq!(r.input_tokens, Some(3));
        assert_eq!(r.output_tokens, 5);
    }

    #[tokio::test]
    async fn estimates_tokens_without_usage() {
        let (url, _) = mock_server(|_, _| Reply::Sse {
            delay_ms: 10,
            events: vec![sse(
                serde_json::json!({ "choices": [{ "delta": { "content": "你好世界" } }] }),
            )],
        });

        let r = run(&url, "sk-test", "m", "hi", 16, Protocol::OpenAi)
            .await
            .expect("无 usage 时应按字符估算");

        assert!(r.estimated_tokens, "无 usage 时应标记为估算值");
        assert_eq!(r.input_tokens, None);
        assert_eq!(r.output_tokens, 5, "4 个 CJK 字符 + 1 基数 ≈ 5");
    }

    #[tokio::test]
    async fn reports_http_error() {
        let (url, _) = mock_server(|_, _| {
            Reply::Json(401, r#"{"error":{"message":"invalid key"}}"#.to_string())
        });

        let err = run(&url, "bad-key", "m", "hi", 16, Protocol::OpenAi)
            .await
            .expect_err("401 应返回错误");
        assert!(err.contains("401"), "错误信息应包含状态码: {err}");
        assert!(
            err.contains("invalid key"),
            "错误信息应包含服务端原因: {err}"
        );
    }

    #[tokio::test]
    async fn parses_anthropic_stream() {
        let (url, requests) = mock_server(|_, _| Reply::Sse {
            delay_ms: 20,
            events: vec![
                sse(serde_json::json!({
                    "type": "message_start",
                    "message": { "usage": { "input_tokens": 11, "output_tokens": 1 } }
                })),
                sse(serde_json::json!({
                    "type": "content_block_delta",
                    "delta": { "type": "text_delta", "text": "你好" }
                })),
                sse(serde_json::json!({
                    "type": "content_block_delta",
                    "delta": { "type": "text_delta", "text": "世界" }
                })),
                sse(serde_json::json!({
                    "type": "message_delta",
                    "delta": { "stop_reason": "end_turn" },
                    "usage": { "output_tokens": 9 }
                })),
            ],
        });

        let r = run(&url, "sk-ant", "claude-demo", "hi", 64, Protocol::Anthropic)
            .await
            .expect("Anthropic 流式响应应成功");

        assert!(r.streamed);
        assert_eq!(r.preview, "你好世界");
        assert_eq!(r.input_tokens, Some(11));
        assert_eq!(r.output_tokens, 9, "应以 message_delta 的最终 usage 为准");
        assert_eq!(r.chars, 4);

        let req = requests.lock().unwrap();
        assert!(req[0].contains("x-api-key"), "应使用 x-api-key 鉴权");
        assert!(req[0].contains("anthropic-version"));
        assert!(!req[0].contains("Bearer"), "Anthropic 不应带 Bearer");
        assert!(req[0].contains("\"messages\""));
        assert!(!req[0].contains("stream_options"));
    }

    #[tokio::test]
    async fn parses_gemini_stream() {
        let (url, requests) = mock_server(|_, _| Reply::Sse {
            delay_ms: 20,
            events: vec![
                sse(serde_json::json!({
                    "candidates": [{ "content": { "parts": [{ "text": "你好" }] } }]
                })),
                sse(serde_json::json!({
                    "candidates": [{ "content": { "parts": [{ "text": "，世界" }] } }],
                    "usageMetadata": { "promptTokenCount": 4, "candidatesTokenCount": 6 }
                })),
            ],
        });

        let r = run(&url, "AIza-demo", "gemini-demo", "hi", 64, Protocol::Gemini)
            .await
            .expect("Gemini 流式响应应成功");

        assert!(r.streamed);
        assert_eq!(r.preview, "你好，世界");
        assert_eq!(r.input_tokens, Some(4));
        assert_eq!(r.output_tokens, 6);

        let req = requests.lock().unwrap();
        assert!(
            req[0].contains("x-goog-api-key"),
            "应使用 x-goog-api-key 鉴权"
        );
        assert!(req[0].contains("\"contents\""));
        assert!(req[0].contains("maxOutputTokens"));
    }

    #[tokio::test]
    async fn parses_gemini_array_response() {
        let body = serde_json::json!([
            { "candidates": [{ "content": { "parts": [{ "text": "ab" }] } }] },
            {
                "candidates": [{ "content": { "parts": [{ "text": "cd" }] } }],
                "usageMetadata": { "promptTokenCount": 2, "candidatesTokenCount": 3 }
            }
        ])
        .to_string();
        let (url, _) = mock_server(move |_, _| Reply::Json(200, body.clone()));

        let r = run(&url, "AIza-demo", "m", "hi", 64, Protocol::Gemini)
            .await
            .expect("Gemini 未开 SSE 的数组响应应能合并");

        assert!(!r.streamed);
        assert_eq!(r.preview, "abcd");
        assert_eq!(r.output_tokens, 3);
    }

    #[tokio::test]
    async fn parses_responses_stream() {
        let (url, requests) = mock_server(|_, _| Reply::Sse {
            delay_ms: 20,
            events: vec![
                sse(serde_json::json!({
                    "type": "response.created",
                    "response": { "id": "resp_1" }
                })),
                sse(serde_json::json!({
                    "type": "response.output_text.delta",
                    "delta": "你好"
                })),
                sse(serde_json::json!({
                    "type": "response.output_text.delta",
                    "delta": "世界"
                })),
                sse(serde_json::json!({
                    "type": "response.completed",
                    "response": { "usage": { "input_tokens": 5, "output_tokens": 9 } }
                })),
            ],
        });

        let r = run(
            &url,
            "sk-test",
            "gpt-demo",
            "hi",
            128,
            Protocol::OpenAiResponses,
        )
        .await
        .expect("Responses 流式响应应成功");

        assert!(r.streamed);
        assert_eq!(r.preview, "你好世界");
        assert_eq!(r.chars, 4);
        assert_eq!(r.input_tokens, Some(5));
        assert_eq!(r.output_tokens, 9);
        assert!(!r.estimated_tokens);

        let req = requests.lock().unwrap();
        assert!(
            req[0].contains("\"input\":\"hi\""),
            "Responses 应用 input 字段"
        );
        assert!(req[0].contains("max_output_tokens"));
        assert!(req[0].contains("\"stream\":true"));
        assert!(req[0].contains("Bearer sk-test"));
        assert!(!req[0].contains("\"messages\""));
        assert!(!req[0].contains("stream_options"));
    }

    #[tokio::test]
    async fn parses_responses_non_stream() {
        let body = serde_json::json!({
            "output": [{
                "type": "message",
                "content": [{ "type": "output_text", "text": "你好，世界" }]
            }],
            "usage": { "input_tokens": 3, "output_tokens": 5 }
        })
        .to_string();
        let (url, _) = mock_server(move |_, _| Reply::Json(200, body.clone()));

        let r = run(
            &url,
            "sk-test",
            "gpt-demo",
            "hi",
            64,
            Protocol::OpenAiResponses,
        )
        .await
        .expect("Responses 整体 JSON 应能解析");

        assert!(!r.streamed);
        assert_eq!(r.preview, "你好，世界");
        assert_eq!(r.input_tokens, Some(3));
        assert_eq!(r.output_tokens, 5);
    }

    #[test]
    fn resolves_base_endpoints() {
        // 只填基址时按协议补全路径
        assert_eq!(
            resolve_endpoint("https://api.deepseek.com", "m", Protocol::OpenAi),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            resolve_endpoint(
                "https://open.bigmodel.cn/api/paas/v4",
                "m",
                Protocol::OpenAi
            ),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            resolve_endpoint("https://host/v1/", "m", Protocol::OpenAiResponses),
            "https://host/v1/responses"
        );
        // 完整端点原样使用
        assert_eq!(
            resolve_endpoint(
                "https://host/custom/chat/completions",
                "m",
                Protocol::OpenAi
            ),
            "https://host/custom/chat/completions"
        );
        assert_eq!(
            resolve_endpoint("https://api.anthropic.com", "claude", Protocol::Anthropic),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            resolve_endpoint(
                "https://api.anthropic.com/v1",
                "claude",
                Protocol::Anthropic
            ),
            "https://api.anthropic.com/v1/messages"
        );
    }

    #[test]
    fn gemini_endpoint_uses_model_argument() {
        assert_eq!(
            resolve_endpoint("https://generativelanguage.googleapis.com", "gemini-2.0-flash", Protocol::Gemini),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse"
        );
        // 预设里写死的旧模型要被当前模型参数替换
        assert_eq!(
            resolve_endpoint(
                "https://generativelanguage.googleapis.com/v1beta/models/gemini-1.5-pro:streamGenerateContent?alt=sse",
                "gemini-2.0-flash",
                Protocol::Gemini
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse"
        );
    }

    #[test]
    fn parses_protocol_names() {
        assert_eq!(Protocol::parse("").unwrap(), Protocol::OpenAi);
        assert_eq!(Protocol::parse("OpenAI").unwrap(), Protocol::OpenAi);
        assert_eq!(
            Protocol::parse("responses").unwrap(),
            Protocol::OpenAiResponses
        );
        assert_eq!(
            Protocol::parse("openai-responses").unwrap(),
            Protocol::OpenAiResponses
        );
        assert_eq!(Protocol::parse("anthropic").unwrap(), Protocol::Anthropic);
        assert_eq!(Protocol::parse(" gemini ").unwrap(), Protocol::Gemini);
        assert!(Protocol::parse("grpc").is_err());
    }

    #[test]
    fn estimates_mixed_tokens() {
        assert_eq!(estimate_tokens("你好世界"), 5);
        assert_eq!(estimate_tokens("abcdefgh"), 3);
    }
}
