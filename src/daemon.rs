use crate::ai::{
    parse_incoming_whisper, send_ai_request, AiRequestOptions, ChatMessage, ToolCallback,
};
use crate::config::{BotConfig, Redactor};
use crate::mc::client::{run_session, ConnectOptions, McCommand, McEvent, PacketDebugEntry, SessionSettings};
use crate::wiki::{
    extract_focus_keywords, extract_wiki_query, mc_wiki_tool_def, search_minecraft_wiki,
    WikiSearchOptions,
};
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, OwnedSemaphorePermit, RwLock, Semaphore};
use tokio::time::sleep;

const CONTROL_LINE_LIMIT: usize = 8192;
const AI_TOOL_CAPABILITY_TTL: Duration = Duration::from_secs(30 * 60);
const AI_QUEUE_NOTICE_DELAY: Duration = Duration::from_millis(1000);
const AI_QUEUE_WAIT_MAX_MS: u64 = 15_000;
const AI_GLOBAL_CHAT_MIN_INTERVAL_MS: u64 = 350;
const AI_GLOBAL_CHAT_MAX_INTERVAL_MS: u64 = 2000;

fn global_ai_chat_interval(chunk_delay_ms: u64) -> Duration {
    Duration::from_millis(
        chunk_delay_ms.clamp(AI_GLOBAL_CHAT_MIN_INTERVAL_MS, AI_GLOBAL_CHAT_MAX_INTERVAL_MS),
    )
}

struct GlobalChatPacer {
    min_interval_ms: AtomicUsize,
    last_sent: tokio::sync::Mutex<Option<Instant>>,
}

impl GlobalChatPacer {
    fn new(min_interval: Duration) -> Self {
        Self {
            min_interval_ms: AtomicUsize::new(min_interval.as_millis() as usize),
            last_sent: tokio::sync::Mutex::new(None),
        }
    }

    async fn run_paced<F, Fut, T>(&self, stopping: &AtomicBool, send_fn: F) -> Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let mut last = self.last_sent.lock().await;
        if stopping.load(Ordering::Acquire) {
            bail!("bot is stopping");
        }
        if let Some(prev) = *last {
            let wait = Duration::from_millis(self.min_interval_ms.load(Ordering::Relaxed) as u64).saturating_sub(prev.elapsed());
            if !wait.is_zero() {
                sleep(wait).await;
            }
        }
        if stopping.load(Ordering::Acquire) {
            bail!("bot is stopping");
        }
        let res = send_fn().await;
        if res.is_ok() {
            *last = Some(Instant::now());
        }
        res
    }
}

fn max_ai_queue_waiters(max_concurrent: usize) -> usize {
    max_concurrent.saturating_mul(2).clamp(4, 16)
}

fn ai_queue_wait_timeout(ai_timeout_ms: u64) -> Duration {
    Duration::from_millis(ai_timeout_ms.clamp(3_000, AI_QUEUE_WAIT_MAX_MS))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PositionState {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotStatus {
    pub schema_version: u32,
    pub process_pid: u32,
    pub status: String,
    pub bot_username: String,
    pub bot_uuid: Option<String>,
    pub server_name: String,
    pub host: String,
    pub port: u16,
    pub server_address: String,
    pub auth: String,
    pub started_at: String,
    pub connected_at: Option<String>,
    pub disconnected_at: Option<String>,
    pub last_update_at: Option<String>,
    pub next_reconnect_at: Option<String>,
    pub reconnect_attempt: u32,
    // The backoff counter includes the first login. Only count actual retries for WinUI.
    #[cfg(windows)]
    #[serde(default)]
    pub reconnect_count: u32,
    pub latency_ms: Option<i32>,
    pub online_players: Option<usize>,
    #[cfg(windows)]
    pub max_players: Option<u32>,
    pub visible_players: Vec<String>,
    pub world: Option<String>,
    pub position: Option<PositionState>,
    pub last_error: Option<String>,
    pub kicked_reason: Option<String>,
}

impl BotStatus {
    fn new(cfg: &BotConfig) -> Self {
        Self {
            schema_version: 2,
            process_pid: std::process::id(),
            status: "starting".into(),
            bot_username: cfg.username.clone(),
            bot_uuid: None,
            server_name: cfg.server_name.clone(),
            host: cfg.host.clone(),
            port: cfg.port,
            server_address: format!("{}:{}", cfg.host, cfg.port),
            auth: cfg.auth.clone(),
            started_at: now_iso(),
            connected_at: None,
            disconnected_at: None,
            last_update_at: None,
            next_reconnect_at: None,
            reconnect_attempt: 0,
            #[cfg(windows)]
            reconnect_count: 0,
            latency_ms: None,
            online_players: None,
            #[cfg(windows)]
            max_players: None,
            visible_players: Vec::new(),
            world: None,
            position: None,
            last_error: None,
            kicked_reason: None,
        }
    }
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(windows)]
fn write_runtime_log(level: &str, event: &str, fields: &Value) {
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::windows::fs::OpenOptionsExt;
    let label = match event {
        "control tcp server listening" => "后台已启动",
        "connecting to minecraft server" => "正在连接服务器",
        "minecraft login completed" => "登录成功",
        "minecraft spawn completed" => "已进入世界",
        "server login command sent" => "已发送登录命令",
        "server login command failed" => "发送登录命令失败",
        "minecraft connection ended" => "已断开连接",
        "minecraft server kicked the bot" => "被服务器踢出",
        "minecraft client error" => "游戏连接失败",
        "runtime configuration reloaded" => "已应用运行中配置",
        "scheduled reconnect" => "已安排重连",
        "ai whisper reply sent" => "AI 自动回复已发送",
        "ai whisper reply failed" => "AI 自动回复失败",
        "ai chat delivery failed" => "AI 消息发送失败",
        "could not write status file" => "无法写入状态文件",
        "stopping daemon after kick; manual start required" => "踢出后已停止，需手动启动",
        _ if level == "error" || level == "warn" => event,
        _ => return,
    };
    let mut detail = String::new();
    for (key, title) in [("attempt","尝试次数"), ("delaySeconds","等待秒数"), ("reason","原因"), ("error","错误")] {
        if let Some(value) = fields.get(key) {
            if let Some(text) = value.as_str() {
                let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                detail.push_str(&format!(" · {title}：{text}"));
            } else if let Some(n) = value.as_u64() { detail.push_str(&format!(" · {title}：{n}")); }
        }
    }
    let path = crate::config::default_data_dir().join("runtime.log");
    let line = format!("[{}] [{}] [后台] {label}{}\n", chrono::Local::now().format("%F %T%.3f %:z"),
        level.to_uppercase(), detail.chars().take(1000).collect::<String>());
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let append = |mut file: std::fs::File| -> std::io::Result<()> {
        if file.metadata()?.len() + line.len() as u64 > MAX_BYTES {
            let mut tail = vec![0; (MAX_BYTES / 2) as usize];
            file.seek(SeekFrom::End(-(tail.len() as i64)))?;
            file.read_exact(&mut tail)?;
            file.seek(SeekFrom::Start(0))?;
            if let Some(index) = tail.iter().position(|&byte| byte == b'\n') {
                file.write_all(&tail[index + 1..])?;
            }
            let length = file.stream_position()?;
            file.set_len(length)?;
        }
        file.seek(SeekFrom::End(0))?;
        file.write_all(line.as_bytes())
    };
    // FILE_SHARE_READ allows diagnostics readers and serializes the two writers.
    for attempt in 0..4 {
        match std::fs::OpenOptions::new().read(true).write(true).create(true)
            .truncate(false).share_mode(1).open(&path) {
            Ok(file) => { let _ = append(file); break; }
            Err(error) if error.raw_os_error() == Some(32) && attempt < 3 =>
                std::thread::sleep(Duration::from_millis(8)),
            Err(_) => break,
        }
    }
}

fn log_json(redactor: &Redactor, level: &str, message: &str, mut details: Value) {
    let mut map = serde_json::Map::new();
    map.insert("time".into(), Value::String(now_iso()));
    map.insert("level".into(), Value::String(level.into()));
    map.insert("message".into(), Value::String(message.into()));
    if let Value::Object(extra) = details.take() {
        for (k, v) in extra {
            map.insert(k, v);
        }
    }
    let redacted = redactor.redact_value(&Value::Object(map));
    #[cfg(windows)]
    if std::env::var_os("MCBOT_DESKTOP_LOG").is_some() {
        write_runtime_log(level, message, &redacted);
    }
    println!("{}", redacted);
}

#[derive(Debug, Clone)]
struct WikiSnapshot {
    titles: Vec<String>,
    context_text: String,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct PlayerAiHistory {
    updated_at: Instant,
    messages: Vec<ChatMessage>,
    last_wiki: Option<WikiSnapshot>,
}

#[derive(Debug, Clone)]
struct CachedToolCapability {
    mode: String, // "chat_tools" | "pre_search"
    reason: String,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct PendingFollowup {
    sender: String,
    content: String,
    noticed: bool,
}

fn stash_pending_followup(
    pending: &mut HashMap<String, PendingFollowup>,
    player_key: &str,
    sender: &str,
    content: &str,
) -> bool {
    const MAX_PENDING_CHARS: usize = 300;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(existing) = pending.get_mut(player_key) {
        existing.sender = sender.to_string();
        let combined = format!("{}；{}", existing.content, trimmed);
        existing.content = combined.chars().take(MAX_PENDING_CHARS).collect();
        if existing.noticed {
            false
        } else {
            existing.noticed = true;
            true
        }
    } else {
        pending.insert(
            player_key.to_string(),
            PendingFollowup {
                sender: sender.to_string(),
                content: trimmed.chars().take(MAX_PENDING_CHARS).collect(),
                noticed: true,
            },
        );
        true
    }
}

struct AiRuntimeState {
    histories: HashMap<String, PlayerAiHistory>,
    last_reply_at: HashMap<String, Instant>,
    in_flight_players: HashSet<String>,
    pending_followups: HashMap<String, PendingFollowup>,
    global_request_times: VecDeque<Instant>,
    tool_cap_cache: HashMap<String, CachedToolCapability>,
    queued_requests: usize,
    latencies: VecDeque<u64>,
    successful_conversations: u64,
    ttft_sum_ms: u64,
}

impl AiRuntimeState {
    fn new() -> Self {
        Self {
            histories: HashMap::new(),
            last_reply_at: HashMap::new(),
            in_flight_players: HashSet::new(),
            pending_followups: HashMap::new(),
            global_request_times: VecDeque::new(),
            tool_cap_cache: HashMap::new(),
            queued_requests: 0,
            latencies: VecDeque::new(),
            successful_conversations: 0,
            ttft_sum_ms: 0,
        }
    }

    fn prune_histories(&mut self, ttl: Duration) {
        let now = Instant::now();
        self.histories
            .retain(|_, v| now.duration_since(v.updated_at) <= ttl);
    }

    fn check_global_rate_limit(&mut self, max_rpm: usize, max_rph: usize) -> Option<&'static str> {
        let now = Instant::now();
        let hour = Duration::from_secs(3600);
        while let Some(&front) = self.global_request_times.front() {
            if now.duration_since(front) > hour {
                self.global_request_times.pop_front();
            } else {
                break;
            }
        }
        if max_rph > 0 && self.global_request_times.len() >= max_rph {
            return Some("rph_limit");
        }
        if max_rpm > 0 {
            let minute = Duration::from_secs(60);
            let mut last_min = 0usize;
            for &t in self.global_request_times.iter().rev() {
                if now.duration_since(t) <= minute {
                    last_min += 1;
                } else {
                    break;
                }
            }
            if last_min >= max_rpm {
                return Some("rpm_limit");
            }
        }
        None
    }

    fn get_cached_tool_cap(&mut self, key: &str) -> Option<CachedToolCapability> {
        let now = Instant::now();
        if let Some(entry) = self.tool_cap_cache.get(key) {
            if now.duration_since(entry.updated_at) <= AI_TOOL_CAPABILITY_TTL {
                return Some(entry.clone());
            }
        }
        self.tool_cap_cache.remove(key);
        None
    }

    fn set_cached_tool_cap(&mut self, key: String, mode: &str, reason: &str) {
        self.tool_cap_cache.insert(
            key,
            CachedToolCapability {
                mode: mode.to_string(),
                reason: reason.to_string(),
                updated_at: Instant::now(),
            },
        );
    }
}

fn session_settings(cfg: &BotConfig) -> SessionSettings {
    SessionSettings {
        allow_look: cfg.physics_enabled && cfg.anti_afk,
        debug_packets: cfg.debug_packets,
    }
}

struct SharedDaemon {
    session_settings: tokio::sync::watch::Sender<SessionSettings>,
    // Keep the authenticated session fixed. A pending server change must never
    // redirect login credentials or change the identity of a running bot.
    cfg: Arc<BotConfig>,
    live: tokio::sync::watch::Sender<Arc<BotConfig>>,
    #[cfg(windows)]
    reload_lock: tokio::sync::Mutex<()>,
    status: RwLock<BotStatus>,
    status_dirty: AtomicBool,
    status_writer: tokio::sync::Mutex<()>,
    status_warn_shown: AtomicBool,
    stopping: AtomicBool,
    halted_on_kick: AtomicBool,
    active_cmd_tx: RwLock<Option<mpsc::Sender<McCommand>>>,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    event_broadcast: broadcast::Sender<Value>,
    ai_state: Mutex<AiRuntimeState>,
    ai_semaphore: Arc<Semaphore>,
    ai_chat_pacer: GlobalChatPacer,
    bot_yaw_pitch: Mutex<(f32, f32)>,
}

impl SharedDaemon {
    fn current(&self) -> Arc<BotConfig> {
        self.live.borrow().clone()
    }

    fn redactor(&self) -> Redactor {
        Redactor::from_config(&self.current())
    }

    #[cfg(windows)]
    async fn reload(&self) -> Result<()> {
        let _guard = self.reload_lock.lock().await;
        let mut next = tokio::task::spawn_blocking(|| {
            if !crate::config::resolve_config_file().try_exists()? {
                bail!("配置文件不存在");
            }
            BotConfig::from_env()
        }).await??;
        let fixed = &self.cfg;
        next.username.clone_from(&fixed.username);
        next.login_password.clone_from(&fixed.login_password);
        next.login_command.clone_from(&fixed.login_command);
        next.login_delay_ms = fixed.login_delay_ms;
        next.host.clone_from(&fixed.host);
        next.version.clone_from(&fixed.version);
        next.port = fixed.port;

        let old = self.current();
        let mut status = self.status.write().await;
        status.server_name.clone_from(&next.server_name);
        {
            let mut ai = self.ai_state.lock().unwrap();
            if !next.ai_context_enabled || next.ai_max_history == 0
                || old.ai_api_url != next.ai_api_url || old.ai_api_key != next.ai_api_key
            {
                ai.histories.clear();
                ai.tool_cap_cache.clear();
            }
            self.ai_chat_pacer.min_interval_ms.store(
                global_ai_chat_interval(next.ai_chunk_delay_ms).as_millis() as usize, Ordering::Relaxed);
            if session_settings(&old) != session_settings(&next) {
                self.session_settings.send_replace(session_settings(&next));
            }
            self.live.send_replace(Arc::new(next));
        }
        drop(status);
        self.mark_dirty();
        self.broadcast_event(json!({"event":"status", "status":self.status_snapshot_json().await}));
        log_json(&self.redactor(), "info", "runtime configuration reloaded", json!({}));
        Ok(())
    }

    async fn status_snapshot_json(&self) -> Value {
        let st = self.status.read().await.clone();
        let mut val = serde_json::to_value(st).unwrap_or(Value::Null);
        let (conversation_count, average_ttft_ms) = {
            let ai = self.ai_state.lock().unwrap();
            let average = (ai.successful_conversations > 0)
                .then(|| ai.ttft_sum_ms / ai.successful_conversations);
            (ai.successful_conversations, average)
        };
        if let Value::Object(fields) = &mut val {
            #[cfg(windows)]
            {
                let cfg = self.current();
                fields.insert("autoReconnect".into(), json!(cfg.auto_reconnect));
                fields.insert("stopOnKick".into(), json!(cfg.stop_on_kick));
                fields.insert("haltedOnKick".into(), json!(self.halted_on_kick.load(Ordering::Acquire)));
            }
            fields.insert("aiMetrics".into(), json!({
                "conversationCount": conversation_count,
                "averageTtftMs": average_ttft_ms
            }));
        }
        self.redactor().redact_value(&val)
    }

    fn mark_dirty(&self) {
        self.status_dirty.store(true, Ordering::Relaxed);
    }

    async fn flush_status(&self, force: bool) {
        let _writer = self.status_writer.lock().await;
        if !self.status_dirty.swap(false, Ordering::AcqRel) && !force {
            return;
        }

        self.status.write().await.last_update_at = Some(now_iso());
        let val = self.status_snapshot_json().await;

        let path = &self.cfg.status_file;
        let tmp_path = path.with_extension(format!("{}.tmp", std::process::id()));
        let body = format!(
            "{}\n",
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into())
        );

        let write_result = {
            let path = path.to_owned();
            let tmp_path = tmp_path.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&tmp_path, body.as_bytes())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o644));
                }
                fs::rename(&tmp_path, path)?;
                Ok(())
            }).await.unwrap_or_else(|e| Err(e.into()))
        };

        match write_result {
            Ok(()) => {
                self.status_warn_shown.store(false, Ordering::Relaxed);
            }
            Err(e) => {
                self.mark_dirty();
                let _ = fs::remove_file(&tmp_path);
                if !self.status_warn_shown.swap(true, Ordering::AcqRel) {
                    log_json(
                        &self.redactor(),
                        "warn",
                        "could not write status file",
                        json!({ "error": e.to_string(), "statusFile": path.display().to_string() }),
                    );
                }
            }
        }
    }

    fn broadcast_event(&self, payload: Value) {
        let redacted = self.redactor().redact_value(&payload);
        let _ = self.event_broadcast.send(redacted);
    }

    async fn send_mc_chat(&self, text: String) -> Result<()> {
        let st = self.status.read().await;
        if st.status != "online" {
            bail!("bot is not online (status: {})", st.status);
        }
        drop(st);
        let guard = self.active_cmd_tx.read().await;
        if let Some(ref tx) = *guard {
            tx.try_send(McCommand::Chat(text))
                .map_err(|e| anyhow!("bot connection queue: {}", e))?;
            Ok(())
        } else {
            bail!("bot is not connected");
        }
    }

    async fn trigger_shutdown(&self) {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        {
            let mut st = self.status.write().await;
            st.status = "stopping".into();
        }
        self.flush_status(true).await;
        if let Some(ref tx) = *self.active_cmd_tx.read().await {
            let _ = tx.try_send(McCommand::Disconnect);
        }
        let _ = self.shutdown_tx.send(true);
    }

    async fn send_mc_command(&self, command: String) -> Result<()> {
        let st = self.status.read().await;
        if st.status != "online" {
            bail!("bot is not online (status: {})", st.status);
        }
        drop(st);
        let guard = self.active_cmd_tx.read().await;
        if let Some(ref tx) = *guard {
            tx.try_send(McCommand::Command(command))
                .map_err(|e| anyhow!("bot connection queue: {}", e))?;
            Ok(())
        } else {
            bail!("bot is not connected");
        }
    }
}

