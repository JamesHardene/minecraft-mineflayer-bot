use crate::config::normalize_url_input;
use crate::wiki::{
    extract_focus_keywords, mc_wiki_tool_def, search_minecraft_wiki, WikiSearchOptions,
};
use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const ANTHROPIC_VERSION: &str = "2023-06-01";

pub fn ai_protocol_label(proto: &str) -> &'static str {
    match proto {
        "auto" => "自动识别（优先 OpenAI Responses）",
        "openai_responses" => "OpenAI Responses (/v1/responses)",
        "openai_chat" => "OpenAI Chat Completions (/v1/chat/completions)",
        "anthropic" => "Anthropic Messages (/v1/messages)",
        "gemini" => "Google Gemini (/v1beta/models)",
        _ => "自动识别（优先 OpenAI Responses）",
    }
}

fn effort_budget(effort: &str) -> u64 {
    match effort {
        "minimal" => 1024,
        "low" => 2048,
        "medium" => 4096,
        "high" => 8192,
        "xhigh" => 16384,
        _ => 2048,
    }
}

fn shared_ai_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_max_idle_per_host(4)
            .build()
            .expect("failed to build reqwest AI client")
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct UrlAnalysis {
    pub url: String,
    pub kind: &'static str,
    pub detected_protocol: Option<&'static str>,
    pub base_url: String,
}

pub fn analyze_ai_url(raw_url: &str) -> UrlAnalysis {
    let url = normalize_url_input(raw_url);
    if url.is_empty() {
        return UrlAnalysis {
            url: String::new(),
            kind: "empty",
            detected_protocol: None,
            base_url: String::new(),
        };
    }

    let lower = url.to_ascii_lowercase();
    if lower.ends_with("/responses") {
        return UrlAnalysis {
            base_url: url[..url.len() - "/responses".len()].to_string(),
            url,
            kind: "full",
            detected_protocol: Some("openai_responses"),
        };
    }
    if lower.ends_with("/chat/completions") {
        return UrlAnalysis {
            base_url: url[..url.len() - "/chat/completions".len()].to_string(),
            url,
            kind: "full",
            detected_protocol: Some("openai_chat"),
        };
    }
    if lower.ends_with("/messages") {
        return UrlAnalysis {
            base_url: url[..url.len() - "/messages".len()].to_string(),
            url,
            kind: "full",
            detected_protocol: Some("anthropic"),
        };
    }

    static RE_GEMINI_FULL: OnceLock<Regex> = OnceLock::new();
    let re_gem_full = RE_GEMINI_FULL
        .get_or_init(|| Regex::new(r"(?i)/models/[^/]+:(?:stream)?generateContent(?:\?.*)?$").unwrap());
    if let Some(m) = re_gem_full.find(&url) {
        return UrlAnalysis {
            base_url: url[..m.start()].to_string(),
            url,
            kind: "full",
            detected_protocol: Some("gemini"),
        };
    }

    static RE_V1BETA: OnceLock<Regex> = OnceLock::new();
    let re_v1beta = RE_V1BETA.get_or_init(|| Regex::new(r"(?i)/v1beta(?:/models)?$").unwrap());
    if re_v1beta.is_match(&url) {
        let base = if lower.ends_with("/models") {
            url[..url.len() - "/models".len()].to_string()
        } else {
            url.clone()
        };
        return UrlAnalysis {
            url,
            kind: "gemini_base",
            detected_protocol: Some("gemini"),
            base_url: base,
        };
    }

    if lower.ends_with("/v1") {
        let detected = if lower.contains("anthropic.com") {
            Some("anthropic")
        } else {
            None
        };
        return UrlAnalysis {
            base_url: url.clone(),
            url,
            kind: "v1_base",
            detected_protocol: detected,
        };
    }

    if lower.contains("generativelanguage.googleapis.com") {
        return UrlAnalysis {
            base_url: format!("{}/v1beta", url),
            url,
            kind: "gemini_base",
            detected_protocol: Some("gemini"),
        };
    }

    if lower.contains("anthropic.com") {
        return UrlAnalysis {
            base_url: format!("{}/v1", url),
            url,
            kind: "root_or_prefix",
            detected_protocol: Some("anthropic"),
        };
    }

    UrlAnalysis {
        base_url: url.clone(),
        url,
        kind: "root_or_prefix",
        detected_protocol: None,
    }
}

fn has_version_suffix(base: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)/v\d+(?:alpha|beta)?$").unwrap())
        .is_match(base)
}