// A request and its Wiki callbacks must use the same endpoint/key pair.
struct AiRequestContext {
    daemon: Arc<SharedDaemon>,
    cfg: Arc<BotConfig>,
    redactor: Redactor,
}

impl AiRequestContext {
    fn active(&self) -> bool {
        let live = self.current();
        live.ai_enabled
            && self.cfg.ai_api_url == live.ai_api_url
            && self.cfg.ai_api_key == live.ai_api_key
            && self.cfg.ai_allowlist == live.ai_allowlist
            && self.cfg.ai_blocklist == live.ai_blocklist
    }

    async fn send_ai_chat(&self, text: String) -> Result<()> {
        self.ai_chat_pacer
            .run_paced(&self.stopping, || async {
                if !self.active() {
                    bail!("AI 配置已更改，已取消旧回复");
                }
                self.send_mc_chat(text).await
            })
            .await
    }
}

impl std::ops::Deref for AiRequestContext {
    type Target = SharedDaemon;
    fn deref(&self) -> &SharedDaemon {
        &self.daemon
    }
}

fn reply_limit(shared: &AiRequestContext, sender: &str) -> usize {
    let overhead = shared.cfg.ai_reply_command.chars().count() + sender.chars().count() + 2;
    shared.cfg.ai_max_reply_length.min(250usize.saturating_sub(overhead)).max(16)
}

fn split_reply_chunks(text: &str, max_chunk_len: usize, max_chunks: usize) -> Vec<String> {
    let chars: Vec<char> = text.trim().chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let limit = max_chunk_len.max(16);
    let max_c = max_chunks.max(1);
    let mut chunks = Vec::new();
    let mut offset = 0usize;
    while offset < chars.len() && chunks.len() < max_c {
        let remaining = chars.len() - offset;
        if chunks.len() == max_c - 1 && remaining > limit {
            let take = limit.saturating_sub(1).max(1);
            let s: String = chars[offset..offset + take].iter().collect();
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                chunks.push(format!("{}…", trimmed));
            }
            break;
        }
        let take = remaining.min(limit);
        let s: String = chars[offset..offset + take].iter().collect();
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            chunks.push(trimmed.to_string());
        }
        offset += take;
    }
    chunks
}

fn compute_wiki_thinking_delay_ms(lookup_count: usize) -> u64 {
    let count = lookup_count.max(1) as u64;
    (count * 800).max(1600)
}

struct ThinkingNotifier {
    shared: Arc<AiRequestContext>,
    sender: String,
    preview: mpsc::Sender<String>,
    count: AtomicUsize,
    sent: AtomicBool,
    cancelled: AtomicBool,
    first_lookup_at: Mutex<Option<Instant>>,
    sent_at: Mutex<Option<Instant>>,
    timer_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl ThinkingNotifier {
    fn new(shared: Arc<AiRequestContext>, sender: String, preview: mpsc::Sender<String>) -> Arc<Self> {
        Arc::new(Self {
            shared,
            sender,
            preview,
            count: AtomicUsize::new(0),
            sent: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            first_lookup_at: Mutex::new(None),
            sent_at: Mutex::new(None),
            timer_handle: Mutex::new(None),
        })
    }

    fn notify_lookup(self: &Arc<Self>) {
        let new_count = self.count.fetch_add(1, Ordering::AcqRel) + 1;
        if self.cancelled.load(Ordering::Acquire) || self.sent.load(Ordering::Acquire) {
            return;
        }
        let now = Instant::now();
        let first = {
            let mut g = self.first_lookup_at.lock().unwrap();
            *g.get_or_insert(now)
        };
        let target_delay = Duration::from_millis(compute_wiki_thinking_delay_ms(new_count));
        let remaining = target_delay.saturating_sub(now.duration_since(first));

        let mut th = self.timer_handle.lock().unwrap();
        if let Some(old) = th.take() {
            old.abort();
        }
        let me = Arc::clone(self);
        let target_ms = target_delay.as_millis() as u64;
        *th = Some(tokio::spawn(async move {
            sleep(remaining).await;
            if me.cancelled.load(Ordering::Acquire)
                || me.sent.swap(true, Ordering::AcqRel)
                || me.shared.stopping.load(Ordering::Acquire)
            {
                return;
            }
            *me.sent_at.lock().unwrap() = Some(Instant::now());
            let cmd = format!(
                "{} {} 我想想",
                me.shared.cfg.ai_reply_command, me.sender
            );
            match me.shared.send_ai_chat(cmd).await {
                Ok(()) => {
                    log_json(
                        &me.shared.redactor,
                        "info",
                        "ai wiki thinking notice sent",
                        json!({
                            "sender": me.sender,
                            "wikiLookups": me.count.load(Ordering::Acquire),
                            "delayMs": target_ms
                        }),
                    );
                }
                Err(e) => {
                    log_json(
                        &me.shared.redactor,
                        "warn",
                        "ai wiki thinking notice failed",
                        json!({ "sender": me.sender, "error": e.to_string() }),
                    );
                }
            }
        }));
    }

    fn mark_pre_notified(&self, sent_at: Instant) {
        self.sent.store(true, Ordering::Release);
        *self.sent_at.lock().unwrap() = Some(sent_at);
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(h) = self.timer_handle.lock().unwrap().take() {
            h.abort();
        }
    }
}

struct InFlightGuard {
    shared: Arc<AiRequestContext>,
    player_key: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut st = self.shared.ai_state.lock().unwrap();
        st.in_flight_players.remove(&self.player_key);
        st.pending_followups.remove(&self.player_key);
    }
}

struct QueueWaitGuard {
    shared: Arc<AiRequestContext>,
    active: bool,
}

impl QueueWaitGuard {
    fn release(&mut self) {
        if self.active {
            self.active = false;
            let mut st = self.shared.ai_state.lock().unwrap();
            st.queued_requests = st.queued_requests.saturating_sub(1);
        }
    }
}

impl Drop for QueueWaitGuard {
    fn drop(&mut self) {
        self.release();
    }
}

enum QueueAcquireOutcome {
    Acquired {
        permit: OwnedSemaphorePermit,
        notice_sent_at: Option<Instant>,
    },
    TimedOut {
        notice_sent_at: Option<Instant>,
    },
    Stopped,
}

async fn acquire_ai_slot_with_queue<F, Fut>(
    semaphore: Arc<Semaphore>,
    notice_delay: Duration,
    wait_timeout: Duration,
    stopping: &AtomicBool,
    send_notice: F,
) -> QueueAcquireOutcome
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    if stopping.load(Ordering::Acquire) {
        return QueueAcquireOutcome::Stopped;
    }

    let first_wait = notice_delay.min(wait_timeout);
    let acquire = semaphore.acquire_owned();
    tokio::pin!(acquire);

    match tokio::time::timeout(first_wait, &mut acquire).await {
        Ok(Ok(permit)) => {
            if stopping.load(Ordering::Acquire) {
                return QueueAcquireOutcome::Stopped;
            }
            return QueueAcquireOutcome::Acquired {
                permit,
                notice_sent_at: None,
            };
        }
        Ok(Err(_)) => return QueueAcquireOutcome::Stopped,
        Err(_) => {}
    }

    if stopping.load(Ordering::Acquire) {
        return QueueAcquireOutcome::Stopped;
    }

    let notice_sent_at = if send_notice().await {
        Some(Instant::now())
    } else {
        None
    };

    let remaining = wait_timeout.saturating_sub(first_wait);
    if remaining.is_zero() {
        return QueueAcquireOutcome::TimedOut { notice_sent_at };
    }

    match tokio::time::timeout(remaining, &mut acquire).await {
        Ok(Ok(permit)) => {
            if stopping.load(Ordering::Acquire) {
                QueueAcquireOutcome::Stopped
            } else {
                QueueAcquireOutcome::Acquired {
                    permit,
                    notice_sent_at,
                }
            }
        }
        Ok(Err(_)) => QueueAcquireOutcome::Stopped,
        Err(_) => QueueAcquireOutcome::TimedOut { notice_sent_at },
    }
}

fn handle_ai_whisper(shared: Arc<AiRequestContext>, plain_text: String, json_message: Option<Value>) {
    if !shared.cfg.ai_enabled
        || shared.cfg.ai_api_url.is_empty()
        || shared.stopping.load(Ordering::Acquire)
    {
        return;
    }

    let bot_username = shared.cfg.username.clone();
    let Some(whisper) = parse_incoming_whisper(
        &plain_text,
        json_message.as_ref(),
        &bot_username,
        shared.cfg.ai_whisper_regex.as_ref(),
    ) else {
        return;
    };

    let player_key = whisper.sender.to_ascii_lowercase();
    if !shared.cfg.ai_blocklist.is_empty() && shared.cfg.ai_blocklist.contains(&player_key) {
        log_json(
            &shared.redactor,
            "info",
            "ai whisper ignored by blocklist",
            json!({ "sender": whisper.sender }),
        );
        return;
    }
    if !shared.cfg.ai_allowlist.is_empty() && !shared.cfg.ai_allowlist.contains(&player_key) {
        log_json(
            &shared.redactor,
            "info",
            "ai whisper ignored by allowlist",
            json!({ "sender": whisper.sender }),
        );
        return;
    }

    let now = Instant::now();
    let max_queue = max_ai_queue_waiters(shared.cfg.ai_max_concurrent);
    let (immediate_permit, queue_position, queue_full, stashed_notice) = {
        let mut st = shared.ai_state.lock().unwrap();
        if st.in_flight_players.contains(&player_key) {
            let should_notice = stash_pending_followup(
                &mut st.pending_followups,
                &player_key,
                &whisper.sender,
                &whisper.content,
            );
            (None, 0, false, Some(should_notice))
        } else {
            if shared.cfg.ai_cooldown_ms > 0 {
                if let Some(&last_at) = st.last_reply_at.get(&player_key) {
                    if now.duration_since(last_at) < Duration::from_millis(shared.cfg.ai_cooldown_ms) {
                        return;
                    }
                }
            }
            if let Some(reason) =
                st.check_global_rate_limit(shared.cfg.ai_max_rpm, shared.cfg.ai_max_rph)
            {
                log_json(
                    &shared.redactor,
                    "warn",
                    "ai whisper skipped due to global rate limit",
                    json!({ "sender": whisper.sender, "reason": reason }),
                );
                return;
            }

            let permit = Arc::clone(&shared.ai_semaphore).try_acquire_owned().ok();
            if permit.is_none() && st.queued_requests >= max_queue {
                st.last_reply_at
                    .retain(|_, t| t.elapsed() < Duration::from_millis(shared.cfg.ai_cooldown_ms));
                st.last_reply_at.insert(player_key.clone(), now);
                (None, st.queued_requests, true, None)
            } else {
                st.in_flight_players.insert(player_key.clone());
                st.last_reply_at
                    .retain(|_, t| t.elapsed() < Duration::from_millis(shared.cfg.ai_cooldown_ms));
                st.last_reply_at.insert(player_key.clone(), now);
                st.global_request_times.push_back(now);
                let qpos = if permit.is_none() {
                    st.queued_requests += 1;
                    st.queued_requests
                } else {
                    0
                };
                (permit, qpos, false, None)
            }
        }
    };

    if let Some(should_notice) = stashed_notice {
        let preview: String = whisper.content.chars().take(120).collect();
        log_json(
            &shared.redactor,
            "info",
            "ai followup stashed while previous reply in flight",
            json!({
                "sender": whisper.sender,
                "content": preview,
                "noticeSent": should_notice
            }),
        );
        if should_notice {
            let shared_notice = Arc::clone(&shared);
            let sender_notice = whisper.sender.clone();
            tokio::spawn(async move {
                if shared_notice.stopping.load(Ordering::Acquire) {
                    return;
                }
                let msg = format!(
                    "{} {} 先等一下，我回完上一句马上接着回你。",
                    shared_notice.cfg.ai_reply_command, sender_notice
                );
                let _ = shared_notice.send_ai_chat(msg).await;
            });
        }
        return;
    }

    if queue_full {
        log_json(
            &shared.redactor,
            "warn",
            "ai whisper skipped due to full concurrency queue",
            json!({
                "sender": whisper.sender,
                "limit": shared.cfg.ai_max_concurrent,
                "queued": queue_position,
                "maxQueue": max_queue
            }),
        );
        let shared_busy = Arc::clone(&shared);
        let sender_busy = whisper.sender.clone();
        tokio::spawn(async move {
            if shared_busy.stopping.load(Ordering::Acquire) {
                return;
            }
            let msg = format!(
                "{} {} 当前问的人较多，请稍后再问我吧。",
                shared_busy.cfg.ai_reply_command, sender_busy
            );
            let _ = shared_busy.send_ai_chat(msg).await;
        });
        return;
    }

    let preview: String = whisper.content.chars().take(120).collect();
    log_json(
        &shared.redactor,
        "info",
        "ai whisper detected",
        json!({
            "sender": whisper.sender,
            "content": preview,
            "queued": queue_position > 0,
            "queuePosition": queue_position
        }),
    );

    tokio::spawn(async move {
        let _in_flight_guard = InFlightGuard {
            shared: Arc::clone(&shared),
            player_key: player_key.clone(),
        };
        let mut current_sender = whisper.sender;
        let mut current_content = whisper.content;
        let mut current_permit = immediate_permit;
        let mut current_queue_position = queue_position;

        loop {
            let mut queue_guard = QueueWaitGuard {
                shared: Arc::clone(&shared),
                active: current_permit.is_none(),
            };
            let started = Instant::now();
            let mut queue_notice_sent_at = None;
            let permit = match current_permit.take() {
                Some(p) => p,
                None => {
                    let wait_timeout = ai_queue_wait_timeout(shared.cfg.ai_timeout_ms);
                    let shared_notice = Arc::clone(&shared);
                    let sender_notice = current_sender.clone();
                    let qpos_notice = current_queue_position;
                    let outcome = acquire_ai_slot_with_queue(
                        Arc::clone(&shared.ai_semaphore),
                        AI_QUEUE_NOTICE_DELAY,
                        wait_timeout,
                        &shared.stopping,
                        move || async move {
                            let cmd = format!(
                                "{} {} 当前问的人较多，稍等一下",
                                shared_notice.cfg.ai_reply_command, sender_notice
                            );
                            match shared_notice.send_ai_chat(cmd).await {
                                Ok(()) => {
                                    log_json(
                                        &shared_notice.redactor,
                                        "info",
                                        "ai concurrency queue notice sent",
                                        json!({
                                            "sender": sender_notice,
                                            "queuePosition": qpos_notice
                                        }),
                                    );
                                    true
                                }
                                Err(e) => {
                                    log_json(
                                        &shared_notice.redactor,
                                        "warn",
                                        "ai concurrency queue notice failed",
                                        json!({
                                            "sender": sender_notice,
                                            "error": e.to_string()
                                        }),
                                    );
                                    false
                                }
                            }
                        },
                    )
                    .await;
                    queue_guard.release();

                    match outcome {
                        QueueAcquireOutcome::Acquired {
                            permit,
                            notice_sent_at,
                        } => {
                            queue_notice_sent_at = notice_sent_at;
                            permit
                        }
                        QueueAcquireOutcome::TimedOut { notice_sent_at } => {
                            log_json(
                                &shared.redactor,
                                "warn",
                                "ai whisper timed out waiting in concurrency queue",
                                json!({
                                    "sender": current_sender,
                                    "waitedMs": started.elapsed().as_millis() as u64,
                                    "limit": shared.cfg.ai_max_concurrent
                                }),
                            );
                            if !shared.stopping.load(Ordering::Acquire) {
                                if let Some(sent_at) = notice_sent_at {
                                    let delay = Duration::from_millis(shared.cfg.ai_chunk_delay_ms);
                                    sleep(delay.saturating_sub(sent_at.elapsed())).await;
                                }
                                let msg = format!(
                                    "{} {} 抱歉，当前问的人较多，排队超时了，可以稍后再问我一次。",
                                    shared.cfg.ai_reply_command, current_sender
                                );
                                let _ = shared.send_ai_chat(msg).await;
                            }
                            break;
                        }
                        QueueAcquireOutcome::Stopped => break,
                    }
                }
            };

            if !shared.active() {
                break;
            }
            let (tx, mut rx) = mpsc::channel(1);
            let notifier = ThinkingNotifier::new(Arc::clone(&shared), current_sender.clone(), tx);
            if let Some(sent_at) = queue_notice_sent_at {
                notifier.mark_pre_notified(sent_at);
            }
            let prefix = format!("{} {} ", shared.cfg.ai_reply_command, current_sender);
            let max_chunk = reply_limit(&shared, &current_sender);
            let request = request_ai_reply(
                Arc::clone(&shared),
                current_sender.clone(),
                current_content.clone(),
                Arc::clone(&notifier),
            );
            tokio::pin!(request);
            let mut early = None;
            let mut first_ms = None;
            let res = tokio::select! {
                biased;
                result = &mut request => result,
                Some(part) = rx.recv() => {
                    notifier.cancel();
                    let can_send = notifier.sent_at.lock().unwrap().is_none_or(|t| t.elapsed() >= Duration::from_millis(shared.cfg.ai_chunk_delay_ms));
                    if can_send && !shared.stopping.load(Ordering::Acquire)
                        && shared.send_ai_chat(format!("{}{}", prefix, part)).await.is_ok() {
                        early = Some((part, Instant::now()));
                        first_ms = Some(started.elapsed().as_millis() as u64);
                    }
                    request.await
                }
            };
            drop(permit);
            notifier.cancel();

            match res {
                Ok((reply, protocol, fallback_used, wiki_titles, wiki_method)) => {
                    if !shared.stopping.load(Ordering::Acquire) {
                        if notifier.sent.load(Ordering::Acquire) && shared.cfg.ai_chunk_delay_ms > 0 {
                            let sent_at_opt = *notifier.sent_at.lock().unwrap();
                            if let Some(sent_at) = sent_at_opt {
                                let elapsed = sent_at.elapsed();
                                let delay = Duration::from_millis(shared.cfg.ai_chunk_delay_ms);
                                if elapsed < delay {
                                    sleep(delay - elapsed).await;
                                }
                            }
                        }
                        let chunks = split_reply_chunks(&reply, max_chunk, shared.cfg.ai_max_chunks);
                        let skip = usize::from(early.as_ref().is_some_and(|(part, _)| chunks.first() == Some(part)));
                        let mut last = early.map(|(_, t)| t);
                        let mut sent = skip;
                        for chunk in chunks.iter().skip(skip) {
                            if let Some(at) = last {
                                sleep(Duration::from_millis(shared.cfg.ai_chunk_delay_ms).saturating_sub(at.elapsed())).await;
                            }
                            if shared.stopping.load(Ordering::Acquire) { break; }
                            if let Err(err) = shared.send_ai_chat(format!("{}{}", prefix, chunk)).await {
                                log_json(&shared.redactor, "warn", "ai chat delivery failed", json!({"error":err.to_string()}));
                                break;
                            }
                            last = Some(Instant::now());
                            sent += 1;
                            first_ms.get_or_insert_with(|| started.elapsed().as_millis() as u64);
                        }
                        if let Some(first_ms) = first_ms {
                            let (p50, p95) = {
                                let mut st = shared.ai_state.lock().unwrap();
                                if st.latencies.len() == 100 { st.latencies.pop_front(); }
                                st.latencies.push_back(first_ms);
                                let mut times = st.latencies.iter().copied().collect::<Vec<_>>();
                                times.sort_unstable();
                                (times[(times.len()-1)/2], times[(times.len()*95).div_ceil(100)-1])
                            };
                            let reply_preview: String = reply.chars().take(160).collect();
                            log_json(
                                &shared.redactor,
                                "info",
                                "ai whisper reply sent",
                                json!({
                                    "sender": current_sender,
                                    "command": shared.cfg.ai_reply_command,
                                    "protocol": protocol,
                                    "fallbackUsed": fallback_used,
                                    "wikiMethod": wiki_method,
                                    "wikiTitles": wiki_titles,
                                    "wikiLookups": notifier.count.load(Ordering::Acquire),
                                    "wikiThinkingSent": notifier.sent.load(Ordering::Acquire),
                                    "chunks": sent, "firstQueuedMs":first_ms, "p50Ms":p50, "p95Ms":p95,
                                    "reply": reply_preview
                                }),
                            );
                        }
                    }
                }
                Err((err_msg, is_timeout)) => {
                    log_json(
                        &shared.redactor,
                        "warn",
                        "ai whisper reply failed",
                        json!({
                            "sender": current_sender,
                            "isTimeout": is_timeout,
                            "error": err_msg
                        }),
                    );
                    if early.is_none() && is_timeout && !shared.stopping.load(Ordering::Acquire) {
                        let msg = format!(
                            "{} {} 抱歉，刚才查询思考超时了，可以稍后再问我一次。",
                            shared.cfg.ai_reply_command, current_sender
                        );
                        let _ = shared.send_ai_chat(msg).await;
                    }
                }
            }

            if shared.stopping.load(Ordering::Acquire) {
                break;
            }

            let next_turn = {
                let mut st = shared.ai_state.lock().unwrap();
                match st.pending_followups.remove(&player_key) {
                    None => None,
                    Some(followup) => {
                        if let Some(reason) = st.check_global_rate_limit(
                            shared.cfg.ai_max_rpm,
                            shared.cfg.ai_max_rph,
                        ) {
                            log_json(
                                &shared.redactor,
                                "warn",
                                "ai stashed followup skipped due to global rate limit",
                                json!({ "sender": followup.sender, "reason": reason }),
                            );
                            None
                        } else {
                            let permit = Arc::clone(&shared.ai_semaphore).try_acquire_owned().ok();
                            if permit.is_none() && st.queued_requests >= max_queue {
                                log_json(
                                    &shared.redactor,
                                    "warn",
                                    "ai stashed followup skipped due to full concurrency queue",
                                    json!({
                                        "sender": followup.sender,
                                        "limit": shared.cfg.ai_max_concurrent,
                                        "queued": st.queued_requests,
                                        "maxQueue": max_queue
                                    }),
                                );
                                Some(Err(followup.sender))
                            } else {
                                let now = Instant::now();
                                st.last_reply_at.insert(player_key.clone(), now);
                                st.global_request_times.push_back(now);
                                let qpos = if permit.is_none() {
                                    st.queued_requests += 1;
                                    st.queued_requests
                                } else {
                                    0
                                };
                                Some(Ok((followup, permit, qpos)))
                            }
                        }
                    }
                }
            };

            match next_turn {
                None => break,
                Some(Err(sender_busy)) => {
                    let msg = format!(
                        "{} {} 当前问的人较多，请稍后再问我吧。",
                        shared.cfg.ai_reply_command, sender_busy
                    );
                    let _ = shared.send_ai_chat(msg).await;
                    break;
                }
                Some(Ok((followup, permit, qpos))) => {
                    let preview: String = followup.content.chars().take(120).collect();
                    log_json(
                        &shared.redactor,
                        "info",
                        "ai stashed followup dequeued",
                        json!({
                            "sender": followup.sender,
                            "content": preview,
                            "queued": qpos > 0,
                            "queuePosition": qpos
                        }),
                    );
                    current_sender = followup.sender;
                    current_content = followup.content;
                    current_permit = permit;
                    current_queue_position = qpos;
                }
            }
        }
    });
}