pub fn build_endpoint(raw_url: &str, protocol: &str, model: &str, stream: bool) -> String {
    let info = analyze_ai_url(raw_url);
    if info.url.is_empty() {
        return String::new();
    }
    let proto = if !protocol.is_empty() && protocol != "auto" {
        protocol
    } else {
        info.detected_protocol.unwrap_or("openai_responses")
    };

    if info.kind == "full" && info.detected_protocol == Some(proto) {
        if proto == "gemini" {
            static RE_GEN: OnceLock<Regex> = OnceLock::new();
            static RE_STREAM: OnceLock<Regex> = OnceLock::new();
            if stream {
                let base = RE_GEN
                    .get_or_init(|| Regex::new(r"(?i):generateContent$").unwrap())
                    .replace(&info.url, ":streamGenerateContent")
                    .into_owned();
                return if base.contains("alt=sse") {
                    base
                } else {
                    format!(
                        "{}{}alt=sse",
                        base,
                        if base.contains('?') { '&' } else { '?' }
                    )
                };
            } else {
                return RE_STREAM
                    .get_or_init(|| Regex::new(r"(?i):streamGenerateContent(?:\?.*)?$").unwrap())
                    .replace(&info.url, ":generateContent")
                    .into_owned();
            }
        }
        return info.url;
    }

    let mut base = if info.base_url.is_empty() {
        info.url.clone()
    } else {
        info.base_url
    };

    match proto {
        "openai_responses" => {
            if !has_version_suffix(&base) {
                base = format!("{}/v1", base);
            }
            format!("{}/responses", base)
        }
        "openai_chat" => {
            if !has_version_suffix(&base) {
                base = format!("{}/v1", base);
            }
            format!("{}/chat/completions", base)
        }
        "anthropic" => {
            if !has_version_suffix(&base) {
                base = format!("{}/v1", base);
            }
            format!("{}/messages", base)
        }
        "gemini" => {
            static RE_V1B: OnceLock<Regex> = OnceLock::new();
            if !RE_V1B
                .get_or_init(|| Regex::new(r"(?i)/v1(?:beta)?$").unwrap())
                .is_match(&base)
            {
                base = format!("{}/v1beta", base);
            }
            let raw_model = if model.trim().is_empty() {
                "gemini-2.5-flash"
            } else {
                model.trim()
            };
            let stripped = raw_model.strip_prefix("models/").unwrap_or(raw_model);
            let clean_model: String =
                url::form_urlencoded::byte_serialize(stripped.as_bytes()).collect();
            let action = if stream {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            format!("{}/models/{}:{}", base, clean_model, action)
        }
        _ => format!("{}/responses", base),
    }
}

fn parse_model_ids(protocol: &str, data: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |raw: &str, strip_models: bool| {
        let s = if strip_models {
            raw.strip_prefix("models/").unwrap_or(raw).trim()
        } else {
            raw.trim()
        };
        if !s.is_empty() && seen.insert(s.to_string()) {
            out.push(s.to_string());
        }
    };

    if protocol == "gemini" {
        if let Some(arr) = data.get("models").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    push(s, true);
                } else if let Some(s) = item
                    .get("name")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                {
                    push(s, true);
                }
            }
        }
        return out;
    }

    let arr = data
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| data.get("models").and_then(Value::as_array))
        .or_else(|| data.as_array());
    if let Some(list) = arr {
        for item in list {
            if let Some(s) = item.as_str() {
                push(s, false);
            } else if let Some(s) = item
                .get("id")
                .or_else(|| item.get("name"))
                .or_else(|| item.get("model"))
                .and_then(Value::as_str)
            {
                push(s, false);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeAttempt {
    pub protocol: String,
    pub models_url: String,
    pub ok: bool,
    pub status: u16,
    pub count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectProviderResult {
    pub ok: bool,
    pub url_kind: String,
    pub normalized_url: String,
    pub protocol: String,
    pub models_url: Option<String>,
    pub models: Vec<String>,
    pub attempts: Vec<ProbeAttempt>,
    pub error: Option<String>,
}

async fn probe_models_endpoint(
    url: &str,
    headers: &[(&str, String)],
    protocol: &str,
    timeout_ms: u64,
) -> (bool, u16, Vec<String>, Option<String>) {
    let mut req = shared_ai_client()
        .get(url)
        .timeout(Duration::from_millis(timeout_ms));
    for (k, v) in headers {
        req = req.header(*k, v);
    }
    match req.send().await {
        Ok(res) => {
            let status = res.status().as_u16();
            if !res.status().is_success() {
                return (false, status, Vec::new(), None);
            }
            let text = match res.text().await {
                Ok(t) => t,
                Err(e) => return (false, status, Vec::new(), Some(e.to_string())),
            };
            let data: Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(_) => return (false, status, Vec::new(), None),
            };
            let models = parse_model_ids(protocol, &data);
            if models.is_empty()
                && !data.get("data").map(Value::is_array).unwrap_or(false)
                && !data.get("models").map(Value::is_array).unwrap_or(false)
            {
                return (false, status, Vec::new(), None);
            }
            (true, status, models, None)
        }
        Err(e) => (false, 0, Vec::new(), Some(e.to_string())),
    }
}

pub async fn detect_ai_provider(
    api_url: &str,
    api_key: &str,
    preferred_protocol: &str,
    timeout_ms: u64,
) -> DetectProviderResult {
    let info = analyze_ai_url(api_url);
    if info.url.is_empty() {
        return DetectProviderResult {
            ok: false,
            url_kind: "empty".into(),
            normalized_url: String::new(),
            protocol: "openai_responses".into(),
            models_url: None,
            models: Vec::new(),
            attempts: Vec::new(),
            error: Some("API 地址不能为空".into()),
        };
    }

    let key = api_key.trim();
    let mut openai_headers = vec![("Accept", "application/json".to_string())];
    if !key.is_empty() {
        openai_headers.push(("Authorization", format!("Bearer {}", key)));
    }
    let mut anth_headers = vec![
        ("Accept", "application/json".to_string()),
        ("anthropic-version", ANTHROPIC_VERSION.to_string()),
    ];
    if !key.is_empty() {
        anth_headers.push(("x-api-key", key.to_string()));
    }
    let mut gem_headers = vec![("Accept", "application/json".to_string())];
    if !key.is_empty() {
        gem_headers.push(("x-goog-api-key", key.to_string()));
    }

    let base = if info.base_url.is_empty() {
        info.url.clone()
    } else {
        info.base_url.clone()
    };
    let has_v1 = has_version_suffix(&base);
    let v1_base = if has_v1 {
        base.clone()
    } else {
        format!("{}/v1", base)
    };
    let v1beta_base = if base.to_ascii_lowercase().ends_with("/v1beta") {
        base.clone()
    } else {
        let stripped = if base.to_ascii_lowercase().ends_with("/v1") {
            &base[..base.len() - 3]
        } else {
            base.as_str()
        };
        format!("{}/v1beta", stripped)
    };

    let mut probes: Vec<(&str, String, Vec<(&str, String)>)> = Vec::new();
    let mut add_probe = |proto: &'static str, murl: String, hdrs: &Vec<(&'static str, String)>| {
        if !probes.iter().any(|(p, u, _)| *p == proto && *u == murl) {
            probes.push((proto, murl, hdrs.clone()));
        }
    };

    let target_proto = if !preferred_protocol.is_empty() && preferred_protocol != "auto" {
        Some(preferred_protocol)
    } else {
        info.detected_protocol
    };

    match target_proto {
        Some("anthropic") => {
            add_probe("anthropic", format!("{}/models", v1_base), &anth_headers);
            add_probe(
                "openai_responses",
                format!("{}/models", v1_base),
                &openai_headers,
            );
        }
        Some("gemini") => {
            add_probe("gemini", format!("{}/models", v1beta_base), &gem_headers);
            add_probe(
                "openai_responses",
                format!("{}/models", v1_base),
                &openai_headers,
            );
        }
        Some("openai_chat") => {
            add_probe("openai_chat", format!("{}/models", v1_base), &openai_headers);
            if !has_v1 {
                add_probe("openai_chat", format!("{}/models", base), &openai_headers);
            }
        }
        Some("openai_responses") => {
            add_probe(
                "openai_responses",
                format!("{}/models", v1_base),
                &openai_headers,
            );
            if !has_v1 {
                add_probe(
                    "openai_responses",
                    format!("{}/models", base),
                    &openai_headers,
                );
            }
        }
        _ => {
            add_probe(
                "openai_responses",
                format!("{}/models", v1_base),
                &openai_headers,
            );
            if !has_v1 {
                add_probe(
                    "openai_responses",
                    format!("{}/models", base),
                    &openai_headers,
                );
            }
            add_probe("anthropic", format!("{}/models", v1_base), &anth_headers);
            add_probe("gemini", format!("{}/models", v1beta_base), &gem_headers);
        }
    }

    let mut attempts = Vec::new();
    for (proto, murl, hdrs) in probes {
        let (ok, status, models, err) =
            probe_models_endpoint(&murl, &hdrs, proto, timeout_ms).await;
        attempts.push(ProbeAttempt {
            protocol: proto.to_string(),
            models_url: murl.clone(),
            ok,
            status,
            count: models.len(),
            error: err,
        });
        if ok {
            let resolved = target_proto.unwrap_or(proto).to_string();
            return DetectProviderResult {
                ok: true,
                url_kind: info.kind.to_string(),
                normalized_url: info.url,
                protocol: resolved,
                models_url: Some(murl),
                models,
                attempts,
                error: None,
            };
        }
    }

    DetectProviderResult {
        ok: false,
        url_kind: info.kind.to_string(),
        normalized_url: info.url,
        protocol: target_proto.unwrap_or("openai_responses").to_string(),
        models_url: None,
        models: Vec::new(),
        attempts,
        error: Some("未能通过 /models 接口自动拉取模型列表（可能中转站禁用了 /models 或 Key/地址有误）".into()),
    }
}

pub fn clean_reply_text(text: &str) -> String {
    static RE_THINK: OnceLock<Regex> = OnceLock::new();
    static RE_CTRL: OnceLock<Regex> = OnceLock::new();
    let no_think = RE_THINK
        .get_or_init(|| Regex::new(r"(?is)<think>.*?</think>").unwrap())
        .replace_all(text, " ");
    let no_ctrl = RE_CTRL
        .get_or_init(|| Regex::new(r"[\r\n\t\x00-\x1f\x7f]+").unwrap())
        .replace_all(&no_think, " ");
    no_ctrl.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone)]
pub struct AiError {
    pub message: String,
    provider_detail: Option<String>,
    pub status: Option<u16>,
    pub protocol: String,
    pub tools_unsupported: bool,
    pub is_timeout: bool,
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for AiError {}

pub fn is_tools_unsupported_error(err: &AiError) -> bool {
    let Some(st) = err.status else {
        return false;
    };
    if ![400, 404, 422, 501].contains(&st) {
        return false;
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)tool|function|unsupported|not\s+supported|unknown\s+field|unrecognized")
            .unwrap()
    })
    .is_match(&err.message)
}