async fn request_ai_reply(
    shared: Arc<AiRequestContext>,
    sender: String,
    content: String,
    notifier: Arc<ThinkingNotifier>,
) -> std::result::Result<(String, String, Option<String>, Vec<String>, String), (String, bool)> {
    let player_key = sender.to_ascii_lowercase();
    let use_context = shared.cfg.ai_context_enabled && shared.cfg.ai_max_history > 0;
    let ttl = Duration::from_millis(shared.cfg.ai_history_ttl_ms);

    let (history, prior_wiki, cached_tool_cap) = {
        let mut st = shared.ai_state.lock().unwrap();
        st.prune_histories(ttl);
        let rec = st.histories.get(&player_key);
        let hist = if use_context {
            rec.as_ref()
                .map(|r| {
                    let max_msgs = shared.cfg.ai_max_history * 2;
                    let start = r.messages.len().saturating_sub(max_msgs);
                    r.messages[start..].to_vec()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let pw = if use_context {
            rec.and_then(|r| r.last_wiki.clone())
                .filter(|w| !w.context_text.is_empty() && w.updated_at.elapsed() <= ttl)
        } else {
            None
        };
        let cache_key = format!(
            "{}|{}|{}",
            shared.cfg.ai_api_url, shared.cfg.ai_protocol, shared.cfg.ai_model
        );
        let cap = st.get_cached_tool_cap(&cache_key);
        (hist, pw, cap)
    };

    let mut messages = history.clone();
    messages.push(ChatMessage {
        role: "user".into(),
        content: format!("[{}] {}", sender, content),
    });

    let wiki_titles: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let wiki_method: Arc<Mutex<String>> = Arc::new(Mutex::new("none".to_string()));
    let latest_wiki: Arc<Mutex<Option<WikiSnapshot>>> = Arc::new(Mutex::new(None));

    // Do not repeat excerpts already present verbatim in the conversation.
    let prior_wiki = prior_wiki.filter(|snapshot| !messages.iter()
        .any(|msg| msg.role == "assistant" && msg.content.contains(&snapshot.context_text)));
    let append_prior_wiki = |base_prompt: &str| -> String {
        if let Some(ref pw) = prior_wiki {
            format!(
                "{}\n\n以下是上一轮已从中文 Minecraft Wiki（{}）检索到的参考资料（仅在玩家追问上一轮话题如「确定吗/为什么/版本差异」时直接以此为依据给出明确答复；若玩家已切换话题则忽略，且禁止反问要不要再查）：\n{}",
                base_prompt, shared.cfg.ai_wiki_base_url, pw.context_text
            )
        } else {
            base_prompt.to_string()
        }
    };

    let run_pre_search = |mode: String,
                          shared_ref: Arc<AiRequestContext>,
                          sender_ref: String,
                          content_ref: String,
                          messages_ref: Vec<ChatMessage>,
                          prior_wiki_ref: Option<WikiSnapshot>,
                          wiki_titles_ref: Arc<Mutex<Vec<String>>>,
                          wiki_method_ref: Arc<Mutex<String>>,
                          latest_wiki_ref: Arc<Mutex<Option<WikiSnapshot>>>,
                          notifier_ref: Arc<ThinkingNotifier>| async move {
        let mut prompt_with_wiki = shared_ref.cfg.ai_system_prompt.clone();
        if let Some(intent) = extract_wiki_query(&content_ref, &mode) {
            let search_input = if !intent.raw_query.is_empty() {
                intent.raw_query.clone()
            } else {
                intent.query.clone()
            };
            let n_clone = Arc::clone(&notifier_ref);
            let wiki_started = Instant::now();
            let wiki_res = search_minecraft_wiki(
                &search_input,
                WikiSearchOptions {
                    base_url: &shared_ref.cfg.ai_wiki_base_url,
                    timeout_ms: shared_ref.cfg.ai_wiki_timeout_ms,
                    ..Default::default()
                },
                move |_, _| {
                    n_clone.notify_lookup();
                },
            )
            .await;

            if !wiki_res.context_text.is_empty() {
                *wiki_method_ref.lock().unwrap() = "pre_search".into();
                let mut titles_guard = wiki_titles_ref.lock().unwrap();
                for p in &wiki_res.pages {
                    if !p.title.is_empty() && !titles_guard.contains(&p.title) {
                        titles_guard.push(p.title.clone());
                    }
                }
                let titles_snap = titles_guard.clone();
                drop(titles_guard);

                let ctx_clip: String = wiki_res.context_text.chars().take(1500).collect();
                *latest_wiki_ref.lock().unwrap() = Some(WikiSnapshot {
                    titles: titles_snap.clone(),
                    context_text: ctx_clip,
                    updated_at: Instant::now(),
                });

                prompt_with_wiki = format!(
                    "{}\n\n以下是从中文 Minecraft Wiki（{}）检索到的参考资料，请直接以这些资料为准先给明确结论再简述关键机制；若资料未提及某细节请直接说明，禁止含糊推诿或反问要不要帮你再查，不使用 Markdown：\n{}",
                    shared_ref.cfg.ai_system_prompt, shared_ref.cfg.ai_wiki_base_url, wiki_res.context_text
                );
                log_json(
                    &shared_ref.redactor,
                    "info",
                    "ai wiki context attached",
                    json!({
                        "sender": sender_ref,
                        "query": wiki_res.query,
                        "terms": wiki_res.terms,
                        "reason": intent.reason, "wikiMs": wiki_started.elapsed().as_millis(),
                        "titles": titles_snap,
                        "cached": wiki_res.cached
                    }),
                );
            }
        } else if let Some(ref pw) = prior_wiki_ref {
            *wiki_method_ref.lock().unwrap() = "history_context".into();
            let mut titles_guard = wiki_titles_ref.lock().unwrap();
            for t in &pw.titles {
                if !t.is_empty() && !titles_guard.contains(t) {
                    titles_guard.push(t.clone());
                }
            }
            let titles_snap = titles_guard.clone();
            drop(titles_guard);
            prompt_with_wiki = format!(
                "{}\n\n以下是上一轮已从中文 Minecraft Wiki（{}）检索到的参考资料（仅在玩家追问上一轮话题如「确定吗/为什么/版本差异」时直接以此为依据给出明确答复；若玩家已切换话题则忽略，且禁止反问要不要再查）：\n{}",
                shared_ref.cfg.ai_system_prompt, shared_ref.cfg.ai_wiki_base_url, pw.context_text
            );
            log_json(
                &shared_ref.redactor,
                "info",
                "ai wiki context reused from history",
                json!({ "sender": sender_ref, "titles": titles_snap }),
            );
        }

        send_ai_request(
            AiRequestOptions {
                api_url: shared_ref.cfg.ai_api_url.clone(),
                api_key: shared_ref.cfg.ai_api_key.clone(),
                protocol: shared_ref.cfg.ai_protocol.clone(),
                model: shared_ref.cfg.ai_model.clone(),
                system_prompt: prompt_with_wiki,
                messages: messages_ref,
                reasoning_effort: shared_ref.cfg.ai_reasoning_effort.clone(),
                service_tier: shared_ref.cfg.ai_service_tier.clone(),
                max_tokens: 260,
                timeout_ms: shared_ref.cfg.ai_timeout_ms,
                stream: shared_ref.cfg.ai_max_chunks > 1 && shared_ref.cfg.ai_stream,
                preview: Some((notifier_ref.preview.clone(), reply_limit(&shared_ref, &sender_ref))),
                allow_chat_fallback: None,
                tools: None,
                first_round_tool_choice: None,
                downgrade_on_silent_tool_ignore: false,
                max_tool_rounds: 0,
            },
            None,
        )
        .await
        .map_err(|e| (e.diagnostic(), e.is_timeout))
    };

    let cache_key = format!(
        "{}|{}|{}",
        shared.cfg.ai_api_url, shared.cfg.ai_protocol, shared.cfg.ai_model
    );

    let ai_res = if shared.cfg.ai_wiki_mode == "auto" {
        let auto_intent = extract_wiki_query(&content, "auto");
        if let Some(ref cap) = cached_tool_cap {
            if cap.mode == "pre_search" {
                if let Some(ref intent) = auto_intent {
                    log_json(
                        &shared.redactor,
                        "info",
                        "ai tool calling skipped by circuit breaker, using pre-search wiki directly",
                        json!({ "sender": sender, "reason": cap.reason, "query": intent.query }),
                    );
                }
                run_pre_search(
                    "auto".into(),
                    Arc::clone(&shared),
                    sender.clone(),
                    content.clone(),
                    messages,
                    prior_wiki.clone(),
                    Arc::clone(&wiki_titles),
                    Arc::clone(&wiki_method),
                    Arc::clone(&latest_wiki),
                    Arc::clone(&notifier),
                )
                .await?
            } else {
                let effective_proto = if cap.mode == "chat_tools" {
                    "openai_chat".to_string()
                } else {
                    shared.cfg.ai_protocol.clone()
                };
                run_auto_tool_mode(
                    Arc::clone(&shared),
                    &sender,
                    &content,
                    &messages,
                    &effective_proto,
                    auto_intent.is_some(),
                    append_prior_wiki(&format!(
                        "{}\n\n你可以使用 search_minecraft_wiki 工具查询中文 Minecraft Wiki（{}）。遇到任何 Minecraft 机制、方块、物品、生物、合成、防怪或版本问题（包括俗称如小黑=末影人、半砖=台阶、小白=骷髅，以及结合上文的追问）时，必须先调用 search_minecraft_wiki 核实后直接给出明确结论，禁止含糊推诿或在结尾反问要不要帮你再查，不使用 Markdown。普通闲聊无需调用。",
                        shared.cfg.ai_system_prompt, shared.cfg.ai_wiki_base_url
                    )),
                    &cache_key,
                    prior_wiki.clone(),
                    Arc::clone(&wiki_titles),
                    Arc::clone(&wiki_method),
                    Arc::clone(&latest_wiki),
                    Arc::clone(&notifier),
                    run_pre_search,
                )
                .await?
            }
        } else {
            run_auto_tool_mode(
                Arc::clone(&shared),
                &sender,
                &content,
                &messages,
                &shared.cfg.ai_protocol.clone(),
                auto_intent.is_some(),
                append_prior_wiki(&format!(
                    "{}\n\n你可以使用 search_minecraft_wiki 工具查询中文 Minecraft Wiki（{}）。遇到任何 Minecraft 机制、方块、物品、生物、合成、防怪或版本问题（包括俗称如小黑=末影人、半砖=台阶、小白=骷髅，以及结合上文的追问）时，必须先调用 search_minecraft_wiki 核实后直接给出明确结论，禁止含糊推诿或在结尾反问要不要帮你再查，不使用 Markdown。普通闲聊无需调用。",
                    shared.cfg.ai_system_prompt, shared.cfg.ai_wiki_base_url
                )),
                &cache_key,
                prior_wiki.clone(),
                Arc::clone(&wiki_titles),
                Arc::clone(&wiki_method),
                Arc::clone(&latest_wiki),
                Arc::clone(&notifier),
                run_pre_search,
            )
            .await?
        }
    } else {
        run_pre_search(
            shared.cfg.ai_wiki_mode.clone(),
            Arc::clone(&shared),
            sender.clone(),
            content.clone(),
            messages,
            prior_wiki.clone(),
            Arc::clone(&wiki_titles),
            Arc::clone(&wiki_method),
            Arc::clone(&latest_wiki),
            Arc::clone(&notifier),
        )
        .await?
    };

    log_json(&shared.redactor, "info", "ai response timing", json!({
        "headersMs":ai_res.headers_ms, "firstDataMs":ai_res.first_data_ms, "ttftMs":ai_res.ttft_ms,
        "totalMs":ai_res.total_ms, "textEvents":ai_res.text_events, "inputTokens":ai_res.input_tokens,
        "outputTokens":ai_res.output_tokens, "streamed":ai_res.streamed, "wikiCacheCounts":crate::wiki::cache_counts()
    }));
    if ai_res.reply.is_empty() {
        return Err(("AI API returned empty content".into(), false));
    }
    {
        let mut state = shared.ai_state.lock().unwrap();
        state.successful_conversations = state.successful_conversations.saturating_add(1);
        state.ttft_sum_ms = state.ttft_sum_ms.saturating_add(ai_res.ttft_ms);
    }
    shared.mark_dirty();

    if use_context {
        let mut next_hist = history;
        next_hist.push(ChatMessage {
            role: "user".into(),
            content: format!("[{}] {}", sender, content),
        });
        next_hist.push(ChatMessage {
            role: "assistant".into(),
            content: ai_res.reply.clone(),
        });
        let max_msgs = shared.cfg.ai_max_history * 2;
        if next_hist.len() > max_msgs {
            next_hist = next_hist[next_hist.len() - max_msgs..].to_vec();
        }
        let snap = latest_wiki.lock().unwrap().clone().or(prior_wiki);
        let mut state = shared.ai_state.lock().unwrap();
        let live = shared.current();
        if shared.active() && live.ai_context_enabled && live.ai_max_history > 0 {
            state.histories.insert(
                player_key,
                PlayerAiHistory {
                    updated_at: Instant::now(),
                    messages: next_hist,
                    last_wiki: snap,
                },
            );
        }
    }

    let titles = wiki_titles.lock().unwrap().clone();
    let method = wiki_method.lock().unwrap().clone();
    Ok((
        ai_res.reply,
        ai_res.protocol,
        ai_res.fallback_used,
        titles,
        method,
    ))
}

#[allow(clippy::too_many_arguments)]
async fn run_auto_tool_mode<F, Fut>(
    shared: Arc<AiRequestContext>,
    sender: &str,
    content: &str,
    messages: &[ChatMessage],
    effective_proto: &str,
    has_auto_intent: bool,
    tool_system_prompt: String,
    cache_key: &str,
    prior_wiki: Option<WikiSnapshot>,
    wiki_titles: Arc<Mutex<Vec<String>>>,
    wiki_method: Arc<Mutex<String>>,
    latest_wiki: Arc<Mutex<Option<WikiSnapshot>>>,
    notifier: Arc<ThinkingNotifier>,
    run_pre_search: F,
) -> std::result::Result<crate::ai::AiResponse, (String, bool)>
where
    F: FnOnce(
        String,
        Arc<AiRequestContext>,
        String,
        String,
        Vec<ChatMessage>,
        Option<WikiSnapshot>,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<String>>,
        Arc<Mutex<Option<WikiSnapshot>>>,
        Arc<ThinkingNotifier>,
    ) -> Fut,
    Fut: std::future::Future<Output = std::result::Result<crate::ai::AiResponse, (String, bool)>>,
{
    let focus_keywords = extract_focus_keywords(content);
    let shared_cb = Arc::clone(&shared);
    let sender_cb = sender.to_string();
    let titles_cb = Arc::clone(&wiki_titles);
    let method_cb = Arc::clone(&wiki_method);
    let latest_cb = Arc::clone(&latest_wiki);
    let notifier_cb = Arc::clone(&notifier);

    let cb: ToolCallback<'_> = Box::new(move |tool_name: String, args: Value| {
        let s_ref = Arc::clone(&shared_cb);
        let snd = sender_cb.clone();
        let fk = focus_keywords.clone();
        let t_ref = Arc::clone(&titles_cb);
        let m_ref = Arc::clone(&method_cb);
        let l_ref = Arc::clone(&latest_cb);
        let n_ref = Arc::clone(&notifier_cb);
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
            let n_inner = Arc::clone(&n_ref);
            let wiki_res = search_minecraft_wiki(
                &q,
                WikiSearchOptions {
                    base_url: &s_ref.cfg.ai_wiki_base_url,
                    timeout_ms: s_ref.cfg.ai_wiki_timeout_ms,
                    focus_keywords: Some(fk),
                    ..Default::default()
                },
                move |_, _| {
                    n_inner.notify_lookup();
                },
            )
            .await;

            *m_ref.lock().unwrap() = "tool_calling".into();
            let mut tg = t_ref.lock().unwrap();
            let mut page_titles = Vec::new();
            for p in &wiki_res.pages {
                if !p.title.is_empty() {
                    page_titles.push(p.title.clone());
                    if !tg.contains(&p.title) {
                        tg.push(p.title.clone());
                    }
                }
            }
            let all_titles = tg.clone();
            drop(tg);

            if !wiki_res.context_text.is_empty() {
                let mut lg = l_ref.lock().unwrap();
                let merged = if let Some(ref prev) = *lg {
                    format!("{}\n\n{}", prev.context_text, wiki_res.context_text)
                } else {
                    wiki_res.context_text.clone()
                };
                *lg = Some(WikiSnapshot {
                    titles: all_titles,
                    context_text: merged.chars().take(1500).collect(),
                    updated_at: Instant::now(),
                });
            }

            log_json(
                &s_ref.redactor,
                "info",
                "ai wiki tool called",
                json!({
                    "sender": snd,
                    "query": q,
                    "terms": wiki_res.terms,
                    "titles": page_titles,
                    "cached": wiki_res.cached
                }),
            );

            if !wiki_res.context_text.is_empty() {
                wiki_res.context_text
            } else {
                format!("未在中文 Minecraft Wiki 找到与 \"{}\" 直接相关的词条。", q)
            }
        })
    });

    let opts = AiRequestOptions {
        api_url: shared.cfg.ai_api_url.clone(),
        api_key: shared.cfg.ai_api_key.clone(),
        protocol: effective_proto.to_string(),
        model: shared.cfg.ai_model.clone(),
        system_prompt: tool_system_prompt,
        messages: messages.to_vec(),
        reasoning_effort: shared.cfg.ai_reasoning_effort.clone(),
        service_tier: shared.cfg.ai_service_tier.clone(),
        max_tokens: 260,
        timeout_ms: shared.cfg.ai_timeout_ms,
        stream: false,
        preview: None,
        allow_chat_fallback: None,
        tools: Some(vec![mc_wiki_tool_def()]),
        first_round_tool_choice: Some(if has_auto_intent {
            "search_minecraft_wiki".into()
        } else {
            "auto".into()
        }),
        downgrade_on_silent_tool_ignore: effective_proto != "openai_chat",
        max_tool_rounds: 2,
    };

    match send_ai_request(opts, Some(cb)).await {
        Ok(res) => {
            if res.tool_downgraded_from.as_deref() == Some("openai_responses")
                && res.protocol == "openai_chat"
            {
                shared.ai_state.lock().unwrap().set_cached_tool_cap(
                    cache_key.to_string(),
                    "chat_tools",
                    "responses_ignored_tools_chat_ok",
                );
                log_json(
                    &shared.redactor,
                    "info",
                    "ai tool calling auto-downgraded from openai_responses to openai_chat",
                    json!({ "sender": sender, "model": shared.cfg.ai_model }),
                );
            }
            if has_auto_intent && res.tool_calls.is_empty() {
                let reason = if res.tool_downgrade_attempted {
                    format!(
                        "responses_and_chat_{}",
                        res.tool_downgrade_result.as_deref().unwrap_or("ignored")
                    )
                } else {
                    "ignored_tools".to_string()
                };
                shared.ai_state.lock().unwrap().set_cached_tool_cap(
                    cache_key.to_string(),
                    "pre_search",
                    &reason,
                );
                log_json(
                    &shared.redactor,
                    "warn",
                    "ai tool calling returned 0 wiki calls for MC query, caching circuit breaker and falling back to pre-search wiki",
                    json!({ "sender": sender, "protocol": res.protocol }),
                );
                return run_pre_search(
                    "auto".into(),
                    shared,
                    sender.to_string(),
                    content.to_string(),
                    messages.to_vec(),
                    prior_wiki,
                    wiki_titles,
                    wiki_method,
                    latest_wiki,
                    notifier,
                )
                .await;
            }
            Ok(res)
        }
        Err(err) if err.tools_unsupported => {
            shared.ai_state.lock().unwrap().set_cached_tool_cap(
                cache_key.to_string(),
                "pre_search",
                "tools_unsupported",
            );
            log_json(
                &shared.redactor,
                "warn",
                "ai tool calling unsupported, caching circuit breaker and falling back to pre-search wiki",
                json!({ "sender": sender, "protocol": err.protocol, "error": err.diagnostic() }),
            );
            run_pre_search(
                "auto".into(),
                shared,
                sender.to_string(),
                content.to_string(),
                messages.to_vec(),
                prior_wiki,
                wiki_titles,
                wiki_method,
                latest_wiki,
                notifier,
            )
            .await
        }
        Err(err) => Err((err.diagnostic(), err.is_timeout)),
    }
}

fn reconnect_delay_ms(cfg: &BotConfig, attempt: u32) -> u64 {
    let exp = attempt.saturating_sub(1).min(10);
    let factor = 1u64 << exp;
    let base = cfg
        .reconnect_initial_ms
        .saturating_mul(factor)
        .min(cfg.reconnect_max_ms);
    let jitter = if cfg.reconnect_jitter_ms > 0 {
        rand::thread_rng().gen_range(0..=cfg.reconnect_jitter_ms)
    } else {
        0
    };
    base.saturating_add(jitter).min(cfg.reconnect_max_ms)
}

#[cfg(unix)]
async fn run_control_server(shared: Arc<SharedDaemon>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    let sock_path = &shared.cfg.control_socket;
    if let Some(parent) = sock_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if sock_path.exists() {
        let _ = fs::remove_file(sock_path);
    }
    let listener = UnixListener::bind(sock_path)?;
    let _ = fs::set_permissions(sock_path, fs::Permissions::from_mode(0o660));
    log_json(
        &shared.redactor(),
        "info",
        "control socket listening",
        json!({ "controlSocket": sock_path.display().to_string() }),
    );

    loop {
        let (stream, _) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                if shared.stopping.load(Ordering::Acquire) {
                    break;
                }
                log_json(
                    &shared.redactor(),
                    "warn",
                    "control socket accept error",
                    json!({ "error": e.to_string() }),
                );
                sleep(Duration::from_millis(200)).await;
                continue;
            }
        };

        let shared_c = Arc::clone(&shared);
        tokio::spawn(async move {
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut rx = shared_c.event_broadcast.subscribe();
            let mut subscribed = false;
            let mut line = String::new();

            loop {
                line.clear();
                tokio::select! {
                    read_res = reader.read_line(&mut line) => {
                        match read_res {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                if line.len() > CONTROL_LINE_LIMIT {
                                    let resp = json!({ "id": null, "ok": false, "error": "control request is too large" });
                                    let _ = write_half.write_all(format!("{}\n", resp).as_bytes()).await;
                                    break;
                                }
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let resp = match serde_json::from_str::<Value>(trimmed) {
                                    Ok(req) => handle_control_request(&shared_c, &req, &mut subscribed).await,
                                    Err(e) => json!({ "id": null, "ok": false, "error": format!("invalid JSON request: {}", e) }),
                                };
                                let redacted = shared_c.redactor().redact_value(&resp);
                                if write_half.write_all(format!("{}\n", redacted).as_bytes()).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    evt = rx.recv(), if subscribed => {
                        match evt {
                            Ok(payload) => {
                                if write_half.write_all(format!("{}\n", payload).as_bytes()).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {}
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });
    }
    Ok(())
}

#[cfg(not(unix))]
async fn open_windows_control(shared: &SharedDaemon) -> Result<(tokio::net::TcpListener, String)> {
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let mut token_bytes = [0u8; 16];
    rand::thread_rng().fill(&mut token_bytes);
    let token: String = token_bytes.iter().map(|b| format!("{:02x}", b)).collect();

    let info_path = &shared.cfg.control_socket;
    if let Some(parent) = info_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = fs::create_dir_all(parent);
    }
    let info_body = serde_json::to_string_pretty(&json!({
        "host": "127.0.0.1",
        "port": port,
        "token": token,
        "pid": std::process::id()
    }))?;
    let tmp_path = info_path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp_path, format!("{}\n", info_body).as_bytes())?;
    fs::rename(&tmp_path, info_path)?;

    log_json(
        &shared.redactor(),
        "info",
        "control tcp server listening",
        json!({ "port": port, "controlFile": info_path.display().to_string() }),
    );

    Ok((listener, token))
}

#[cfg(not(unix))]
async fn run_control_server(
    shared: Arc<SharedDaemon>,
    (listener, token): (tokio::net::TcpListener, String),
) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let expected_token = Arc::new(token);
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                if shared.stopping.load(Ordering::Acquire) {
                    break;
                }
                log_json(
                    &shared.redactor(),
                    "warn",
                    "control tcp accept error",
                    json!({ "error": e.to_string() }),
                );
                sleep(Duration::from_millis(200)).await;
                continue;
            }
        };

        let shared_c = Arc::clone(&shared);
        let tok_c = Arc::clone(&expected_token);
        tokio::spawn(async move {
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut rx = shared_c.event_broadcast.subscribe();
            let mut subscribed = false;
            let mut authed = false;
            let mut line = String::new();

            loop {
                line.clear();
                tokio::select! {
                    read_res = reader.read_line(&mut line) => {
                        match read_res {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                if line.len() > CONTROL_LINE_LIMIT {
                                    let resp = json!({ "id": null, "ok": false, "error": "control request is too large" });
                                    let _ = write_half.write_all(format!("{}\n", resp).as_bytes()).await;
                                    break;
                                }
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let resp = match serde_json::from_str::<Value>(trimmed) {
                                    Ok(req) => {
                                        let provided = req.get("token").and_then(Value::as_str).unwrap_or("");
                                        if !authed && provided != tok_c.as_str() {
                                            let id = req.get("id").cloned().unwrap_or(Value::Null);
                                            json!({ "id": id, "ok": false, "error": "unauthorized control token" })
                                        } else {
                                            authed = true;
                                            handle_control_request(&shared_c, &req, &mut subscribed).await
                                        }
                                    }
                                    Err(e) => json!({ "id": null, "ok": false, "error": format!("invalid JSON request: {}", e) }),
                                };
                                let redacted = shared_c.redactor().redact_value(&resp);
                                if write_half.write_all(format!("{}\n", redacted).as_bytes()).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    evt = rx.recv(), if subscribed && authed => {
                        match evt {
                            Ok(payload) => {
                                if write_half.write_all(format!("{}\n", payload).as_bytes()).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {}
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });
    }
    Ok(())
}

fn validate_control_text(cfg: &BotConfig, value: Option<&str>) -> Result<String> {
    let text = value.ok_or_else(|| anyhow!("text is required"))?;
    if text.is_empty() {
        bail!("text is required");
    }
    if text.chars().count() > cfg.control_max_text {
        bail!(
            "text is too long; maximum is {} characters",
            cfg.control_max_text
        );
    }
    if text.contains('\r') || text.contains('\n') || text.contains('\0') {
        bail!("text cannot contain newlines or NUL characters");
    }
    if text.trim().is_empty() {
        bail!("text cannot be blank");
    }
    Ok(text.to_string())
}

async fn handle_control_request(
    shared: &Arc<SharedDaemon>,
    req: &Value,
    subscribed: &mut bool,
) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let op = req
        .get("op")
        .or_else(|| req.get("action"))
        .and_then(Value::as_str)
        .unwrap_or("");

    match op {
        "say" | "chat" => match validate_control_text(&shared.cfg, req.get("text").and_then(Value::as_str)) {
            Ok(text) => {
                if text.trim_start().starts_with('/') {
                    return json!({
                        "id": id,
                        "ok": false,
                        "error": "chat text starting with / is a Minecraft command; use command instead"
                    });
                }
                match shared.send_mc_chat(text.clone()).await {
                    Ok(()) => json!({ "id": id, "ok": true, "op": "say", "text": text }),
                    Err(e) => json!({ "id": id, "ok": false, "error": e.to_string() }),
                }
            }
            Err(e) => json!({ "id": id, "ok": false, "error": e.to_string() }),
        },
        "command" => {
            let raw = req
                .get("text")
                .or_else(|| req.get("command"))
                .and_then(Value::as_str);
            match validate_control_text(&shared.cfg, raw) {
                Ok(text) => {
                    let trimmed = text.trim();
                    let norm = if trimmed.starts_with('/') {
                        trimmed.to_string()
                    } else {
                        format!("/{}", trimmed)
                    };
                    if norm == "/" {
                        return json!({ "id": id, "ok": false, "error": "Minecraft command cannot be empty" });
                    }
                    match shared.send_mc_command(norm.clone()).await {
                        Ok(()) => json!({ "id": id, "ok": true, "op": "command", "command": norm }),
                        Err(e) => json!({ "id": id, "ok": false, "error": e.to_string() }),
                    }
                }
                Err(e) => json!({ "id": id, "ok": false, "error": e.to_string() }),
            }
        }
        "status" => {
            let snap = shared.status_snapshot_json().await;
            json!({ "id": id, "ok": true, "op": "status", "status": snap })
        }
        "subscribe" => {
            *subscribed = true;
            let snap = shared.status_snapshot_json().await;
            json!({ "id": id, "ok": true, "op": "subscribe", "status": snap })
        }
        "clear_ai_history" => {
            let cleared = {
                let mut st = shared.ai_state.lock().unwrap();
                let n = st.histories.len();
                st.histories.clear();
                st.tool_cap_cache.clear();
                n
            };
            log_json(
                &shared.redactor(),
                "info",
                "ai conversation histories cleared",
                json!({ "cleared": cleared }),
            );
            json!({ "id": id, "ok": true, "op": "clear_ai_history", "cleared": cleared })
        }
        #[cfg(windows)]
        "reload_config" => match shared.reload().await {
            Ok(()) => json!({"id": id, "ok": true, "op": op}),
            Err(e) => json!({"id": id, "ok": false, "error": e.to_string()}),
        },
        "shutdown" => {
            let shared_s = Arc::clone(shared);
            tokio::spawn(async move {
                sleep(Duration::from_millis(50)).await;
                shared_s.trigger_shutdown().await;
            });
            json!({ "id": id, "ok": true, "op": "shutdown" })
        }
        other => json!({
            "id": id,
            "ok": false,
            "error": format!("unknown operation: {}", if other.is_empty() { "(missing)" } else { other })
        }),
    }
}

pub async fn run_daemon() -> Result<()> {
    let cfg = Arc::new(BotConfig::from_env()?);
    #[cfg(not(unix))]
    let _instance = crate::config::try_control_lock(&cfg.control_socket, "daemon")
        .map_err(|e| anyhow!("后台已运行或无法锁定控制端点：{e}"))?;
    let (live, _) = tokio::sync::watch::channel(cfg.clone());
    let (event_tx, _) = broadcast::channel::<Value>(256);
    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);

    let ai_max_concurrent = cfg.ai_max_concurrent.max(1);
    let ai_chat_interval = global_ai_chat_interval(cfg.ai_chunk_delay_ms);
    let shared = Arc::new(SharedDaemon {
        status: RwLock::new(BotStatus::new(&cfg)),
        session_settings: tokio::sync::watch::channel(session_settings(&cfg)).0,
        cfg,
        live,
        #[cfg(windows)]
        reload_lock: tokio::sync::Mutex::new(()),
        status_writer: tokio::sync::Mutex::new(()),
        status_dirty: AtomicBool::new(true),
        status_warn_shown: AtomicBool::new(false),
        stopping: AtomicBool::new(false),
        halted_on_kick: AtomicBool::new(false),
        active_cmd_tx: RwLock::new(None),
        shutdown_tx,
        event_broadcast: event_tx,
        ai_state: Mutex::new(AiRuntimeState::new()),
        ai_semaphore: Arc::new(Semaphore::new(ai_max_concurrent)),
        ai_chat_pacer: GlobalChatPacer::new(ai_chat_interval),
        bot_yaw_pitch: Mutex::new((0.0, 0.0)),
    });

    // Never connect to Minecraft unless we have a usable local control endpoint.
    #[cfg(not(unix))]
    let endpoint = open_windows_control(&shared).await?;
    shared.flush_status(true).await;

    // Resize one shared semaphore without cancelling existing requests or
    // creating a second queue. Retire permits as requests finish.
    #[cfg(windows)]
    {
        let mut updates = shared.live.subscribe();
        let slots = shared.ai_semaphore.clone();
        tokio::spawn(async move {
            let mut capacity = ai_max_concurrent;
            loop {
                let target = updates.borrow_and_update().ai_max_concurrent;
                if target > capacity {
                    slots.add_permits(target - capacity);
                    capacity = target;
                }
                tokio::select! {
                    result = updates.changed() => if result.is_err() { break; },
                    Ok(permit) = slots.acquire(), if capacity > target => {
                        permit.forget();
                        capacity -= 1;
                    }
                }
            }
        });
    }

    // Periodic status flusher (dirty-flag atomic write)
    let shared_flush = Arc::clone(&shared);
    tokio::spawn(async move {
        let mut updates = shared_flush.live.subscribe();
        let mut last_cleanup = Instant::now();
        let mut last_tick = Instant::now();
        loop {
            let cfg = updates.borrow_and_update().clone();
            tokio::select! {
                _ = sleep(Duration::from_millis(cfg.status_interval_ms).saturating_sub(last_tick.elapsed())) => {}
                _ = updates.changed() => continue,
            }
            last_tick = Instant::now();
            if last_cleanup.elapsed() >= Duration::from_secs(60) {
                let mut state = shared_flush.ai_state.lock().unwrap();
                state.prune_histories(Duration::from_millis(cfg.ai_history_ttl_ms));
                state.last_reply_at.retain(|_, at| at.elapsed() < Duration::from_millis(cfg.ai_cooldown_ms));
                last_cleanup = Instant::now();
            }
            if shared_flush.stopping.load(Ordering::Acquire) {
                break;
            }
            shared_flush.flush_status(false).await;
            #[cfg(not(unix))]
            if shared_flush.event_broadcast.receiver_count() > 0 {
                shared_flush.broadcast_event(json!({
                    "event": "status",
                    "status": shared_flush.status_snapshot_json().await
                }));
            }
        }
    });

    // Control socket server
    let shared_ctrl = Arc::clone(&shared);
    tokio::spawn(async move {
        #[cfg(unix)]
        let server = run_control_server(Arc::clone(&shared_ctrl));
        #[cfg(not(unix))]
        let server = run_control_server(Arc::clone(&shared_ctrl), endpoint);
        if let Err(e) = server.await {
            log_json(
                &shared_ctrl.redactor(),
                "error",
                "control socket server error",
                json!({ "error": e.to_string() }),
            );
        }
    });

    // Graceful shutdown listener
    let shared_sig = Arc::clone(&shared);
    tokio::spawn(async move {
        wait_shutdown_signal().await;
        shared_sig.trigger_shutdown().await;
    });

    // Windows persists the final reason for the dashboard, even without a subscriber.

    // Main connection + reconnect loop
    loop {
        if shared.stopping.load(Ordering::Acquire) {
            break;
        }

        let attempt = {
            let mut st = shared.status.write().await;
            st.status = "connecting".into();
            #[cfg(windows)]
            if st.disconnected_at.is_some() {
                st.reconnect_count = st.reconnect_count.saturating_add(1);
            }
            st.next_reconnect_at = None;
            st.reconnect_attempt += 1;
            st.reconnect_attempt
        };
        shared.flush_status(true).await;
        shared.broadcast_event(json!({
            "event": "status",
            "status": shared.status_snapshot_json().await
        }));
        log_json(
            &shared.redactor(),
            "info",
            "connecting to minecraft server",
            json!({
                "host": shared.cfg.host,
                "port": shared.cfg.port,
                "username": shared.cfg.username,
                "auth": shared.cfg.auth,
                "version": shared.cfg.version,
                "attempt": attempt
            }),
        );

        let (mc_evt_tx, mut mc_evt_rx) = mpsc::channel::<McEvent>(512);
        let (mc_cmd_tx, mc_cmd_rx) = mpsc::channel::<McCommand>(128);
        *shared.active_cmd_tx.write().await = Some(mc_cmd_tx.clone());

        let connect_opts = ConnectOptions {
            host: shared.cfg.host.clone(),
            port: shared.cfg.port,
            username: shared.cfg.username.clone(),
            version: shared.cfg.version.clone(),
            runtime: shared.session_settings.subscribe(),
        };

        let mut session_handle = tokio::spawn(run_session(connect_opts, mc_evt_tx, mc_cmd_rx));
        let mut login_sent_this_session = false;
        let mut kicked_this_session = false;
        let mut halt_on_kick = false;
        let mut last_kick_packets: Vec<PacketDebugEntry> = Vec::new();
        let mut anti_afk_handle: Option<tokio::task::JoinHandle<()>> = None;

        let session_result: Result<bool> = loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    let _ = mc_cmd_tx.try_send(McCommand::Disconnect);
                    session_handle.abort();
                    break Ok(false);
                }
                evt = mc_evt_rx.recv() => {
                    let Some(ev) = evt else {
                        break match (&mut session_handle).await {
                            Ok(r) => r,
                            Err(e) => Err(anyhow!("session task panicked: {}", e)),
                        };
                    };
                    match ev {
                        McEvent::Login { username, uuid, protocol, world, max_players } => {
                            {
                                let mut st = shared.status.write().await;
                                st.bot_username = username.clone();
                                st.bot_uuid = Some(uuid.clone());
                                #[cfg(windows)]
                                { st.max_players = max_players; }
                                #[cfg(not(windows))]
                                let _ = max_players;
                                st.status = "logged_in".into();
                                st.last_error = None;
                                if world.is_some() {
                                    st.world = world;
                                }
                            }
                            shared.flush_status(true).await;
                            log_json(
                                &shared.redactor(),
                                "info",
                                "minecraft login completed",
                                json!({ "username": username, "uuid": uuid, "protocol": protocol }),
                            );
                        }
                        McEvent::Spawn { x, y, z, yaw, pitch, world } => {
                            *shared.bot_yaw_pitch.lock().unwrap() = (yaw, pitch);
                            {
                                let mut st = shared.status.write().await;
                                st.status = "online".into();
                                if st.connected_at.is_none() {
                                    st.connected_at = Some(now_iso());
                                }
                                st.disconnected_at = None;
                                st.next_reconnect_at = None;
                                st.reconnect_attempt = 0;
                                #[cfg(windows)]
                                { st.reconnect_count = 0; }
                                st.last_error = None;
                                st.kicked_reason = None;
                                if world.is_some() {
                                    st.world = world;
                                }
                                st.position = Some(PositionState {
                                    x: (x * 100.0).round() / 100.0,
                                    y: (y * 100.0).round() / 100.0,
                                    z: (z * 100.0).round() / 100.0,
                                });
                            }
                            shared.flush_status(true).await;
                            shared.broadcast_event(json!({
                                "event": "status",
                                "status": shared.status_snapshot_json().await
                            }));
                            log_json(&shared.redactor(), "info", "minecraft spawn completed", json!({}));

                            // Schedule /l server login once per session
                            if !login_sent_this_session {
                                if let Some(ref pwd) = shared.cfg.login_password {
                                    login_sent_this_session = true;
                                    let s_login = Arc::clone(&shared);
                                    let cmd_str = format!("{} {}", shared.cfg.login_command, pwd);
                                    let cmd_name = shared.cfg.login_command.clone();
                                    let delay = Duration::from_millis(shared.cfg.login_delay_ms);
                                    tokio::spawn(async move {
                                        sleep(delay).await;
                                        if s_login.stopping.load(Ordering::Acquire) {
                                            return;
                                        }
                                        match s_login.send_mc_chat(cmd_str).await {
                                            Ok(()) => log_json(
                                                &s_login.redactor(),
                                                "info",
                                                "server login command sent",
                                                json!({ "command": cmd_name }),
                                            ),
                                            Err(e) => log_json(
                                                &s_login.redactor(),
                                                "warn",
                                                "server login command failed",
                                                json!({ "command": cmd_name, "error": e.to_string() }),
                                            ),
                                        }
                                    });
                                }
                            }

                            // Schedule Anti-AFK ONLY when physics_enabled && anti_afk
                            if anti_afk_handle.is_none() {
                                let s_afk = Arc::clone(&shared);
                                let tx_afk = mc_cmd_tx.clone();
                                let mut updates = shared.live.subscribe();
                                anti_afk_handle = Some(tokio::spawn(async move {
                                    let mut last = Instant::now();
                                    let mut first = true;
                                    loop {
                                        let cfg = updates.borrow_and_update().clone();
                                        let wait_ms = if first && cfg.login_password.is_some() {
                                            cfg.anti_afk_interval_ms.max(cfg.login_delay_ms + 5000)
                                        } else {
                                            cfg.anti_afk_interval_ms
                                        };
                                        let jitter: u64 = rand::thread_rng().gen_range(0..5000);
                                        tokio::select! {
                                            _ = updates.changed() => {
                                                if !session_settings(&cfg).allow_look { last = Instant::now(); }
                                                continue;
                                            }
                                            _ = sleep(Duration::from_millis(wait_ms + jitter).saturating_sub(last.elapsed())), if session_settings(&cfg).allow_look => {}
                                        }
                                        if s_afk.stopping.load(Ordering::Acquire) {
                                            break;
                                        }
                                        if !session_settings(&s_afk.current()).allow_look { continue; }
                                        first = false;
                                        last = Instant::now();
                                        let (yaw, pitch) = {
                                            let mut yp = s_afk.bot_yaw_pitch.lock().unwrap();
                                            let mut rng = rand::thread_rng();
                                            let sign = if rng.gen_bool(0.5) { -1.0f32 } else { 1.0f32 };
                                            let dyaw = sign * rng.gen_range(4.5f32..14.0f32);
                                            let dpitch = rng.gen_range(-3.5f32..3.5f32);
                                            yp.0 = (yp.0 + dyaw).rem_euclid(360.0);
                                            yp.1 = (yp.1 + dpitch).clamp(-60.0, 60.0);
                                            *yp
                                        };
                                        if matches!(tx_afk.try_send(McCommand::Look { yaw, pitch }), Err(mpsc::error::TrySendError::Closed(_))) {
                                            break;
                                        }
                                    }
                                }));
                            }
                        }
                        McEvent::Position { x, y, z, yaw, pitch } => {
                            *shared.bot_yaw_pitch.lock().unwrap() = (yaw, pitch);
                            let mut st = shared.status.write().await;
                            st.position = Some(PositionState {
                                x: (x * 100.0).round() / 100.0,
                                y: (y * 100.0).round() / 100.0,
                                z: (z * 100.0).round() / 100.0,
                            });
                            shared.mark_dirty();
                        }
                        McEvent::WorldChanged { world } => {
                            let mut st = shared.status.write().await;
                            st.world = Some(world);
                            shared.mark_dirty();
                        }
                        McEvent::PlayersUpdated { players, bot_latency_ms } => {
                            let mut st = shared.status.write().await;
                            st.online_players = Some(players.len());
                            #[cfg(windows)]
                            { st.visible_players = players; }
                            #[cfg(not(windows))]
                            { st.visible_players = players.into_iter().take(100).collect(); }
                            if bot_latency_ms.is_some() {
                                st.latency_ms = bot_latency_ms;
                            }
                            shared.mark_dirty();
                        }
                        McEvent::Chat { plain_text, json_message, position, sender } => {
                            let clean: String = shared
                                .redactor()
                                .redact_str(&plain_text.replace(['\r', '\n'], " "))
                                .chars()
                                .take(shared.cfg.control_max_text)
                                .collect();
                            if !clean.is_empty() {
                                let evt_json = json!({
                                    "event": "message",
                                    "time": now_iso(),
                                    "text": clean,
                                    "component": json_message.clone(),
                                    "position": position,
                                    "sender": sender,
                                    "verified": false
                                });
                                shared.broadcast_event(evt_json.clone());
                                log_json(&shared.redactor(), "info", "minecraft message received", evt_json);
                                let cfg = shared.current();
                                if cfg.ai_enabled {
                                    let context = AiRequestContext {
                                        daemon: shared.clone(),
                                        redactor: Redactor::from_config(&cfg),
                                        cfg,
                                    };
                                    handle_ai_whisper(Arc::new(context), plain_text, json_message);
                                }
                            }
                        }
                        McEvent::Kicked { reason, last_packets } => {
                            kicked_this_session = true;
                            let policy = shared.current();
                            halt_on_kick = policy.stop_on_kick || (cfg!(windows) && !policy.auto_reconnect);
                            last_kick_packets = last_packets.clone();
                            let clean_reason = shared.redactor().redact_str(&reason);
                            {
                                let mut st = shared.status.write().await;
                                st.status = "kicked".into();
                                #[cfg(windows)]
                                {
                                    st.last_error = None;
                                    st.disconnected_at = Some(now_iso());
                                }
                                st.kicked_reason = Some(clean_reason.clone());
                                if halt_on_kick {
                                    shared.halted_on_kick.store(true, Ordering::Release);
                                    st.next_reconnect_at = None;
                                }
                            }
                            shared.flush_status(true).await;
                            shared.broadcast_event(json!({
                                "event": "status",
                                "status": shared.status_snapshot_json().await
                            }));
                            let mut details = json!({
                                "reason": clean_reason,
                                "stopOnKick": policy.stop_on_kick
                            });
                            if shared.current().debug_packets {
                                details["lastPackets"] = serde_json::to_value(&last_packets).unwrap_or(Value::Null);
                            }
                            log_json(&shared.redactor(), "warn", "minecraft server kicked the bot", details);
                        }
                        McEvent::PacketDebug(entry) => {
                            log_json(
                                &shared.redactor(),
                                "info",
                                "packet",
                                serde_json::to_value(entry).unwrap_or(Value::Null),
                            );
                        }
                    }
                }
            }
        };

        if let Some(h) = anti_afk_handle.take() {
            h.abort();
        }
        *shared.active_cmd_tx.write().await = None;

        if let Err(err) = session_result {
            let msg = shared.redactor().redact_str(&err.to_string());
            {
                let mut st = shared.status.write().await;
                st.status = "error".into();
                st.last_error = Some(msg.clone());
            }
            log_json(
                &shared.redactor(),
                "error",
                "minecraft client error",
                json!({ "error": msg, "version": shared.cfg.version }),
            );
        }

        // Session ended cleanup
        let stop_after_kick =
            kicked_this_session && halt_on_kick && !shared.stopping.load(Ordering::Acquire);
        {
            let mut st = shared.status.write().await;
            st.disconnected_at = Some(now_iso());
            st.connected_at = None;
            st.latency_ms = None;
            st.online_players = None;
            #[cfg(windows)]
            { st.max_players = None; }
            st.visible_players.clear();
            st.world = None;
            st.position = None;
            if shared.stopping.load(Ordering::Acquire) {
                st.status = "stopped".into();
            } else if stop_after_kick {
                shared.halted_on_kick.store(true, Ordering::Release);
                st.status = "kicked".into();
                st.next_reconnect_at = None;
            } else if st.status != "error" {
                st.status = "offline".into();
            }
        }
        shared.flush_status(true).await;
        shared.broadcast_event(json!({
            "event": "status",
            "status": shared.status_snapshot_json().await
        }));
        let mut end_details = json!({
            "stopOnKick": stop_after_kick,
            "autoReconnect": shared.current().auto_reconnect
        });
        if shared.current().debug_packets && !last_kick_packets.is_empty() {
            end_details["lastPackets"] =
                serde_json::to_value(&last_kick_packets).unwrap_or(Value::Null);
        }
        log_json(&shared.redactor(), "info", "minecraft connection ended", end_details);

        if shared.stopping.load(Ordering::Acquire) {
            break;
        }
        if stop_after_kick {
            log_json(
                &shared.redactor(),
                "warn",
                if cfg!(windows) { "stopping daemon after kick; manual start required" }
                else { "auto-reconnect halted after kick (MC_STOP_ON_KICK=true); restart service to reconnect" },
                json!({}),
            );
            #[cfg(not(windows))]
            let _ = shutdown_rx.changed().await;
            break;
        }
        let mut updates = shared.live.subscribe();
        let started = Instant::now();
        'reconnect: loop {
            let delay;
            let cfg = updates.borrow_and_update().clone();
            let policy = (cfg.auto_reconnect, cfg.reconnect_initial_ms, cfg.reconnect_max_ms, cfg.reconnect_jitter_ms);
            if !cfg.auto_reconnect {
                delay = Duration::ZERO;
                let mut st = shared.status.write().await;
                st.next_reconnect_at = None;
                if st.status == "reconnecting" { st.status = "offline".into(); }
                drop(st);
                shared.flush_status(true).await;
                log_json(&shared.redactor(), "info", "auto-reconnect disabled", json!({}));
            } else {
                let delay_ms = reconnect_delay_ms(&cfg, attempt.max(1)).saturating_sub(started.elapsed().as_millis() as u64);
                let next_at = (Utc::now() + chrono::Duration::milliseconds(delay_ms as i64))
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                {
                    let mut st = shared.status.write().await;
                    st.status = "reconnecting".into();
                    st.next_reconnect_at = Some(next_at);
                }
                shared.flush_status(true).await;
                #[cfg(not(unix))]
                shared.broadcast_event(json!({
                    "event": "status",
                    "status": shared.status_snapshot_json().await
                }));
                log_json(
                    &shared.redactor(),
                    "info",
                    "scheduled reconnect",
                    json!({ "delaySeconds": (delay_ms + 999) / 1000, "attempt": attempt }),
                );

                delay = Duration::from_millis(delay_ms);
            }
            let timer = sleep(delay);
            tokio::pin!(timer);
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => break 'reconnect,
                    _ = updates.changed() => {
                        let next = updates.borrow_and_update();
                        if policy != (next.auto_reconnect, next.reconnect_initial_ms, next.reconnect_max_ms, next.reconnect_jitter_ms) {
                            break;
                        }
                    }
                    _ = &mut timer, if cfg.auto_reconnect => break 'reconnect,
                }
            }
        }
    }

    // Cleanup control endpoint on exit
    let _ = fs::remove_file(&shared.cfg.control_socket);
    {
        let mut st = shared.status.write().await;
        st.status = "stopped".into();
    }
    shared.flush_status(true).await;
    Ok(())
}