fn should_fallback_to_chat(err: &AiError) -> bool {
    let Some(st) = err.status else {
        return false;
    };
    if [404, 405, 501].contains(&st) {
        return true;
    }
    if st == 400 {
        static RE: OnceLock<Regex> = OnceLock::new();
        return RE
            .get_or_init(|| {
                Regex::new(r"(?i)unsupported|unknown\s+endpoint|not\s+found|responses").unwrap()
            })
            .is_match(&err.message);
    }
    false
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallLog {
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiResponse {
    pub ok: bool,
    pub protocol: String,
    pub endpoint: String,
    pub streamed: bool,
    pub reply: String,
    #[serde(default)]
    pub headers_ms: u64,
    #[serde(default)]
    pub first_data_ms: Option<u64>,
    #[serde(default)]
    pub text_events: usize,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    pub ttft_ms: u64,
    pub total_ms: u64,
    pub output_chars: usize,
    pub output_tokens: Option<u64>,
    pub estimated_tokens: bool,
    pub tokens_per_sec: f64,
    pub chars_per_sec: f64,
    pub fallback_used: Option<String>,
    pub tool_downgraded_from: Option<String>,
    pub tools_unsupported: bool,
    pub tools_silent_ignored: bool,
    pub tool_downgrade_attempted: bool,
    pub tool_downgrade_result: Option<String>,
    pub tool_calls: Vec<ToolCallLog>,
}

pub type ToolCallback<'a> = Box<
    dyn FnMut(String, Value) -> Pin<Box<dyn Future<Output = String> + Send + 'a>> + Send + 'a,
>;

#[derive(Debug, Clone)]
pub struct AiRequestOptions {
    pub api_url: String,
    pub api_key: String,
    pub protocol: String,
    pub model: String,
    pub system_prompt: String,
    pub messages: Vec<ChatMessage>,
    pub reasoning_effort: String,
    pub service_tier: String,
    pub max_tokens: u64,
    pub timeout_ms: u64,
    pub stream: bool,
    pub preview: Option<(tokio::sync::mpsc::Sender<String>, usize)>,
    pub allow_chat_fallback: Option<bool>,
    pub tools: Option<Vec<Value>>,
    pub first_round_tool_choice: Option<String>,
    pub downgrade_on_silent_tool_ignore: bool,
    pub max_tool_rounds: usize,
}

fn build_request_spec(
    opts: &AiRequestOptions,
    protocol: &str,
    stream: bool,
    raw_conversation: Option<&Vec<Value>>,
    tools: Option<&[Value]>,
    tool_choice: Option<&str>,
) -> Result<(String, Vec<(&'static str, String)>, Value), AiError> {
    let endpoint = build_endpoint(&opts.api_url, protocol, &opts.model, stream);
    if endpoint.is_empty() {
        return Err(AiError {
            message: "MC_AI_API_URL is not configured".into(),
            status: None,
            protocol: protocol.to_string(),
            tools_unsupported: false,
            provider_detail: None,
            is_timeout: false,
        });
    }

    let key = opts.api_key.trim();
    let effort = opts.reasoning_effort.trim().to_ascii_lowercase();
    let tier = opts.service_tier.trim();
    let has_tools = tools.map(|t| !t.is_empty()).unwrap_or(false);
    let resolved_tc = tool_choice
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");

    let mut headers = vec![("Content-Type", "application/json".to_string())];
    let body = match protocol {
        "openai_responses" => {
            if !key.is_empty() {
                headers.push(("Authorization", format!("Bearer {}", key)));
            }
            let input: Vec<Value> = match raw_conversation {
                Some(conv) => conv.clone(),
                None => opts
                    .messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": if m.role == "assistant" { "assistant" } else { "user" },
                            "content": m.content
                        })
                    })
                    .collect(),
            };
            let mut b = json!({
                "model": opts.model,
                "input": input,
                "max_output_tokens": opts.max_tokens,
                "stream": stream
            });
            if !opts.system_prompt.is_empty() {
                b["instructions"] = json!(opts.system_prompt);
            }
            if has_tools {
                let mapped: Vec<Value> = tools
                    .unwrap()
                    .iter()
                    .map(|t| {
                        json!({
                            "type": "function",
                            "name": t["name"],
                            "description": t["description"],
                            "parameters": t["parameters"]
                        })
                    })
                    .collect();
                b["tools"] = Value::Array(mapped);
                b["tool_choice"] = if matches!(resolved_tc, "auto" | "none" | "required") {
                    json!(resolved_tc)
                } else {
                    json!({ "type": "function", "name": resolved_tc })
                };
            }
            if !effort.is_empty() && effort != "auto" {
                b["reasoning"] = json!({ "effort": effort });
            }
            if !tier.is_empty() && !tier.eq_ignore_ascii_case("auto") {
                b["service_tier"] = json!(tier);
            }
            b
        }
        "openai_chat" => {
            if !key.is_empty() {
                headers.push(("Authorization", format!("Bearer {}", key)));
            }
            let chat_msgs: Vec<Value> = match raw_conversation {
                Some(conv) => conv.clone(),
                None => {
                    let mut arr = Vec::new();
                    if !opts.system_prompt.is_empty() {
                        arr.push(json!({ "role": "system", "content": opts.system_prompt }));
                    }
                    for m in &opts.messages {
                        arr.push(json!({
                            "role": if m.role == "assistant" { "assistant" } else { "user" },
                            "content": m.content
                        }));
                    }
                    arr
                }
            };
            let mut b = json!({
                "model": opts.model,
                "messages": chat_msgs,
                "max_tokens": opts.max_tokens,
                "temperature": 0.7,
                "stream": stream
            });
            if has_tools {
                let mapped: Vec<Value> = tools
                    .unwrap()
                    .iter()
                    .map(|t| {
                        json!({
                            "type": "function",
                            "function": {
                                "name": t["name"],
                                "description": t["description"],
                                "parameters": t["parameters"]
                            }
                        })
                    })
                    .collect();
                b["tools"] = Value::Array(mapped);
                b["tool_choice"] = if matches!(resolved_tc, "auto" | "none" | "required") {
                    json!(resolved_tc)
                } else {
                    json!({ "type": "function", "function": { "name": resolved_tc } })
                };
            }
            if stream {
                b["stream_options"] = json!({ "include_usage": true });
            }
            if !effort.is_empty() && effort != "auto" {
                b["reasoning_effort"] = json!(effort);
            }
            if !tier.is_empty() && !tier.eq_ignore_ascii_case("auto") {
                b["service_tier"] = json!(tier);
            }
            b
        }
        "anthropic" => {
            if !key.is_empty() {
                headers.push(("x-api-key", key.to_string()));
            }
            headers.push(("anthropic-version", ANTHROPIC_VERSION.to_string()));
            let anth_msgs: Vec<Value> = match raw_conversation {
                Some(conv) => conv.clone(),
                None => opts
                    .messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": if m.role == "assistant" { "assistant" } else { "user" },
                            "content": m.content
                        })
                    })
                    .collect(),
            };
            let mut b = json!({
                "model": opts.model,
                "messages": anth_msgs,
                "max_tokens": opts.max_tokens,
                "stream": stream
            });
            if !opts.system_prompt.is_empty() {
                b["system"] = json!(opts.system_prompt);
            }
            if has_tools {
                let mapped: Vec<Value> = tools
                    .unwrap()
                    .iter()
                    .map(|t| {
                        json!({
                            "name": t["name"],
                            "description": t["description"],
                            "input_schema": t["parameters"]
                        })
                    })
                    .collect();
                b["tools"] = Value::Array(mapped);
                if resolved_tc == "required" {
                    b["tool_choice"] = json!({ "type": "any" });
                } else if resolved_tc != "auto" && resolved_tc != "none" {
                    b["tool_choice"] = json!({ "type": "tool", "name": resolved_tc });
                }
            }
            if !effort.is_empty() && effort != "auto" && effort != "none" {
                let budget = effort_budget(&effort);
                b["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
                b["max_tokens"] = json!(opts.max_tokens.max(budget + 512));
            }
            b
        }
        "gemini" => {
            if !key.is_empty() {
                headers.push(("x-goog-api-key", key.to_string()));
            }
            let contents: Vec<Value> = match raw_conversation {
                Some(conv) => conv.clone(),
                None => opts
                    .messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": if m.role == "assistant" { "model" } else { "user" },
                            "parts": [{ "text": m.content }]
                        })
                    })
                    .collect(),
            };
            let mut gen_cfg = json!({
                "maxOutputTokens": opts.max_tokens,
                "temperature": 0.7
            });
            if !effort.is_empty() && effort != "auto" {
                let budget = if effort == "none" {
                    0
                } else {
                    effort_budget(&effort)
                };
                gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": budget });
            }
            let mut b = json!({
                "contents": contents,
                "generationConfig": gen_cfg
            });
            if !opts.system_prompt.is_empty() {
                b["systemInstruction"] = json!({ "parts": [{ "text": opts.system_prompt }] });
            }
            if has_tools {
                let decls: Vec<Value> = tools
                    .unwrap()
                    .iter()
                    .map(|t| {
                        json!({
                            "name": t["name"],
                            "description": t["description"],
                            "parameters": t["parameters"]
                        })
                    })
                    .collect();
                b["tools"] = json!([{ "functionDeclarations": decls }]);
                if resolved_tc == "required" {
                    b["toolConfig"] = json!({ "functionCallingConfig": { "mode": "ANY" } });
                } else if resolved_tc != "auto" && resolved_tc != "none" {
                    b["toolConfig"] = json!({
                        "functionCallingConfig": {
                            "mode": "ANY",
                            "allowedFunctionNames": [resolved_tc]
                        }
                    });
                }
            }
            b
        }
        other => {
            return Err(AiError {
                message: format!("Unsupported AI protocol: {}", other),
                status: None,
                protocol: other.to_string(),
                tools_unsupported: false,
                provider_detail: None,
                is_timeout: false,
            });
        }
    };

    Ok((endpoint, headers, body))
}

fn extract_text_non_stream(protocol: &str, data: &Value) -> (String, Option<u64>) {
    match protocol {
        "openai_responses" => {
            let text = if let Some(s) = data.get("output_text").and_then(Value::as_str) {
                s.to_string()
            } else if let Some(arr) = data.get("output").and_then(Value::as_array) {
                let mut parts = Vec::new();
                for item in arr {
                    if let Some(s) = item.get("text").and_then(Value::as_str) {
                        parts.push(s);
                    }
                    if let Some(content) = item.get("content").and_then(Value::as_array) {
                        for c in content {
                            let ty = c.get("type").and_then(Value::as_str).unwrap_or("");
                            if (ty == "output_text" || ty == "text") && c.get("text").is_some() {
                                if let Some(s) = c.get("text").and_then(Value::as_str) {
                                    parts.push(s);
                                }
                            }
                        }
                    }
                }
                parts.join("")
            } else {
                String::new()
            };
            let toks = data
                .get("usage")
                .and_then(|u| u.get("output_tokens"))
                .and_then(Value::as_u64);
            (text, toks)
        }
        "openai_chat" => {
            let content = data
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"));
            let text = match content {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|p| {
                        p.as_str()
                            .or_else(|| p.get("text").and_then(Value::as_str))
                    })
                    .collect::<Vec<_>>()
                    .join(""),
                _ => String::new(),
            };
            let toks = data
                .get("usage")
                .and_then(|u| u.get("completion_tokens"))
                .and_then(Value::as_u64);
            (text, toks)
        }
        "anthropic" => {
            let text = data
                .get("content")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            let toks = data
                .get("usage")
                .and_then(|u| u.get("output_tokens"))
                .and_then(Value::as_u64);
            (text, toks)
        }
        "gemini" => {
            let text = data
                .get("candidates")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|p| !p.get("thought").and_then(Value::as_bool).unwrap_or(false))
                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            let toks = data
                .get("usageMetadata")
                .and_then(|u| u.get("candidatesTokenCount"))
                .and_then(Value::as_u64);
            (text, toks)
        }
        _ => (String::new(), None),
    }
}