async fn wait_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).expect("SIGTERM handler");
        let mut sigint = signal(SignalKind::interrupt()).expect("SIGINT handler");
        tokio::select! {
            _ = sigterm.recv() => {}
            _ = sigint.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        // A Windows GUI can launch the daemon without a console. Failure to
        // install the console handler is not a request to stop the service.
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[allow(dead_code)]
fn _assert_path_exists(_p: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn queue_limits_and_timeout_bounds_are_sane() {
        assert_eq!(max_ai_queue_waiters(1), 4);
        assert_eq!(max_ai_queue_waiters(3), 6);
        assert_eq!(max_ai_queue_waiters(6), 12);
        assert_eq!(max_ai_queue_waiters(20), 16);
        assert_eq!(ai_queue_wait_timeout(1_000), Duration::from_millis(3_000));
        assert_eq!(ai_queue_wait_timeout(10_000), Duration::from_millis(10_000));
        assert_eq!(ai_queue_wait_timeout(60_000), Duration::from_millis(15_000));
    }

    #[tokio::test]
    async fn queue_acquires_silently_when_slot_frees_quickly() {
        let sem = Arc::new(Semaphore::new(1));
        let permit = Arc::clone(&sem).try_acquire_owned().unwrap();
        let stopping = AtomicBool::new(false);
        let noticed = Arc::new(AtomicUsize::new(0));
        let noticed_cb = Arc::clone(&noticed);

        tokio::spawn(async move {
            sleep(Duration::from_millis(25)).await;
            drop(permit);
        });

        let outcome = acquire_ai_slot_with_queue(
            Arc::clone(&sem),
            Duration::from_millis(120),
            Duration::from_millis(500),
            &stopping,
            move || async move {
                noticed_cb.fetch_add(1, Ordering::SeqCst);
                true
            },
        )
        .await;

        assert!(matches!(
            outcome,
            QueueAcquireOutcome::Acquired {
                notice_sent_at: None,
                ..
            }
        ));
        assert_eq!(noticed.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn queue_sends_busy_notice_then_acquires_slot() {
        let sem = Arc::new(Semaphore::new(1));
        let permit = Arc::clone(&sem).try_acquire_owned().unwrap();
        let stopping = AtomicBool::new(false);
        let noticed = Arc::new(AtomicUsize::new(0));
        let noticed_cb = Arc::clone(&noticed);

        tokio::spawn(async move {
            sleep(Duration::from_millis(80)).await;
            drop(permit);
        });

        let outcome = acquire_ai_slot_with_queue(
            Arc::clone(&sem),
            Duration::from_millis(25),
            Duration::from_millis(500),
            &stopping,
            move || async move {
                noticed_cb.fetch_add(1, Ordering::SeqCst);
                true
            },
        )
        .await;

        assert!(matches!(
            outcome,
            QueueAcquireOutcome::Acquired {
                notice_sent_at: Some(_),
                ..
            }
        ));
        assert_eq!(noticed.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn global_chat_pacer_enforces_min_interval_across_tasks() {
        let pacer = Arc::new(GlobalChatPacer::new(Duration::from_millis(45)));
        let stopping = Arc::new(AtomicBool::new(false));
        let stamps = Arc::new(Mutex::new(Vec::<Instant>::new()));

        let mut handles = Vec::new();
        for _ in 0..3 {
            let p = Arc::clone(&pacer);
            let s = Arc::clone(&stopping);
            let st = Arc::clone(&stamps);
            handles.push(tokio::spawn(async move {
                p.run_paced(&s, || async {
                    st.lock().unwrap().push(Instant::now());
                    Ok(())
                })
                .await
                .unwrap();
            }));
        }
        for h in handles {
            h.await.unwrap();
        }

        let times = stamps.lock().unwrap();
        assert_eq!(times.len(), 3);
        assert!(times[1].duration_since(times[0]) >= Duration::from_millis(35));
        assert!(times[2].duration_since(times[1]) >= Duration::from_millis(35));
    }

    #[test]
    fn global_chat_interval_clamps_safely() {
        assert_eq!(global_ai_chat_interval(0), Duration::from_millis(350));
        assert_eq!(global_ai_chat_interval(800), Duration::from_millis(800));
        assert_eq!(global_ai_chat_interval(5000), Duration::from_millis(2000));
    }

    #[test]
    fn pending_followup_stashes_once_and_merges_without_renotifying() {
        let mut pending = HashMap::new();
        assert!(stash_pending_followup(&mut pending, "alice", "Alice", "信标怎么做"));
        assert!(!stash_pending_followup(&mut pending, "alice", "Alice", "需要多少铁块"));
        let item = pending.remove("alice").unwrap();
        assert_eq!(item.sender, "Alice");
        assert_eq!(item.content, "信标怎么做；需要多少铁块");
        assert!(item.noticed);
    }

    #[tokio::test]
    async fn queue_times_out_after_busy_notice() {
        let sem = Arc::new(Semaphore::new(1));
        let _permit = Arc::clone(&sem).try_acquire_owned().unwrap();
        let stopping = AtomicBool::new(false);
        let noticed = Arc::new(AtomicUsize::new(0));
        let noticed_cb = Arc::clone(&noticed);

        let outcome = acquire_ai_slot_with_queue(
            Arc::clone(&sem),
            Duration::from_millis(20),
            Duration::from_millis(70),
            &stopping,
            move || async move {
                noticed_cb.fetch_add(1, Ordering::SeqCst);
                true
            },
        )
        .await;

        assert!(matches!(
            outcome,
            QueueAcquireOutcome::TimedOut {
                notice_sent_at: Some(_)
            }
        ));
        assert_eq!(noticed.load(Ordering::SeqCst), 1);
    }
}