fn extract_stream_event(protocol: &str, payload: &Value) -> (String, Option<u64>) {
    match protocol {
        "openai_responses" => {
            let ty = payload.get("type").and_then(Value::as_str).unwrap_or("");
            let delta = if ty == "response.output_text.delta" {
                payload
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else if ty.is_empty() {
                payload
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            let toks = if ty == "response.completed" {
                payload
                    .get("response")
                    .and_then(|r| r.get("usage"))
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(Value::as_u64)
            } else {
                None
            };
            (delta, toks)
        }
        "openai_chat" => {
            let delta = payload
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("delta"))
                .and_then(|d| d.get("content"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let toks = payload
                .get("usage")
                .and_then(|u| u.get("completion_tokens"))
                .and_then(Value::as_u64);
            (delta, toks)
        }
        "anthropic" => {
            let ty = payload.get("type").and_then(Value::as_str).unwrap_or("");
            let delta = if ty == "content_block_delta"
                && payload
                    .get("delta")
                    .and_then(|d| d.get("type"))
                    .and_then(Value::as_str)
                    == Some("text_delta")
            {
                payload
                    .get("delta")
                    .and_then(|d| d.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            let toks = if ty == "message_delta" {
                payload
                    .get("usage")
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(Value::as_u64)
            } else {
                None
            };
            (delta, toks)
        }
        "gemini" => {
            let delta = payload
                .get("candidates")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|p| !p.get("thought").and_then(Value::as_bool).unwrap_or(false))
                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            let toks = payload
                .get("usageMetadata")
                .and_then(|u| u.get("candidatesTokenCount"))
                .and_then(Value::as_u64);
            (delta, toks)
        }
        _ => (String::new(), None),
    }
}

struct ExtractedToolCall {
    id: String,
    name: String,
    args: Value,
}

fn parse_args_value(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        _ => json!({}),
    }
}

fn extract_tool_calls(protocol: &str, data: &Value) -> Vec<ExtractedToolCall> {
    let mut out = Vec::new();
    match protocol {
        "openai_responses" => {
            if let Some(arr) = data.get("output").and_then(Value::as_array) {
                for (i, item) in arr.iter().enumerate() {
                    if item.get("type").and_then(Value::as_str) == Some("function_call") {
                        if let Some(name) = item.get("name").and_then(Value::as_str) {
                            let id = item
                                .get("call_id")
                                .or_else(|| item.get("id"))
                                .and_then(Value::as_str)
                                .map(String::from)
                                .unwrap_or_else(|| format!("call_{}", i));
                            out.push(ExtractedToolCall {
                                id,
                                name: name.to_string(),
                                args: parse_args_value(item.get("arguments")),
                            });
                        }
                    }
                }
            }
        }
        "openai_chat" => {
            if let Some(calls) = data
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("tool_calls"))
                .and_then(Value::as_array)
            {
                for (i, tc) in calls.iter().enumerate() {
                    if let Some(name) = tc
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(Value::as_str)
                    {
                        let id = tc
                            .get("id")
                            .and_then(Value::as_str)
                            .map(String::from)
                            .unwrap_or_else(|| format!("call_{}", i));
                        out.push(ExtractedToolCall {
                            id,
                            name: name.to_string(),
                            args: parse_args_value(
                                tc.get("function").and_then(|f| f.get("arguments")),
                            ),
                        });
                    }
                }
            }
        }
        "anthropic" => {
            if let Some(blocks) = data.get("content").and_then(Value::as_array) {
                for (i, b) in blocks.iter().enumerate() {
                    if b.get("type").and_then(Value::as_str) == Some("tool_use") {
                        if let Some(name) = b.get("name").and_then(Value::as_str) {
                            let id = b
                                .get("id")
                                .and_then(Value::as_str)
                                .map(String::from)
                                .unwrap_or_else(|| format!("toolu_{}", i));
                            out.push(ExtractedToolCall {
                                id,
                                name: name.to_string(),
                                args: parse_args_value(b.get("input")),
                            });
                        }
                    }
                }
            }
        }
        "gemini" => {
            if let Some(parts) = data
                .get("candidates")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for (i, p) in parts.iter().enumerate() {
                    if let Some(fc) = p.get("functionCall") {
                        if let Some(name) = fc.get("name").and_then(Value::as_str) {
                            out.push(ExtractedToolCall {
                                id: format!("{}_{}", name, i),
                                name: name.to_string(),
                                args: parse_args_value(fc.get("args")),
                            });
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn build_initial_conversation(
    protocol: &str,
    system_prompt: &str,
    messages: &[ChatMessage],
) -> Vec<Value> {
    match protocol {
        "openai_responses" | "anthropic" => messages
            .iter()
            .map(|m| {
                json!({
                    "role": if m.role == "assistant" { "assistant" } else { "user" },
                    "content": m.content
                })
            })
            .collect(),
        "openai_chat" => {
            let mut arr = Vec::new();
            if !system_prompt.is_empty() {
                arr.push(json!({ "role": "system", "content": system_prompt }));
            }
            for m in messages {
                arr.push(json!({
                    "role": if m.role == "assistant" { "assistant" } else { "user" },
                    "content": m.content
                }));
            }
            arr
        }
        "gemini" => messages
            .iter()
            .map(|m| {
                json!({
                    "role": if m.role == "assistant" { "model" } else { "user" },
                    "parts": [{ "text": m.content }]
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn append_tool_round(
    protocol: &str,
    mut conversation: Vec<Value>,
    raw_response: &Value,
    tool_results: &[(String, String, String)],
) -> Vec<Value> {
    match protocol {
        "openai_responses" => {
            if let Some(out) = raw_response.get("output").and_then(Value::as_array) {
                conversation.extend(out.iter().cloned());
            }
            for (id, _, output) in tool_results {
                conversation.push(json!({
                    "type": "function_call_output",
                    "call_id": id,
                    "output": output
                }));
            }
        }
        "openai_chat" => {
            let assistant_msg = raw_response
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("message"))
                .cloned()
                .unwrap_or_else(|| json!({ "role": "assistant", "content": "" }));
            conversation.push(assistant_msg);
            for (id, _, output) in tool_results {
                conversation.push(json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": output
                }));
            }
        }
        "anthropic" => {
            let assistant_content = raw_response
                .get("content")
                .cloned()
                .unwrap_or_else(|| json!([]));
            let user_blocks: Vec<Value> = tool_results
                .iter()
                .map(|(id, _, output)| {
                    json!({
                        "type": "tool_result",
                        "tool_use_id": id,
                        "content": output
                    })
                })
                .collect();
            conversation.push(json!({ "role": "assistant", "content": assistant_content }));
            conversation.push(json!({ "role": "user", "content": user_blocks }));
        }
        "gemini" => {
            let model_content = raw_response
                .get("candidates")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("content"))
                .cloned()
                .unwrap_or_else(|| json!({ "role": "model", "parts": [] }));
            let resp_parts: Vec<Value> = tool_results
                .iter()
                .map(|(_, name, output)| {
                    json!({
                        "functionResponse": {
                            "name": name,
                            "response": { "result": output }
                        }
                    })
                })
                .collect();
            conversation.push(model_content);
            conversation.push(json!({ "role": "user", "parts": resp_parts }));
        }
        _ => {}
    }
    conversation
}

fn prompt_tokens(v: &Value) -> Option<u64> {
    ["/usageMetadata/promptTokenCount", "/usage/prompt_tokens", "/usage/input_tokens",
     "/response/usage/input_tokens", "/message/usage/input_tokens"].iter()
        .find_map(|path| v.pointer(path).and_then(Value::as_u64))
}

// Provider messages and request URLs can echo credentials or private prompts.
// Only forward known response fields and locally generated descriptions.
pub(crate) fn transport_reason(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() { return "请求超时，请检查网络或增加超时时间。"; }
    if e.is_builder() { return "无法构造请求，请检查接口地址和请求头。"; }
    let mut source = std::error::Error::source(e);
    while let Some(cause) = source {
        let s = cause.to_string().to_ascii_lowercase();
        if s.contains("dns") || s.contains("lookup address") { return "DNS 解析失败，请检查域名和网络。"; }
        if s.contains("certificate") || s.contains("tls") { return "TLS 握手或证书验证失败，请检查证书和系统时间。"; }
        if s.contains("refused") || s.contains("10061") { return "目标拒绝连接，请检查端口和代理。"; }
        source = cause.source();
    }
    if e.is_connect() { "无法建立网络连接，请检查地址、端口和代理。" }
    else if e.is_decode() { "无法解析响应，请检查接口协议和返回格式。" }
    else { "请求发送或响应读取失败，连接可能已中断。" }
}

impl AiError {
    pub fn diagnostic(&self) -> String {
        let reason = match self.status {
            Some(code) => {
                let hint = match code {
                    401 => "身份验证失败，请检查 API 密钥。",
                    403 => "访问被拒绝，请检查模型权限。",
                    404 => "找不到接口或模型，请检查地址、协议和模型名称。",
                    429 => "请求受限，请检查额度或稍后再试。",
                    400 | 422 => "请求参数无效，请检查模型和协议。",
                    500..=599 => "服务端或网关出错，请稍后重试。",
                    _ => "服务未能处理请求。",
                };
                format!("HTTP {code}，{hint}")
            }
            None if self.is_timeout => "请求超时，请检查网络或增加超时时间。".into(),
            None if self.message.starts_with("Unsupported AI protocol") => "不支持该接口协议。".into(),
            None => self.message.clone(),
        };
        let detail = self.provider_detail.as_deref()
            .map(|message| format!(" 服务商说明：{message}")).unwrap_or_default();
        format!("{} · {reason}{detail}", ai_protocol_label(&self.protocol))
    }
}

fn provider_error_detail(data: &Value, api_key: &str) -> Option<String> {
    let message = ["/error/message", "/response/error/message", "/error_description", "/message", "/error/details/0/message"]
        .iter().filter_map(|path| data.pointer(path).and_then(Value::as_str))
        .map(str::trim).find(|message| !message.is_empty())?;
    let message = redact_ai_key(message, api_key);
    if message.is_empty() { return None; }
    Some(message.chars().map(|c| if c.is_control() { ' ' } else { c }).take(240).collect())
}

fn redact_ai_key(text: &str, api_key: &str) -> String {
    if api_key.is_empty() { text.into() } else { text.replace(api_key, "[API 密钥已隐藏]") }
}

fn has_response_error(data: &Value) -> bool {
    data.get("error").is_some_and(|e| !e.is_null())
        || data.pointer("/response/error").is_some_and(|e| !e.is_null())
        || matches!(data["type"].as_str(), Some("error" | "response.failed"))
}

fn response_issue(data: &Value) -> Option<&'static str> {
    for path in ["/promptFeedback/blockReason", "/candidates/0/finishReason",
                 "/choices/0/finish_reason", "/stop_reason", "/delta/stop_reason",
                 "/incomplete_details/reason", "/response/incomplete_details/reason",
                 "/error/code", "/error/status", "/error/type"] {
        match data.pointer(path).and_then(Value::as_str) {
            Some("MAX_TOKENS" | "max_tokens" | "length" | "max_output_tokens") =>
                return Some("达到输出上限（MAX_TOKENS），未生成可显示的正文。可降低推理强度或增加输出预算。"),
            Some("SAFETY" | "content_filter" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "RECITATION" | "SPII") =>
                return Some("服务的安全或内容策略拦截了请求或回复，请调整输入。"),
            Some("MALFORMED_FUNCTION_CALL" | "tool_calls" | "tool_use") =>
                return Some("模型返回了工具调用，没有可显示的正文。"),
            Some("model_not_found" | "NOT_FOUND") => return Some("找不到指定模型或接口。"),
            Some("invalid_api_key" | "UNAUTHENTICATED") => return Some("API 密钥验证失败。"),
            Some("insufficient_quota" | "RESOURCE_EXHAUSTED") => return Some("服务额度或请求配额已耗尽。"),
            _ => {}
        }
    }
    if data.pointer("/promptFeedback/blockReason").is_some() { return Some("服务拦截了输入（promptFeedback.blockReason）。"); }
    if has_response_error(data) {
        return Some("响应中包含 error 错误对象，服务未能完成请求。");
    }
    if data.pointer("/choices/0/message/refusal").is_some_and(Value::is_string) { return Some("模型拒绝了请求。"); }
    None
}

async fn execute_single_request(
    opts: &AiRequestOptions,
    protocol: &str,
    stream: bool,
    timeout_ms: u64,
    raw_conversation: Option<&Vec<Value>>,
    tools: Option<&[Value]>,
    tool_choice: Option<&str>,
) -> Result<(AiResponse, Option<Value>), AiError> {
    let (endpoint, headers, body) =
        build_request_spec(opts, protocol, stream, raw_conversation, tools, tool_choice)?;
    let started = Instant::now();

    let mut req = shared_ai_client()
        .post(&endpoint)
        .timeout(Duration::from_millis(timeout_ms))
        .json(&body);
    for (k, v) in headers {
        req = req.header(k, v);
    }

    let response = req.send().await.map_err(|e| AiError {
        message: transport_reason(&e).into(),
        status: None,
        protocol: protocol.to_string(),
        tools_unsupported: false,
        provider_detail: None,
        is_timeout: e.is_timeout(),
    })?;

    let http = response.status().as_u16();
    let invalid = |reason: &str, provider_detail| AiError {
        message: format!("HTTP {http} · {reason}"), protocol: protocol.into(),
        provider_detail,
        status: None, tools_unsupported: false, is_timeout: false,
    };
    let headers_ms = started.elapsed().as_millis() as u64;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let mut response = response;
        let mut body = Vec::new();
        while let Ok(Some(chunk)) = response.chunk().await {
            let remaining = (64 * 1024usize).saturating_sub(body.len());
            body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            if chunk.len() > remaining { break; }
        }
        let payload = serde_json::from_slice::<Value>(&body).ok();
        let provider_detail = payload.as_ref().and_then(|data| provider_error_detail(data, &opts.api_key));
        // Keep response text for protocol fallback detection. Only the selected
        // provider field and status are exposed by diagnostic().
        let safe_body = redact_ai_key(&String::from_utf8_lossy(&body), &opts.api_key);
        let snippet: String = safe_body.chars().take(260).collect();
        return Err(AiError {
            message: format!("HTTP {}: {}", status, snippet),
            provider_detail,
            status: Some(status),
            protocol: protocol.to_string(),
            tools_unsupported: false,
            is_timeout: false,
        });
    }

    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if !content_type.contains("text/event-stream") {
        let data: Value = response.json().await.map_err(|e| AiError {
            message: format!("HTTP {http} · {}", if content_type.contains("text/html") {
                "收到 HTML 网页，预期为 JSON，请检查 API 地址和代理。"
            } else if e.is_decode() { "无法解析 AI JSON 响应，请检查接口协议。" } else { transport_reason(&e) }),
            status: None,
            protocol: protocol.to_string(),
            tools_unsupported: false,
            provider_detail: None,
            is_timeout: e.is_timeout(),
        })?;
        let total_ms = started.elapsed().as_millis().max(1) as u64;
        let (text, output_tokens) = extract_text_non_stream(protocol, &data);
        let reply = clean_reply_text(&text);
        if has_response_error(&data) || (reply.is_empty() && tools.is_none_or(|_| extract_tool_calls(protocol, &data).is_empty())) {
            let reason = response_issue(&data).unwrap_or_else(|| {
                if !text.trim().is_empty() { "回复只包含被过滤的内容，没有可显示的正文。" }
                else if protocol == "gemini" && data.pointer("/candidates/0").is_none() { "响应缺少 candidates[0]，请检查是否支持 Gemini 原生协议。" }
                else if protocol == "gemini" { "candidates[0].content.parts 中没有可显示的文本，可能仅返回了思考内容。" }
                else { "JSON 响应中没有可显示的回复文本，请核对接口协议。" }
            });
            return Err(invalid(reason, provider_error_detail(&data, &opts.api_key)));
        }
        let chars = reply.chars().count();
        let est_tokens = output_tokens.unwrap_or_else(|| ((chars as f64) * 0.7).round().max(1.0) as u64);
        let secs = (total_ms as f64) / 1000.0;
        let resp = AiResponse {
            ok: true,
            protocol: protocol.to_string(),
            endpoint,
            streamed: false,
            reply,
            headers_ms, first_data_ms: None, text_events: 0, input_tokens: prompt_tokens(&data),
            ttft_ms: total_ms,
            total_ms,
            output_chars: chars,
            output_tokens,
            estimated_tokens: output_tokens.is_none(),
            tokens_per_sec: ((est_tokens as f64 / secs) * 10.0).round() / 10.0,
            chars_per_sec: ((chars as f64 / secs) * 10.0).round() / 10.0,
            fallback_used: None,
            tool_downgraded_from: None,
            tools_unsupported: false,
            tools_silent_ignored: false,
            tool_downgrade_attempted: false,
            tool_downgrade_result: None,
            tool_calls: Vec::new(),
        };
        return Ok((resp, Some(data)));
    }

    // SSE Streaming
    let mut byte_stream = response.bytes_stream();
    let mut buffer = Vec::<u8>::new();
    let mut first_data_ms = None;
    let mut text_events = 0;
    let mut input_tokens = None;
    let mut preview = opts.preview.as_ref();
    let mut raw_text = String::new();
    let mut ttft_ms: Option<u64> = None;
    let mut output_tokens: Option<u64> = None;

    let mut issue = None;
    let mut malformed = false;
    let mut stream_error = false;
    let mut stream_detail = None;
    let mut handle_line = |line: &str| {
        let trimmed = line.trim();
        if !trimmed.starts_with("data:") {
            return;
        }
        let data_str = trimmed[5..].trim();
        if data_str.is_empty() || data_str == "[DONE]" {
            return;
        }
        if let Ok(payload) = serde_json::from_str::<Value>(data_str) {
            if has_response_error(&payload) {
                stream_error = true;
                stream_detail = provider_error_detail(&payload, &opts.api_key).or(stream_detail.take());
            }
            issue = response_issue(&payload).or(issue);
            input_tokens = prompt_tokens(&payload).or(input_tokens);
            let (delta, toks) = extract_stream_event(protocol, &payload);
            if !delta.is_empty() {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started.elapsed().as_millis().max(1) as u64);
                }
                text_events += 1;
                raw_text.push_str(&delta);
                if let Some((tx, limit)) = preview {
                    if raw_text.contains('<') {
                        preview = None;
                    } else if raw_text.len() > *limit {
                        let clean = clean_reply_text(&raw_text);
                        if clean.chars().nth(*limit).is_some() {
                            let part: String = clean.chars().take(*limit).collect();
                            let _ = tx.try_send(part.trim().to_owned());
                            preview = None;
                        }
                    }
                }
            }
            if toks.is_some() {
                output_tokens = toks;
            }
        } else { malformed = true; }
    };

    while let Some(chunk) = byte_stream.next().await {
        let bytes = chunk.map_err(|e| AiError {
            message: transport_reason(&e).into(),
            status: None,
            protocol: protocol.to_string(),
            tools_unsupported: false,
            provider_detail: None,
            is_timeout: e.is_timeout(),
        })?;
        first_data_ms.get_or_insert_with(|| started.elapsed().as_millis() as u64);
        buffer.extend_from_slice(&bytes);
        let mut start = 0;
        for (i, byte) in buffer.iter().enumerate() {
            if *byte == b'\n' {
                handle_line(&String::from_utf8_lossy(&buffer[start..i]));
                start = i + 1;
            }
        }
        buffer.drain(..start);
    }
    if !buffer.is_empty() {
        handle_line(&String::from_utf8_lossy(&buffer));
    }

    let total_ms = started.elapsed().as_millis().max(1) as u64;
    let ttft = ttft_ms.unwrap_or(total_ms);
    let reply = clean_reply_text(&raw_text);
    if stream_error || reply.is_empty() {
        return Err(invalid(issue.unwrap_or(if stream_error { "流式响应返回错误事件。" }
            else if malformed { "流式响应的 data 字段不是有效 JSON。" }
            else { "流式响应结束，未收到可显示的文本事件，请检查协议或关闭流式输出后重试。" }), stream_detail));
    }
    let chars = reply.chars().count();
    let gen_ms = if total_ms.saturating_sub(ttft) > 30 {
        total_ms - ttft
    } else {
        total_ms
    };
    let gen_secs = (gen_ms as f64 / 1000.0).max(0.05);
    let est_tokens = output_tokens.unwrap_or_else(|| ((chars as f64) * 0.7).round().max(1.0) as u64);

    let resp = AiResponse {
        ok: true,
        protocol: protocol.to_string(),
        endpoint,
        streamed: true,
        reply,
        headers_ms, first_data_ms, text_events, input_tokens,
        ttft_ms: ttft,
        total_ms,
        output_chars: chars,
        output_tokens,
        estimated_tokens: output_tokens.is_none(),
        tokens_per_sec: ((est_tokens as f64 / gen_secs) * 10.0).round() / 10.0,
        chars_per_sec: ((chars as f64 / gen_secs) * 10.0).round() / 10.0,
        fallback_used: None,
        tool_downgraded_from: None,
        tools_unsupported: false,
        tools_silent_ignored: false,
        tool_downgrade_attempted: false,
        tool_downgrade_result: None,
        tool_calls: Vec::new(),
    };
    Ok((resp, None))
}

async fn execute_with_tools<'a>(
    opts: &AiRequestOptions,
    protocol: &str,
    timeout_ms: u64,
    on_tool_call: &mut ToolCallback<'a>,
) -> Result<AiResponse, AiError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut conversation =
        build_initial_conversation(protocol, &opts.system_prompt, &opts.messages);
    let mut tool_logs: Vec<ToolCallLog> = Vec::new();
    let tools_slice = opts.tools.as_deref().unwrap_or(&[]);
    let first_tc = opts.first_round_tool_choice.as_deref().unwrap_or("auto");

    for round in 0..=opts.max_tool_rounds {
        let remaining_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .max(3000) as u64;
        let allow_tools = round < opts.max_tool_rounds && !tools_slice.is_empty();
        let round_tc = if round == 0 { first_tc } else { "auto" };

        let req_res = execute_single_request(
            opts,
            protocol,
            false,
            remaining_ms,
            Some(&conversation),
            if allow_tools { Some(tools_slice) } else { None },
            if allow_tools { Some(round_tc) } else { None },
        )
        .await;

        let (mut res, raw_data) = match req_res {
            Ok(v) => v,
            Err(err) => {
                if round == 0
                    && allow_tools
                    && round_tc != "auto"
                    && matches!(err.status, Some(400) | Some(422))
                    && (err.message.to_ascii_lowercase().contains("tool_choice")
                        || err.message.to_ascii_lowercase().contains("toolconfig"))
                {
                    let rem = deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                        .max(3000) as u64;
                    execute_single_request(
                        opts,
                        protocol,
                        false,
                        rem,
                        Some(&conversation),
                        Some(tools_slice),
                        Some("auto"),
                    )
                    .await?
                } else {
                    return Err(err);
                }
            }
        };

        let calls = if allow_tools {
            raw_data
                .as_ref()
                .map(|d| extract_tool_calls(protocol, d))
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        if calls.is_empty() {
            res.tool_calls = tool_logs;
            return Ok(res);
        }

        let mut tool_results = Vec::new();
        for call in calls.into_iter().take(3) {
            let output = on_tool_call(call.name.clone(), call.args.clone()).await;
            tool_logs.push(ToolCallLog {
                name: call.name.clone(),
                args: call.args,
            });
            tool_results.push((call.id, call.name, output));
        }

        if let Some(ref rd) = raw_data {
            conversation = append_tool_round(protocol, conversation, rd, &tool_results);
        }
    }

    Err(AiError {
        message: "AI API exceeded tool call rounds without final reply".into(),
        status: None,
        protocol: protocol.to_string(),
        tools_unsupported: false,
        provider_detail: None,
        is_timeout: false,
    })
}

pub async fn send_ai_request<'a>(
    opts: AiRequestOptions,
    mut on_tool_call: Option<ToolCallback<'a>>,
) -> Result<AiResponse, AiError> {
    let info = analyze_ai_url(&opts.api_url);
    let requested = if !opts.protocol.is_empty() && opts.protocol != "auto" {
        opts.protocol.as_str()
    } else {
        info.detected_protocol.unwrap_or("openai_responses")
    };

    let allow_chat_fallback = opts.allow_chat_fallback.unwrap_or_else(|| {
        opts.protocol == "auto"
            || opts.protocol.is_empty()
            || (requested == "openai_responses" && info.kind != "full")
    });

    let use_tools = !opts.stream
        && opts.tools.as_ref().map(|t| !t.is_empty()).unwrap_or(false)
        && on_tool_call.is_some();
    let forced_tool = use_tools
        && opts
            .first_round_tool_choice
            .as_deref()
            .map(|tc| !tc.is_empty() && tc != "auto")
            .unwrap_or(false);
    let try_chat_on_tool_issue =
        forced_tool && requested == "openai_responses" && opts.downgrade_on_silent_tool_ignore;

    let started = Instant::now();
    let base_timeout_ms = opts.timeout_ms.max(3000);
    let remaining_timeout = || -> u64 {
        base_timeout_ms
            .saturating_sub(started.elapsed().as_millis() as u64)
            .max(8000)
    };

    let first_res = if use_tools {
        execute_with_tools(
            &opts,
            requested,
            base_timeout_ms,
            on_tool_call.as_mut().unwrap(),
        )
        .await
    } else {
        let result = execute_single_request(&opts, requested, opts.stream, base_timeout_ms, None, None, None).await;
        match result {
            Err(ref e) if opts.stream && opts.preview.is_some() && matches!(e.status, Some(400 | 404 | 405 | 415 | 422 | 501)) && started.elapsed().as_millis() < base_timeout_ms as u128 => {
                execute_single_request(&opts, requested, false, base_timeout_ms.saturating_sub(started.elapsed().as_millis() as u64).max(1), None, None, None).await
            }
            other => other,
        }.map(|(r, _)| r)
    };

    match first_res {
        Ok(mut res) => {
            if res.reply.is_empty() {
                return Err(AiError {
                    message: "AI API 返回了空内容".into(),
                    status: None,
                    protocol: requested.to_string(),
                    tools_unsupported: false,
                    provider_detail: None,
                    is_timeout: false,
                });
            }
            let tool_count = res.tool_calls.len();
            if try_chat_on_tool_issue && tool_count == 0 {
                let chat_attempt = execute_with_tools(
                    &opts,
                    "openai_chat",
                    remaining_timeout(),
                    on_tool_call.as_mut().unwrap(),
                )
                .await;
                match chat_attempt {
                    Ok(mut chat_res) if !chat_res.reply.is_empty() && !chat_res.tool_calls.is_empty() => {
                        chat_res.fallback_used = Some("openai_chat".into());
                        chat_res.tool_downgraded_from = Some("openai_responses".into());
                        chat_res.tools_silent_ignored = false;
                        return Ok(chat_res);
                    }
                    Ok(_) => {
                        res.tools_silent_ignored = true;
                        res.tool_downgrade_attempted = true;
                        res.tool_downgrade_result = Some("silent_ignore".into());
                        return Ok(res);
                    }
                    Err(chat_err) => {
                        res.tools_silent_ignored = true;
                        res.tool_downgrade_attempted = true;
                        res.tool_downgrade_result = Some(
                            if is_tools_unsupported_error(&chat_err) {
                                "unsupported"
                            } else {
                                "error"
                            }
                            .into(),
                        );
                        return Ok(res);
                    }
                }
            }
            res.tools_silent_ignored = forced_tool && tool_count == 0;
            Ok(res)
        }
        Err(err) => {
            let can_try_chat = requested == "openai_responses"
                && ((allow_chat_fallback && should_fallback_to_chat(&err))
                    || (try_chat_on_tool_issue && is_tools_unsupported_error(&err)));
            if can_try_chat {
                let downgraded_for_tools = use_tools && is_tools_unsupported_error(&err);
                let chat_res = if use_tools {
                    execute_with_tools(
                        &opts,
                        "openai_chat",
                        remaining_timeout(),
                        on_tool_call.as_mut().unwrap(),
                    )
                    .await
                } else {
                    execute_single_request(
                        &opts,
                        "openai_chat",
                        opts.stream,
                        remaining_timeout(),
                        None,
                        None,
                        None,
                    )
                    .await
                    .map(|(r, _)| r)
                };
                match chat_res {
                    Ok(mut r) => {
                        if r.reply.is_empty() {
                            return Err(AiError {
                                message: "AI API 返回了空内容".into(),
                                status: None,
                                protocol: "openai_chat".into(),
                                tools_unsupported: false,
                                provider_detail: None,
                                is_timeout: false,
                            });
                        }
                        let c = r.tool_calls.len();
                        r.fallback_used = Some("openai_chat".into());
                        if downgraded_for_tools {
                            r.tool_downgraded_from = Some("openai_responses".into());
                            r.tool_downgrade_attempted = true;
                        }
                        r.tools_silent_ignored = forced_tool && c == 0;
                        return Ok(r);
                    }
                    Err(mut chat_err) => {
                        if use_tools && is_tools_unsupported_error(&chat_err) {
                            chat_err.tools_unsupported = true;
                            chat_err.protocol = "openai_chat".into();
                        }
                        return Err(chat_err);
                    }
                }
            }

            let mut out_err = err;
            if use_tools && is_tools_unsupported_error(&out_err) {
                out_err.tools_unsupported = true;
            }
            Err(out_err)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolTestCallItem {
    pub name: String,
    pub query: String,
    pub titles: Vec<String>,
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolTestProtoResult {
    pub protocol: String,
    pub endpoint: String,
    pub status: String,
    pub supported: bool,
    pub elapsed_ms: u64,
    pub tool_calls: Vec<ToolTestCallItem>,
    pub reply: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSelfTestReport {
    pub prompt: String,
    pub model: String,
    pub wiki_base_url: String,
    pub results: Vec<ToolTestProtoResult>,
    pub recommended_protocol: Option<String>,
    pub recommendation: String,
}

#[allow(clippy::too_many_arguments)]
pub async fn run_ai_tool_self_test(
    api_url: &str,
    api_key: &str,
    protocol: &str,
    model: &str,
    reasoning_effort: &str,
    service_tier: &str,
    timeout_ms: u64,
    wiki_base_url: &str,
    wiki_timeout_ms: u64,
    prompt: &str,
) -> ToolSelfTestReport {
    let focus_keywords = extract_focus_keywords(prompt);
    let url_info = analyze_ai_url(api_url);
    let requested = if !protocol.is_empty() && protocol != "auto" {
        protocol
    } else {
        url_info.detected_protocol.unwrap_or("openai_responses")
    };
    let protocols_to_test: Vec<&str> = if requested == "openai_responses" {
        vec!["openai_responses", "openai_chat"]
    } else {
        vec![requested]
    };

    let system_prompt = format!(
        "你是一个 Minecraft 助手。必须先调用 search_minecraft_wiki 工具查询中文 Minecraft Wiki（{}）核实后再用简短中文回答，不要使用 Markdown。",
        wiki_base_url
    );
    let mut results = Vec::new();

    for proto in protocols_to_test {
        let started = Instant::now();
        let endpoint = build_endpoint(api_url, proto, model, false);
        let called_tools = std::sync::Arc::new(std::sync::Mutex::new(Vec::<ToolTestCallItem>::new()));
        let called_clone = called_tools.clone();
        let wiki_url_owned = wiki_base_url.to_string();
        let focus_owned = focus_keywords.clone();

        let opts = AiRequestOptions {
            api_url: api_url.to_string(),
            api_key: api_key.to_string(),
            protocol: proto.to_string(),
            model: model.to_string(),
            system_prompt: system_prompt.clone(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: prompt.to_string(),
            }],
            reasoning_effort: reasoning_effort.to_string(),
            service_tier: service_tier.to_string(),
            max_tokens: 220,
            timeout_ms,
            stream: false,
            preview: None,
            allow_chat_fallback: Some(false),
            tools: Some(vec![mc_wiki_tool_def()]),
            first_round_tool_choice: Some("search_minecraft_wiki".into()),
            downgrade_on_silent_tool_ignore: false,
            max_tool_rounds: 2,
        };

        let mut cb: ToolCallback<'_> = Box::new(move |tool_name: String, args: Value| {
            let called_ref = called_clone.clone();
            let w_url = wiki_url_owned.clone();
            let fk = focus_owned.clone();
            Box::pin(async move {
                if tool_name != "search_minecraft_wiki" {
                    return "未知工具".to_string();
                }
                let q = args
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if q.is_empty() {
                    return "查询关键词为空".to_string();
                }
                let wiki_res = search_minecraft_wiki(
                    &q,
                    WikiSearchOptions {
                        base_url: &w_url,
                        timeout_ms: wiki_timeout_ms,
                        focus_keywords: Some(fk),
                        ..Default::default()
                    },
                    |_, _| {},
                )
                .await;
                let titles: Vec<String> = wiki_res.pages.iter().map(|p| p.title.clone()).collect();
                called_ref.lock().unwrap().push(ToolTestCallItem {
                    name: tool_name,
                    query: q.clone(),
                    titles,
                    cached: wiki_res.cached,
                });
                if !wiki_res.context_text.is_empty() {
                    wiki_res.context_text
                } else {
                    format!("未在中文 Minecraft Wiki 找到与 \"{}\" 直接相关的词条。", q)
                }
            })
        });

        match execute_with_tools(&opts, proto, timeout_ms, &mut cb).await {
            Ok(res) => {
                let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
                let calls = called_tools.lock().unwrap().clone();
                let supported = !calls.is_empty();
                results.push(ToolTestProtoResult {
                    protocol: proto.to_string(),
                    endpoint,
                    status: if supported {
                        "supported".into()
                    } else {
                        "silent_ignore".into()
                    },
                    supported,
                    elapsed_ms,
                    tool_calls: calls,
                    reply: res.reply,
                    error: None,
                });
            }
            Err(err) => {
                let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
                let calls = called_tools.lock().unwrap().clone();
                results.push(ToolTestProtoResult {
                    protocol: proto.to_string(),
                    endpoint,
                    status: if is_tools_unsupported_error(&err) {
                        "unsupported".into()
                    } else {
                        "error".into()
                    },
                    supported: false,
                    elapsed_ms,
                    tool_calls: calls,
                    reply: String::new(),
                    error: Some(err.diagnostic()),
                });
            }
        }
    }

    let resp_res = results.iter().find(|r| r.protocol == "openai_responses");
    let chat_res = results.iter().find(|r| r.protocol == "openai_chat");
    let (recommended_protocol, recommendation) = if resp_res.map(|r| r.supported).unwrap_or(false) {
        (
            Some("openai_responses".into()),
            "OpenAI Responses 原生支持工具调用，可直接保持当前配置。".into(),
        )
    } else if chat_res.map(|r| r.supported).unwrap_or(false) {
        (
            Some("openai_chat".into()),
            if resp_res.is_some() {
                "OpenAI Responses 忽略/不支持 tools，但 Chat Completions 正常支持！建议将协议固定为 openai_chat 以省去降级耗时。".into()
            } else {
                "OpenAI Chat Completions 正常支持工具调用。".into()
            },
        )
    } else if let Some(ok_item) = results.iter().find(|r| r.supported) {
        (
            Some(ok_item.protocol.clone()),
            format!("{} 正常支持工具调用。", ok_item.protocol),
        )
    } else {
        (
            None,
            "当前网关/模型未响应工具调用，运行时会自动熔断并直走优化后的前置 Wiki 检索（不浪费首轮等待时间）。".into(),
        )
    };

    ToolSelfTestReport {
        prompt: prompt.to_string(),
        model: model.to_string(),
        wiki_base_url: wiki_base_url.to_string(),
        results,
        recommended_protocol,
        recommendation,
    }
}

// ============================================================================
// Incoming whisper parser
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingWhisper {
    pub sender: String,
    pub content: String,
}

fn is_valid_player_name(name: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\.?[A-Za-z0-9_]{2,16}$").unwrap())
        .is_match(name)
}

fn extract_player_name_from_segment(segment: &str) -> Option<String> {
    static RE_BRACKET: OnceLock<Regex> = OnceLock::new();
    static RE_PAREN: OnceLock<Regex> = OnceLock::new();
    static RE_ANGLE: OnceLock<Regex> = OnceLock::new();

    let s = RE_BRACKET
        .get_or_init(|| Regex::new(r"\[[^\]]*\]").unwrap())
        .replace_all(segment, " ");
    let s = RE_PAREN
        .get_or_init(|| Regex::new(r"\([^)]*\)").unwrap())
        .replace_all(&s, " ");
    let s = RE_ANGLE
        .get_or_init(|| Regex::new(r"[<>《》【】「」]").unwrap())
        .replace_all(&s, " ");

    for tok in s.split_whitespace().rev() {
        let candidate = tok.trim_matches(|c: char| matches!(c, ':' | '：' | ',' | '，' | '.'));
        if is_valid_player_name(candidate) {
            return Some(candidate.to_string());
        }
    }
    None
}

pub fn parse_incoming_whisper(
    plain_text: &str,
    json_message: Option<&Value>,
    bot_username: &str,
    custom_regex: Option<&Regex>,
) -> Option<IncomingWhisper> {
    let self_lower = bot_username.to_ascii_lowercase();
    let text = plain_text
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string();
    if text.is_empty() && json_message.is_none() {
        return None;
    }

    let accept = |raw_sender: &str, raw_content: &str| -> Option<IncomingWhisper> {
        let sender = if is_valid_player_name(raw_sender) {
            raw_sender.to_string()
        } else {
            extract_player_name_from_segment(raw_sender)?
        };
        let content = raw_content.trim().to_string();
        if content.is_empty() {
            return None;
        }
        if !self_lower.is_empty() && sender.to_ascii_lowercase() == self_lower {
            return None;
        }
        static RE_SYS: OnceLock<Regex> = OnceLock::new();
        if RE_SYS
            .get_or_init(|| Regex::new(r"(?i)^(?:me|you|console|server|system|我|你|系统)$").unwrap())
            .is_match(&sender)
        {
            return None;
        }
        Some(IncomingWhisper { sender, content })
    };

    if !text.is_empty() {
        if let Some(re) = custom_regex {
            if let Some(cap) = re.captures(&text) {
                if let (Some(m1), Some(m2)) = (cap.get(1), cap.get(2)) {
                    if let Some(parsed) = accept(m1.as_str(), m2.as_str()) {
                        return Some(parsed);
                    }
                }
            }
        }
    }

    if let Some(jm) = json_message {
        let key = jm.get("translate").and_then(Value::as_str);
        if key == Some("commands.message.display.outgoing") {
            return None;
        }
        if key == Some("commands.message.display.incoming") {
            if let Some(with_arr) = jm.get("with").and_then(Value::as_array) {
                if with_arr.len() >= 2 {
                    let s = crate::mc::codec::extract_chat_text(&with_arr[0]);
                    let c = crate::mc::codec::extract_chat_text(&with_arr[1]);
                    if let Some(parsed) = accept(&s, &c) {
                        return Some(parsed);
                    }
                }
            }
        }
    }

    if text.is_empty() {
        return None;
    }

    static RE_OUTGOING: OnceLock<Regex> = OnceLock::new();
    if RE_OUTGOING
        .get_or_init(|| {
            Regex::new(r"(?i)^(?:you\s+whisper\s+to\s+|你悄悄地对|\[(?:me|you|我)\s*(?:->|→|»)\s*)")
                .unwrap()
        })
        .is_match(&text)
    {
        return None;
    }

    static RE_P1: OnceLock<Regex> = OnceLock::new();
    static RE_P2: OnceLock<Regex> = OnceLock::new();
    static RE_P4: OnceLock<Regex> = OnceLock::new();

    let p1 = RE_P1.get_or_init(|| {
        Regex::new(r"(?i)^(.{1,48}?)\s+whispers(?:\s+to\s+you)?\s*[:：]\s*(.+)$").unwrap()
    });
    let p2 = RE_P2.get_or_init(|| {
        Regex::new(r"(?i)^(.{1,48}?)\s*(?:悄悄地?对你说|对你悄悄说|私聊你|私信你)\s*[:：]\s*(.+)$")
            .unwrap()
    });
    let target_alt = if !self_lower.is_empty() {
        format!("(?:me|you|我|你|{})", regex::escape(bot_username))
    } else {
        "(?:me|you|我|你)".to_string()
    };
    let p3 = Regex::new(&format!(
        r"(?i)^(?:\[?(?:私聊|私信|密语|悄悄话|msg|pm|whisper)\]?\s*)?[\[\(]?(.{{1,48}}?)\s*(?:->|→|»|-->)\s*{}[\]\)]?\s*[:：»>]?\s*(.+)$",
        target_alt
    ))
    .unwrap();
    let p4 = RE_P4.get_or_init(|| {
        Regex::new(r"(?i)^(?:\[?(?:私聊|私信|密语|msg|pm)\]?\s*)?(?:from|来自)\s+(.{1,48}?)\s*[:：»>]\s*(.+)$").unwrap()
    });

    for pat in [p1, p2, &p3, p4] {
        if let Some(cap) = pat.captures(&text) {
            if let (Some(m1), Some(m2)) = (cap.get(1), cap.get(2)) {
                if let Some(parsed) = accept(m1.as_str(), m2.as_str()) {
                    return Some(parsed);
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn ai_failures_report_provider_detail_and_content_rejection() {
        let provider: serde_json::Value = serde_json::from_str(r#"{"error":{"message":"API key rejected by provider"}}"#).unwrap();
        assert_eq!(provider_error_detail(&provider, "").as_deref(),Some("API key rejected by provider"));
        let blocked: serde_json::Value = serde_json::from_str(r#"{"candidates":[{"finishReason":"MAX_TOKENS"}]}"#).unwrap();
        assert!(response_issue(&blocked).unwrap().contains("输出上限"));
        let rejected: serde_json::Value = serde_json::from_str(r#"{"candidates":[{"finishReason":"SAFETY"}]}"#).unwrap();
        assert!(response_issue(&rejected).unwrap().contains("安全"));
    }
    use super::*;

    #[tokio::test]
    async fn gemini_sse_preview_before_eof_and_split_utf8() {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_url = format!("http://{}", listener.local_addr().unwrap());
        let (tx,mut rx) = tokio::sync::mpsc::channel(1);
        let opts = AiRequestOptions {
            api_url, api_key:"mock".into(), protocol:"gemini".into(), model:"test".into(),
            system_prompt:String::new(), messages:vec![ChatMessage { role:"user".into(), content:"你好".into() }],
            reasoning_effort:String::new(), service_tier:String::new(), max_tokens:100, timeout_ms:5000,
            stream:true, preview:Some((tx,2)), allow_chat_fallback:None, tools:None,
            first_round_tool_choice:None, downgrade_on_silent_tool_ignore:false, max_tool_rounds:0,
        };
        let server = tokio::spawn(async move {
            let (mut socket,_) = listener.accept().await.unwrap();
            let mut buf = [0;8192];
            let n = socket.read(&mut buf).await.unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).contains("streamGenerateContent"));
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
            let line = |text:&str| format!("data: {}\r\n\r\n",json!({"candidates":[{"content":{"parts":[{"thought":true,"text":"hidden"},{"text":text}]}}],"usageMetadata":{"promptTokenCount":8}}));
            let first = line("你好呀");
            let (a,b) = first.as_bytes().split_at(first.find('你').unwrap()+1);
            socket.write_all(a).await.unwrap();
            tokio::time::sleep(Duration::from_millis(15)).await;
            socket.write_all(b).await.unwrap();
            assert_eq!(rx.recv().await.unwrap(),"你好");
            socket.write_all(line("！").as_bytes()).await.unwrap();
        });
        let reply = send_ai_request(opts,None).await.unwrap();
        server.await.unwrap();
        assert_eq!(reply.reply,"你好呀！");
        assert_eq!(reply.text_events,2);
        assert_eq!(reply.input_tokens,Some(8));
    }

    #[tokio::test]
    async fn unsupported_stream_retries_with_regular_endpoint() {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_url = format!("http://{}", listener.local_addr().unwrap());
        let (tx,_rx) = tokio::sync::mpsc::channel(1);
        let opts = AiRequestOptions {
            api_url, api_key:"mock".into(), protocol:"gemini".into(), model:"test".into(),
            system_prompt:String::new(), messages:vec![ChatMessage { role:"user".into(), content:"你好".into() }],
            reasoning_effort:String::new(), service_tier:String::new(), max_tokens:100, timeout_ms:5000,
            stream:true, preview:Some((tx,2)), allow_chat_fallback:None, tools:None,
            first_round_tool_choice:None, downgrade_on_silent_tool_ignore:false, max_tool_rounds:0,
        };
        let server = tokio::spawn(async move {
            for (path,status,body) in [(":streamGenerateContent","404 Not Found","{}"),
                (":generateContent","200 OK",r#"{"candidates":[{"content":{"parts":[{"text":"正常"}]}}]}"#)] {
                let (mut socket,_) = listener.accept().await.unwrap();
                let mut buf = [0;8192];
                let n = socket.read(&mut buf).await.unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).contains(path));
                socket.write_all(format!("HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",status,body.len(),body).as_bytes()).await.unwrap();
            }
        });
        let reply = send_ai_request(opts,None).await.unwrap();
        server.await.unwrap();
        assert_eq!(reply.reply,"正常");
        assert!(!reply.streamed);
    }

    #[test]
    fn test_whisper_parsing() {
        let w = parse_incoming_whisper("[JamesHardener -> 我] 你好", None, "Pinkson", None).unwrap();
        assert_eq!(w.sender, "JamesHardener");
        assert_eq!(w.content, "你好");

        let w2 = parse_incoming_whisper("Steve whispers to you: 信标怎么用", None, "Pinkson", None).unwrap();
        assert_eq!(w2.sender, "Steve");
        assert_eq!(w2.content, "信标怎么用");

        assert!(parse_incoming_whisper("You whisper to Steve: hi", None, "Pinkson", None).is_none());
        assert!(parse_incoming_whisper("[Pinkson -> 我] hi", None, "Pinkson", None).is_none());
    }

    #[test]
    fn test_url_analysis() {
        assert_eq!(
            build_endpoint("api.example.com", "openai_responses", "gpt-4o-mini", false),
            "https://api.example.com/v1/responses"
        );
        assert_eq!(
            build_endpoint("https://api.example.com/v1", "openai_chat", "gpt-4o-mini", false),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            build_endpoint("https://api.anthropic.com", "auto", "claude-3-5-sonnet", false),
            "https://api.anthropic.com/v1/messages"
        );
    }
}
