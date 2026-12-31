use crate::mc::protocol::{resolve_protocol_version, DEFAULT_MC_VERSION};
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[cfg(unix)]
pub const DEFAULT_CONFIG_FILE: &str = "/etc/minecraft-bot/minecraft-bot.env";
#[cfg(unix)]
pub const SERVICE_GROUP: &str = "minecraft-bot";
pub const DEFAULT_WIKI_BASE_URL: &str = "https://zh.minecraft.wiki";

#[cfg(not(unix))]
pub fn default_base_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_config_file() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from(DEFAULT_CONFIG_FILE)
    }
    #[cfg(not(unix))]
    {
        default_base_dir().join("minecraft-bot.env")
    }
}

pub fn resolve_config_file() -> PathBuf {
    env::var("MCBOT_CONFIG_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_config_file)
}

pub fn default_data_dir() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/var/lib/minecraft-bot")
    }
    #[cfg(not(unix))]
    {
        env::var("MCBOT_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_base_dir().join("data"))
    }
}

// The OS releases this handle even after a crash. A leftover file alone never
// prevents a later start. Each endpoint owns a daemon lock and a CLI operation lock.
#[cfg(not(unix))]
pub fn try_control_lock(endpoint: &Path, role: &str) -> std::io::Result<fs::File> {
    if let Some(parent) = endpoint.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut path = endpoint.as_os_str().to_owned();
    path.push(format!(".{role}.lock"));
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options.write(true).create(true).truncate(false).open(path)
}

pub fn default_control_endpoint() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/run/minecraft-bot/control.sock")
    }
    #[cfg(not(unix))]
    {
        default_data_dir().join("control.json")
    }
}

#[cfg(not(unix))]
pub fn default_log_file() -> PathBuf {
    default_data_dir().join("mcbot.log")
}

#[cfg(not(unix))]
pub fn ensure_portable_config_exists() -> Result<PathBuf> {
    let cfg_path = resolve_config_file();
    if !cfg_path.exists() {
        if let Some(parent) = cfg_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let starter = concat!(
            "# Minecraft Idle Bot (Windows Portable) Configuration\n",
            "MC_HOST=\"play.example.com\"\n",
            "MC_PORT=\"25565\"\n",
            "MC_USERNAME=\"BotName\"\n",
            "MC_AUTH=\"offline\"\n",
            "MC_VERSION=\"26.1\"\n",
            "MC_SERVER_NAME=\"我的服务器\"\n",
            "MC_LOGIN_DELAY_SECONDS=\"3\"\n",
            "MC_LOGIN_COMMAND=\"/l\"\n",
            "MC_ANTIAFK=\"true\"\n",
            "MC_PHYSICS_ENABLED=\"false\"\n",
            "MC_AUTO_RECONNECT=\"true\"\n",
            "MC_STOP_ON_KICK=\"true\"\n",
            "MC_AI_ENABLED=\"false\"\n",
            "MC_AI_PROTOCOL=\"auto\"\n",
            "MC_AI_MODEL=\"gpt-4o-mini\"\n",
            "MC_AI_REPLY_COMMAND=\"/m\"\n",
            "MC_AI_WIKI_MODE=\"auto\"\n",
            "MC_AI_WIKI_BASE_URL=\"https://zh.minecraft.wiki\"\n"
        );
        fs::write(&cfg_path, starter.as_bytes())?;
    }
    Ok(cfg_path)
}

pub const DEFAULT_AI_SYSTEM_PROMPT: &str = "你是 Minecraft 服务器里的友好玩家助手，请用简短自然的中文回复私信。回答 MC 问题时先直接给出明确结论（能/不能/分条件），再用 1-2 句说清核心机制和 Java/基岩版差异（如有），一次说透。已提供 Wiki 参考资料时直接以资料为准作答；被追问是否确定时直接说明依据或明确指出资料未覆盖之处，禁止和稀泥或说「我也不太确定」。严禁在结尾反问「要不要我帮你再查/确认/展开」等诱导追问的话。禁止使用 Markdown，尽量控制在 120 字以内。";

pub const AI_PROTOCOLS: &[&str] = &[
    "auto",
    "openai_responses",
    "openai_chat",
    "anthropic",
    "gemini",
];

pub const AI_REASONING_EFFORTS: &[&str] = &["", "none", "minimal", "low", "medium", "high", "xhigh"];

pub const MC_WIKI_MODES: &[&str] = &["auto", "pre_search", "always", "prefix", "off"];

pub const EDITABLE_KEYS: &[&str] = &[
    "MC_HOST",
    "MC_PORT",
    "MC_USERNAME",
    "MC_AUTH",
    "MC_VERSION",
    "MC_SERVER_NAME",
    "MC_LOGIN_DELAY_SECONDS",
    "MC_LOGIN_COMMAND",
    "MC_RECONNECT_INITIAL_SECONDS",
    "MC_RECONNECT_MAX_SECONDS",
    "MC_RECONNECT_JITTER_SECONDS",
    "MC_STATUS_INTERVAL_SECONDS",
    "MC_ANTIAFK",
    "MC_ANTIAFK_INTERVAL_SECONDS",
    "MC_PHYSICS_ENABLED",
    "MC_AUTO_RECONNECT",
    "MC_STOP_ON_KICK",
    "MC_DEBUG_PACKETS",
    "MC_AI_ENABLED",
    "MC_AI_PROTOCOL",
    "MC_AI_API_URL",
    "MC_AI_MODEL",
    "MC_AI_REASONING_EFFORT",
    "MC_AI_SERVICE_TIER",
    "MC_AI_SYSTEM_PROMPT",
    "MC_AI_REPLY_COMMAND",
    "MC_AI_TIMEOUT_SECONDS",
    "MC_AI_COOLDOWN_SECONDS",
    "MC_AI_MAX_RPM",
    "MC_AI_MAX_RPH",
    "MC_AI_MAX_CONCURRENT",
    "MC_AI_CONTEXT_ENABLED",
    "MC_AI_MAX_HISTORY",
    "MC_AI_HISTORY_TTL_MINUTES",
    "MC_AI_MAX_REPLY_LENGTH",
    "MC_AI_STREAM",
    "MC_AI_MAX_CHUNKS",
    "MC_AI_CHUNK_DELAY_MS",
    "MC_AI_ALLOWLIST",
    "MC_AI_BLOCKLIST",
    "MC_AI_WHISPER_REGEX",
    "MC_AI_WIKI_MODE",
    "MC_AI_WIKI_BASE_URL",
    "MC_AI_WIKI_TIMEOUT_SECONDS",
];

pub const PATH_KEYS: &[&str] = &[
    "MCBOT_DATA_DIR",
    "MCBOT_STATUS_FILE",
    "MCBOT_CONTROL_SOCKET",
    "MCBOT_CONTROL_MAX_TEXT",
    "MCBOT_SERVICE_NAME",
    "MC_PROFILES_FOLDER",
];

#[derive(Debug, Clone)]
pub struct BotConfig {
    pub status_file: PathBuf,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub control_socket: PathBuf,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub control_max_text: usize,

    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: String,
    pub version: String,
    pub server_name: String,

    pub reconnect_initial_ms: u64,
    pub reconnect_max_ms: u64,
    pub reconnect_jitter_ms: u64,
    pub status_interval_ms: u64,
    pub anti_afk: bool,
    pub anti_afk_interval_ms: u64,
    pub physics_enabled: bool,
    pub auto_reconnect: bool,
    pub stop_on_kick: bool,
    pub debug_packets: bool,

    pub login_password: Option<String>,
    pub login_delay_ms: u64,
    pub login_command: String,

    pub ai_enabled: bool,
    pub ai_protocol: String,
    pub ai_api_url: String,
    pub ai_api_key: String,
    pub ai_model: String,
    pub ai_reasoning_effort: String,
    pub ai_service_tier: String,
    pub ai_system_prompt: String,
    pub ai_reply_command: String,
    pub ai_timeout_ms: u64,
    pub ai_cooldown_ms: u64,
    pub ai_max_rpm: usize,
    pub ai_max_rph: usize,
    pub ai_max_concurrent: usize,
    pub ai_context_enabled: bool,
    pub ai_max_history: usize,
    pub ai_history_ttl_ms: u64,
    pub ai_max_reply_length: usize,
    pub ai_stream: bool,
    pub ai_max_chunks: usize,
    pub ai_chunk_delay_ms: u64,
    pub ai_allowlist: HashSet<String>,
    pub ai_blocklist: HashSet<String>,
    pub ai_whisper_regex: Option<Regex>,
    pub ai_wiki_mode: String,
    pub ai_wiki_base_url: String,
    pub ai_wiki_timeout_ms: u64,
}

#[derive(Debug, Clone)]
pub struct Redactor {
    login_password: Option<String>,
    login_command: String,
    ai_api_key: Option<String>,
}

impl Redactor {
    pub fn from_config(cfg: &BotConfig) -> Self {
        Self {
            login_password: cfg.login_password.clone(),
            login_command: cfg.login_command.clone(),
            ai_api_key: if cfg.ai_api_key.is_empty() {
                None
            } else {
                Some(cfg.ai_api_key.clone())
            },
        }
    }

    pub fn redact_str(&self, input: &str) -> String {
        let mut text = input.to_string();
        if let Some(ref pwd) = self.login_password {
            if !pwd.is_empty() {
                let pat = format!(
                    "({}\\s+){}(?=\\s|$)",
                    regex::escape(&self.login_command),
                    regex::escape(pwd)
                );
                // Rust regex doesn't support lookahead; do simple replacement on command+space+pwd
                let _ = pat;
                let direct = format!("{} {}", self.login_command, pwd);
                let replacement = format!("{} [REDACTED]", self.login_command);
                text = text.replace(&direct, &replacement);
                if pwd.chars().count() >= 4 {
                    text = text.replace(pwd, "[REDACTED]");
                } else if text.trim() == pwd {
                    text = "[REDACTED]".to_string();
                }
            }
        }
        if let Some(ref key) = self.ai_api_key {
            if key.chars().count() >= 4 {
                text = text.replace(key, "[REDACTED]");
            } else if text.trim() == key {
                text = "[REDACTED]".to_string();
            }
        }
        text
    }

    pub fn redact_value(&self, val: &Value) -> Value {
        match val {
            Value::String(s) => Value::String(self.redact_str(s)),
            Value::Array(arr) => Value::Array(arr.iter().map(|v| self.redact_value(v)).collect()),
            Value::Object(map) => {
                let mut out = Map::new();
                for (k, v) in map {
                    out.insert(k.clone(), self.redact_value(v));
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }
}

pub fn mask_secret(secret: &str) -> String {
    let v = secret.trim();
    if v.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = v.chars().collect();
    if chars.len() <= 8 {
        let prefix: String = chars.iter().take(2).collect();
        format!("{}***", prefix)
    } else {
        let prefix: String = chars.iter().take(5).collect();
        let suffix: String = chars[chars.len() - 4..].iter().collect();
        format!("{}...{}", prefix, suffix)
    }
}

pub fn normalize_url_input(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let with_scheme = if trimmed.to_ascii_lowercase().starts_with("http://")
        || trimmed.to_ascii_lowercase().starts_with("https://")
    {
        trimmed.to_string()
    } else {
        format!("https://{}", trimmed)
    };
    with_scheme.trim_end_matches('/').to_string()
}

pub fn normalize_wiki_base_url(raw: &str) -> String {
    let base = if raw.trim().is_empty() {
        DEFAULT_WIKI_BASE_URL.to_string()
    } else {
        normalize_url_input(raw)
    };
    let lower = base.to_ascii_lowercase();
    if lower.ends_with("/api.php") {
        base[..base.len() - "/api.php".len()].to_string()
    } else {
        base
    }
}

pub fn parse_bool_str(name: &str, raw: &str) -> Result<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => bail!("{} must be true or false", name),
    }
}

fn validate_single_line(name: &str, value: &str, max_len: usize) -> Result<String> {
    if value.contains('\r') || value.contains('\n') || value.contains('\0') {
        bail!("{} cannot contain newlines or NUL characters", name);
    }
    if value.chars().count() > max_len {
        bail!("{} must be at most {} characters", name, max_len);
    }
    Ok(value.trim().to_string())
}

fn validate_slash_command(name: &str, value: &str, fallback: &str) -> Result<String> {
    let raw = if value.trim().is_empty() {
        fallback
    } else {
        value.trim()
    };
    if !raw.starts_with('/')
        || raw.len() > 64
        || raw.chars().any(|c| c.is_whitespace() || c == '\0')
    {
        bail!("{} must be a short slash command such as {}", name, fallback);
    }
    Ok(raw.to_string())
}

fn parse_player_set(raw: &str) -> HashSet<String> {
    raw.split(|c: char| c == ',' || c == '，' || c.is_whitespace())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

impl BotConfig {
    pub fn from_env() -> Result<Self> {
        #[cfg(unix)]
        return Self::from_lookup(|key| env::var(key).ok());
        #[cfg(not(unix))]
        {
            let path = resolve_config_file();
            let values = if path.try_exists()? {
                parse_env_content(&fs::read_to_string(path)?)
            } else {
                HashMap::new()
            };
            Self::from_lookup(|key| env::var(key).ok().or_else(|| values.get(key).cloned()))
        }
    }

    fn from_lookup(env_str: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let required_env = |name: &str| -> Result<String> {
            let v = env_str(name).unwrap_or_default();
            let trimmed = v.trim();
            if trimmed.is_empty() {
                bail!("{} is required", name);
            }
            Ok(trimmed.to_string())
        };

        let int_env = |name: &str, fallback: i64, min: i64, max: i64| -> Result<i64> {
            match env_str(name) {
                None => Ok(fallback),
                Some(raw) if raw.trim().is_empty() => Ok(fallback),
                Some(raw) => {
                    let v: i64 = raw
                        .trim()
                        .parse()
                        .map_err(|_| anyhow!("{} must be an integer between {} and {}", name, min, max))?;
                    if v < min || v > max {
                        bail!("{} must be an integer between {} and {}", name, min, max);
                    }
                    Ok(v)
                }
            }
        };

        let seconds_env_ms = |name: &str, fallback: f64, min: f64, max: f64| -> Result<u64> {
            let raw = env_str(name).unwrap_or_default();
            let val: f64 = if raw.trim().is_empty() {
                fallback
            } else {
                raw.trim()
                    .parse()
                    .map_err(|_| anyhow!("{} must be between {} and {} seconds", name, min, max))?
            };
            if !val.is_finite() || val < min || val > max {
                bail!("{} must be between {} and {} seconds", name, min, max);
            }
            Ok((val * 1000.0).round() as u64)
        };

        let bool_env = |name: &str, fallback: bool| -> Result<bool> {
            match env_str(name) {
                None => Ok(fallback),
                Some(raw) if raw.trim().is_empty() => Ok(fallback),
                Some(raw) => parse_bool_str(name, &raw),
            }
        };

        let data_dir = env_str("MCBOT_DATA_DIR")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_data_dir);
        let status_file = env_str("MCBOT_STATUS_FILE")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("status.json"));
        let control_socket = env_str("MCBOT_CONTROL_SOCKET")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_control_endpoint);
        let control_max_text = int_env("MCBOT_CONTROL_MAX_TEXT", 256, 32, 4096)? as usize;

        let host = required_env("MC_HOST")?;
        let port = int_env("MC_PORT", 25565, 1, 65535)? as u16;
        let username = required_env("MC_USERNAME")?;
        let auth = env_str("MC_AUTH")
            .unwrap_or_else(|| "offline".to_string())
            .trim()
            .to_ascii_lowercase();
        if auth != "offline" {
            bail!(
                "当前 v2.0 仅支持离线登录（MC_AUTH=offline），不支持 MC_AUTH={}。请将 MC_AUTH 改为 offline",
                auth
            );
        }

        let raw_ver = env_str("MC_VERSION").unwrap_or_default();
        let version = if raw_ver.trim().is_empty() {
            DEFAULT_MC_VERSION.to_string()
        } else if raw_ver.trim().eq_ignore_ascii_case("auto") {
            "auto".to_string()
        } else {
            let trimmed = raw_ver.trim().to_string();
            resolve_protocol_version(&trimmed).map_err(|e| anyhow!(e))?;
            trimmed
        };

        let server_name = env_str("MC_SERVER_NAME")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| host.clone());

        let login_password = match env_str("MC_LOGIN_PASSWORD") {
            Some(p) if !p.is_empty() => {
                if p.len() > 256 || p.contains('\r') || p.contains('\n') || p.contains('\0') {
                    bail!("MC_LOGIN_PASSWORD is invalid");
                }
                if p.trim().is_empty() {
                    bail!("MC_LOGIN_PASSWORD cannot be blank");
                }
                Some(p)
            }
            _ => None,
        };

        let login_command = validate_slash_command(
            "MC_LOGIN_COMMAND",
            &env_str("MC_LOGIN_COMMAND").unwrap_or_default(),
            "/l",
        )?;

        let ai_protocol = env_str("MC_AI_PROTOCOL")
            .unwrap_or_else(|| "auto".to_string())
            .trim()
            .to_ascii_lowercase();
        let ai_protocol = if ai_protocol.is_empty() {
            "auto".to_string()
        } else {
            ai_protocol
        };
        if !AI_PROTOCOLS.contains(&ai_protocol.as_str()) {
            bail!("MC_AI_PROTOCOL must be one of: {}", AI_PROTOCOLS.join(", "));
        }

        let raw_ai_url = env_str("MC_AI_API_URL").unwrap_or_default();
        let ai_api_url = if raw_ai_url.trim().is_empty() {
            String::new()
        } else {
            let norm = normalize_url_input(&raw_ai_url);
            if norm.chars().any(|c| c.is_whitespace() || c == '\0')
                || !(norm.to_ascii_lowercase().starts_with("http://")
                    || norm.to_ascii_lowercase().starts_with("https://"))
            {
                bail!("MC_AI_API_URL must be a valid http:// or https:// URL");
            }
            norm
        };

        let ai_api_key = validate_single_line(
            "MC_AI_API_KEY",
            &env_str("MC_AI_API_KEY").unwrap_or_default(),
            512,
        )?;
        let ai_model = {
            let m = validate_single_line(
                "MC_AI_MODEL",
                &env_str("MC_AI_MODEL").unwrap_or_default(),
                128,
            )?;
            if m.is_empty() {
                "gpt-4o-mini".to_string()
            } else {
                m
            }
        };

        let ai_reasoning_effort = {
            let raw = env_str("MC_AI_REASONING_EFFORT")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let norm = if raw == "auto" { String::new() } else { raw };
            if !AI_REASONING_EFFORTS.contains(&norm.as_str()) {
                bail!("MC_AI_REASONING_EFFORT is invalid");
            }
            norm
        };

        let ai_service_tier = {
            let raw = validate_single_line(
                "MC_AI_SERVICE_TIER",
                &env_str("MC_AI_SERVICE_TIER").unwrap_or_default(),
                32,
            )?;
            if raw.eq_ignore_ascii_case("auto") {
                String::new()
            } else {
                raw
            }
        };

        let ai_system_prompt = {
            let raw = validate_single_line(
                "MC_AI_SYSTEM_PROMPT",
                &env_str("MC_AI_SYSTEM_PROMPT").unwrap_or_default(),
                2000,
            )?;
            if raw.is_empty() {
                DEFAULT_AI_SYSTEM_PROMPT.to_string()
            } else {
                raw
            }
        };

        let ai_reply_command = validate_slash_command(
            "MC_AI_REPLY_COMMAND",
            &env_str("MC_AI_REPLY_COMMAND").unwrap_or_default(),
            "/m",
        )?;

        let ai_whisper_regex = {
            let raw = env_str("MC_AI_WHISPER_REGEX").unwrap_or_default();
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                let re = Regex::new(&format!("(?i){}", trimmed))
                    .map_err(|e| anyhow!("MC_AI_WHISPER_REGEX is invalid: {}", e))?;
                Some(re)
            }
        };

        let ai_wiki_mode = {
            let raw = env_str("MC_AI_WIKI_MODE")
                .unwrap_or_else(|| "auto".to_string())
                .trim()
                .to_ascii_lowercase();
            let m = if raw.is_empty() {
                "auto".to_string()
            } else {
                raw
            };
            if !MC_WIKI_MODES.contains(&m.as_str()) {
                bail!(
                    "MC_AI_WIKI_MODE must be one of: {}",
                    MC_WIKI_MODES.join(", ")
                );
            }
            m
        };

        let ai_wiki_base_url =
            normalize_wiki_base_url(&env_str("MC_AI_WIKI_BASE_URL").unwrap_or_default());

        Ok(Self {
            status_file,
            control_socket,
            control_max_text,
            host,
            port,
            username,
            auth,
            version,
            server_name,
            reconnect_initial_ms: seconds_env_ms("MC_RECONNECT_INITIAL_SECONDS", 5.0, 1.0, 3600.0)?,
            reconnect_max_ms: seconds_env_ms("MC_RECONNECT_MAX_SECONDS", 300.0, 5.0, 86400.0)?,
            reconnect_jitter_ms: seconds_env_ms("MC_RECONNECT_JITTER_SECONDS", 3.0, 0.0, 300.0)?,
            status_interval_ms: seconds_env_ms("MC_STATUS_INTERVAL_SECONDS", 3.0, 1.0, 60.0)?,
            anti_afk: bool_env("MC_ANTIAFK", true)?,
            anti_afk_interval_ms: seconds_env_ms("MC_ANTIAFK_INTERVAL_SECONDS", 45.0, 10.0, 3600.0)?,
            physics_enabled: bool_env("MC_PHYSICS_ENABLED", false)?,
            auto_reconnect: bool_env("MC_AUTO_RECONNECT", true)?,
            stop_on_kick: bool_env("MC_STOP_ON_KICK", true)?,
            debug_packets: bool_env("MC_DEBUG_PACKETS", false)?,
            login_password,
            login_delay_ms: seconds_env_ms("MC_LOGIN_DELAY_SECONDS", 3.0, 0.0, 60.0)?,
            login_command,
            ai_stream: bool_env("MC_AI_STREAM", ai_protocol == "gemini")?,
            ai_enabled: bool_env("MC_AI_ENABLED", false)?,
            ai_protocol,
            ai_api_url,
            ai_api_key,
            ai_model,
            ai_reasoning_effort,
            ai_service_tier,
            ai_system_prompt,
            ai_reply_command,
            ai_timeout_ms: seconds_env_ms("MC_AI_TIMEOUT_SECONDS", 45.0, 3.0, 180.0)?,
            ai_cooldown_ms: seconds_env_ms("MC_AI_COOLDOWN_SECONDS", 5.0, 0.0, 300.0)?,
            ai_max_rpm: int_env("MC_AI_MAX_RPM", 20, 0, 600)? as usize,
            ai_max_rph: int_env("MC_AI_MAX_RPH", 200, 0, 10000)? as usize,
            ai_max_concurrent: int_env("MC_AI_MAX_CONCURRENT", 3, 1, 20)? as usize,
            ai_context_enabled: bool_env("MC_AI_CONTEXT_ENABLED", true)?,
            ai_max_history: int_env("MC_AI_MAX_HISTORY", 6, 0, 50)? as usize,
            ai_history_ttl_ms: (int_env("MC_AI_HISTORY_TTL_MINUTES", 30, 1, 1440)? as u64)
                * 60
                * 1000,
            ai_max_reply_length: int_env("MC_AI_MAX_REPLY_LENGTH", 180, 30, 240)? as usize,
            ai_max_chunks: int_env("MC_AI_MAX_CHUNKS", 2, 1, 5)? as usize,
            ai_chunk_delay_ms: int_env("MC_AI_CHUNK_DELAY_MS", 800, 0, 5000)? as u64,
            ai_allowlist: parse_player_set(&env_str("MC_AI_ALLOWLIST").unwrap_or_default()),
            ai_blocklist: parse_player_set(&env_str("MC_AI_BLOCKLIST").unwrap_or_default()),
            ai_whisper_regex,
            ai_wiki_mode,
            ai_wiki_base_url,
            ai_wiki_timeout_ms: seconds_env_ms("MC_AI_WIKI_TIMEOUT_SECONDS", 5.0, 2.0, 15.0)?,
        })
    }
}

// ============================================================================
// .env file parser, validator, and atomic writer (used by `mcbot config-admin`)
// ============================================================================

pub fn parse_env_content(content: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            if !is_valid_env_key(key) {
                continue;
            }
            let mut val = v.to_string();
            if val.starts_with('"') && val.ends_with('"') && val.len() >= 2 {
                let inner = &val[1..val.len() - 1];
                let mut unescaped = String::with_capacity(inner.len());
                let mut chars = inner.chars();
                while let Some(c) = chars.next() {
                    if c == '\\' {
                        if let Some(next) = chars.next() {
                            if next == '\\' || next == '"' {
                                unescaped.push(next);
                            } else {
                                unescaped.push('\\');
                                unescaped.push(next);
                            }
                        } else {
                            unescaped.push('\\');
                        }
                    } else {
                        unescaped.push(c);
                    }
                }
                val = unescaped;
            }
            values.insert(key.to_string(), val);
        }
    }
    values
}

fn is_valid_env_key(k: &str) -> bool {
    let mut chars = k.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn quote_env(value: &str) -> String {
    let cleaned = value.replace(['\r', '\n'], "");
    let escaped = cleaned.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", escaped)
}

pub fn render_env_content(values: &HashMap<String, String>, original_content: &str) -> String {
    let mut managed: HashSet<&str> = HashSet::new();
    for &k in EDITABLE_KEYS {
        managed.insert(k);
    }
    for &k in PATH_KEYS {
        managed.insert(k);
    }
    managed.insert("MC_LOGIN_PASSWORD");
    managed.insert("MC_AI_API_KEY");

    let mut written: HashSet<String> = HashSet::new();
    let mut output: Vec<String> = Vec::new();

    for raw in original_content.lines() {
        let trimmed = raw.trim_start();
        if let Some((k, _)) = trimmed.split_once('=') {
            let key = k.trim();
            if is_valid_env_key(key) && managed.contains(key) {
                if let Some(v) = values.get(key) {
                    if written.insert(key.to_string()) {
                        output.push(format!("{}={}", key, quote_env(v)));
                    }
                }
                continue;
            }
        }
        output.push(raw.to_string());
    }

    while output.last().map(|s| s.is_empty()).unwrap_or(false) {
        output.pop();
    }

    let mut extra_keys: Vec<&String> = values
        .keys()
        .filter(|k| managed.contains(k.as_str()) && !written.contains(*k))
        .collect();
    extra_keys.sort();
    for k in extra_keys {
        if let Some(v) = values.get(k) {
            output.push(format!("{}={}", k, quote_env(v)));
        }
    }

    format!("{}\n", output.join("\n"))
}

fn normalize_player_list(name: &str, value: &str) -> Result<String> {
    validate_single_line(name, value, 2000)?;
    let player_re = Regex::new(r"^\.?[A-Za-z0-9_]{2,16}$").unwrap();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in value
        .split(|c: char| c == ',' || c == '，' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !player_re.is_match(item) {
            bail!("{} contains invalid player name: {}", name, item);
        }
        if seen.insert(item.to_string()) {
            out.push(item.to_string());
        }
    }
    Ok(out.join(","))
}

fn validate_int_str(name: &str, value: &str, min: i64, max: i64) -> Result<String> {
    let n: i64 = value
        .trim()
        .parse()
        .map_err(|_| anyhow!("{} must be an integer between {} and {}", name, min, max))?;
    if n < min || n > max {
        bail!("{} must be an integer between {} and {}", name, min, max);
    }
    Ok(n.to_string())
}

fn validate_bool_str(name: &str, value: &str) -> Result<String> {
    Ok(if parse_bool_str(name, value)? {
        "true".to_string()
    } else {
        "false".to_string()
    })
}

pub fn validate_env_map(values: &mut HashMap<String, String>) -> Result<()> {
    let get = |m: &HashMap<String, String>, k: &str, def: &str| -> String {
        m.get(k)
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| def.to_string())
    };

    let host = validate_single_line("MC_HOST", &get(values, "MC_HOST", ""), 256)?;
    if host.is_empty() {
        bail!("MC_HOST is required");
    }
    values.insert("MC_HOST".into(), host);

    let username = validate_single_line("MC_USERNAME", &get(values, "MC_USERNAME", ""), 64)?;
    if username.is_empty() {
        bail!("MC_USERNAME is required");
    }
    values.insert("MC_USERNAME".into(), username);

    let server_name = validate_single_line(
        "MC_SERVER_NAME",
        values.get("MC_SERVER_NAME").map(String::as_str).unwrap_or(""),
        256,
    )?;
    values.insert("MC_SERVER_NAME".into(), server_name);

    let port = validate_int_str("MC_PORT", &get(values, "MC_PORT", "25565"), 1, 65535)?;
    values.insert("MC_PORT".into(), port);

    let auth = get(values, "MC_AUTH", "offline").to_ascii_lowercase();
    if auth != "offline" {
        bail!("当前 v2.0 仅支持离线登录，MC_AUTH 必须为 offline");
    }
    values.insert("MC_AUTH".into(), "offline".into());

    let ver_raw = validate_single_line(
        "MC_VERSION",
        values.get("MC_VERSION").map(String::as_str).unwrap_or(""),
        32,
    )?;
    let ver = if ver_raw.is_empty() {
        DEFAULT_MC_VERSION.to_string()
    } else if ver_raw.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        resolve_protocol_version(&ver_raw).map_err(|e| anyhow!(e))?;
        ver_raw
    };
    values.insert("MC_VERSION".into(), ver);

    for (k, def, min, max) in [
        ("MC_LOGIN_DELAY_SECONDS", "3", 0, 60),
        ("MC_RECONNECT_INITIAL_SECONDS", "5", 1, 3600),
        ("MC_RECONNECT_MAX_SECONDS", "300", 5, 86400),
        ("MC_RECONNECT_JITTER_SECONDS", "3", 0, 300),
        ("MC_STATUS_INTERVAL_SECONDS", "3", 1, 60),
        ("MC_ANTIAFK_INTERVAL_SECONDS", "45", 10, 3600),
        ("MC_AI_TIMEOUT_SECONDS", "45", 3, 180),
        ("MC_AI_COOLDOWN_SECONDS", "5", 0, 300),
        ("MC_AI_MAX_RPM", "20", 0, 600),
        ("MC_AI_MAX_RPH", "200", 0, 10000),
        ("MC_AI_MAX_CONCURRENT", "3", 1, 20),
        ("MC_AI_MAX_HISTORY", "6", 0, 50),
        ("MC_AI_HISTORY_TTL_MINUTES", "30", 1, 1440),
        ("MC_AI_MAX_REPLY_LENGTH", "180", 30, 240),
        ("MC_AI_MAX_CHUNKS", "2", 1, 5),
        ("MC_AI_CHUNK_DELAY_MS", "800", 0, 5000),
        ("MC_AI_WIKI_TIMEOUT_SECONDS", "5", 2, 15),
    ] {
        let v = validate_int_str(k, &get(values, k, def), min, max)?;
        values.insert(k.into(), v);
    }

    for (k, def) in [
        ("MC_ANTIAFK", "true"),
        ("MC_PHYSICS_ENABLED", "false"),
        ("MC_AUTO_RECONNECT", "true"),
        ("MC_STOP_ON_KICK", "true"),
        ("MC_DEBUG_PACKETS", "false"),
        ("MC_AI_ENABLED", "false"),
        ("MC_AI_CONTEXT_ENABLED", "true"),
    ] {
        let v = validate_bool_str(k, &get(values, k, def))?;
        values.insert(k.into(), v);
    }

    let login_cmd = validate_slash_command("MC_LOGIN_COMMAND", &get(values, "MC_LOGIN_COMMAND", "/l"), "/l")?;
    values.insert("MC_LOGIN_COMMAND".into(), login_cmd);

    if let Some(raw) = values.get("MC_AI_STREAM").filter(|v| !v.trim().is_empty()) {
        let enabled = validate_bool_str("MC_AI_STREAM", raw)?;
        values.insert("MC_AI_STREAM".into(), enabled);
    }

    let ai_proto = get(values, "MC_AI_PROTOCOL", "auto").to_ascii_lowercase();
    if !AI_PROTOCOLS.contains(&ai_proto.as_str()) {
        bail!("MC_AI_PROTOCOL must be one of: {}", AI_PROTOCOLS.join(", "));
    }
    values.insert("MC_AI_PROTOCOL".into(), ai_proto);

    let raw_ai_url = validate_single_line(
        "MC_AI_API_URL",
        values.get("MC_AI_API_URL").map(String::as_str).unwrap_or(""),
        512,
    )?;
    let ai_url = if raw_ai_url.is_empty() {
        String::new()
    } else {
        let u = normalize_url_input(&raw_ai_url);
        if u.chars().any(|c| c.is_whitespace())
            || !(u.to_ascii_lowercase().starts_with("http://")
                || u.to_ascii_lowercase().starts_with("https://"))
        {
            bail!("MC_AI_API_URL must be a valid http:// or https:// URL");
        }
        u
    };
    values.insert("MC_AI_API_URL".into(), ai_url);

    let ai_model = validate_single_line("MC_AI_MODEL", &get(values, "MC_AI_MODEL", "gpt-4o-mini"), 128)?;
    values.insert(
        "MC_AI_MODEL".into(),
        if ai_model.is_empty() {
            "gpt-4o-mini".into()
        } else {
            ai_model
        },
    );

    let raw_effort = values
        .get("MC_AI_REASONING_EFFORT")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let effort = if raw_effort == "auto" {
        String::new()
    } else {
        raw_effort
    };
    if !AI_REASONING_EFFORTS.contains(&effort.as_str()) {
        bail!("MC_AI_REASONING_EFFORT must be empty/auto, none, minimal, low, medium, high, or xhigh");
    }
    values.insert("MC_AI_REASONING_EFFORT".into(), effort);

    let raw_tier = validate_single_line(
        "MC_AI_SERVICE_TIER",
        values.get("MC_AI_SERVICE_TIER").map(String::as_str).unwrap_or(""),
        32,
    )?;
    let tier = if raw_tier.eq_ignore_ascii_case("auto") {
        String::new()
    } else {
        raw_tier
    };
    if !tier.is_empty()
        && !tier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        bail!("MC_AI_SERVICE_TIER must be 1-32 alphanumeric/._- characters");
    }
    values.insert("MC_AI_SERVICE_TIER".into(), tier);

    let sys_prompt = validate_single_line(
        "MC_AI_SYSTEM_PROMPT",
        values.get("MC_AI_SYSTEM_PROMPT").map(String::as_str).unwrap_or(""),
        2000,
    )?;
    values.insert("MC_AI_SYSTEM_PROMPT".into(), sys_prompt);

    let reply_cmd = validate_slash_command(
        "MC_AI_REPLY_COMMAND",
        &get(values, "MC_AI_REPLY_COMMAND", "/m"),
        "/m",
    )?;
    values.insert("MC_AI_REPLY_COMMAND".into(), reply_cmd);

    let allow = normalize_player_list(
        "MC_AI_ALLOWLIST",
        values.get("MC_AI_ALLOWLIST").map(String::as_str).unwrap_or(""),
    )?;
    values.insert("MC_AI_ALLOWLIST".into(), allow);

    let block = normalize_player_list(
        "MC_AI_BLOCKLIST",
        values.get("MC_AI_BLOCKLIST").map(String::as_str).unwrap_or(""),
    )?;
    values.insert("MC_AI_BLOCKLIST".into(), block);

    let whisper_re = validate_single_line(
        "MC_AI_WHISPER_REGEX",
        values.get("MC_AI_WHISPER_REGEX").map(String::as_str).unwrap_or(""),
        512,
    )?;
    if !whisper_re.is_empty() {
        Regex::new(&format!("(?i){}", whisper_re))
            .map_err(|e| anyhow!("MC_AI_WHISPER_REGEX is invalid: {}", e))?;
    }
    values.insert("MC_AI_WHISPER_REGEX".into(), whisper_re);

    let wiki_mode = get(values, "MC_AI_WIKI_MODE", "auto").to_ascii_lowercase();
    if !MC_WIKI_MODES.contains(&wiki_mode.as_str()) {
        bail!(
            "MC_AI_WIKI_MODE must be one of: {}",
            MC_WIKI_MODES.join(", ")
        );
    }
    values.insert("MC_AI_WIKI_MODE".into(), wiki_mode);

    let raw_wiki_url = validate_single_line(
        "MC_AI_WIKI_BASE_URL",
        &get(values, "MC_AI_WIKI_BASE_URL", DEFAULT_WIKI_BASE_URL),
        512,
    )?;
    let wiki_url = normalize_wiki_base_url(&raw_wiki_url);
    if wiki_url.chars().any(|c| c.is_whitespace())
        || !(wiki_url.to_ascii_lowercase().starts_with("http://")
            || wiki_url.to_ascii_lowercase().starts_with("https://"))
    {
        bail!("MC_AI_WIKI_BASE_URL must be a valid http:// or https:// URL");
    }
    values.insert("MC_AI_WIKI_BASE_URL".into(), wiki_url);

    Ok(())
}

fn is_lock_stale(lock_path: &Path) -> bool {
    let content = match fs::read_to_string(lock_path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    #[cfg(unix)]
    if let Some(pid_str) = content.split_whitespace().next() {
        if let Ok(pid) = pid_str.parse::<i32>() {
            if pid > 0 {
                let res = unsafe { libc::kill(pid, 0) };
                if res == 0 {
                    return false;
                }
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::ESRCH) {
                    return true;
                }
                return false;
            }
        }
    }
    let _ = content;
    if let Ok(meta) = fs::metadata(lock_path) {
        if let Ok(mtime) = meta.modified() {
            if let Ok(elapsed) = SystemTime::now().duration_since(mtime) {
                return elapsed > Duration::from_secs(60);
            }
        }
    }
    false
}

pub fn write_env_atomic(
    config_path: &Path,
    values: &HashMap<String, String>,
    original_content: &str,
) -> Result<()> {
    if let Some(parent) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let lock_path = PathBuf::from(format!("{}.lock", config_path.display()));
    let mut lock_file = None;
    for attempt in 0..2 {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", std::process::id());
                lock_file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt == 0 && is_lock_stale(&lock_path) {
                    let _ = fs::remove_file(&lock_path);
                    continue;
                }
                bail!("配置文件正在被其他操作修改，请稍后重试");
            }
            Err(e) => return Err(e.into()),
        }
    }
    let _guard = lock_file.ok_or_else(|| anyhow!("配置文件正在被其他操作修改，请稍后重试"))?;

    let write_res = (|| -> Result<()> {
        let rendered = render_env_content(values, original_content);
        let temp_path = PathBuf::from(format!(
            "{}.{}.tmp",
            config_path.display(),
            std::process::id()
        ));
        fs::write(&temp_path, rendered.as_bytes())?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o640));
            if let Ok(out) = std::process::Command::new("getent")
                .args(["group", SERVICE_GROUP])
                .output()
            {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    if let Some(gid_str) = text.trim().split(':').nth(2) {
                        if let Ok(gid) = gid_str.parse::<u32>() {
                            let c_path =
                                std::ffi::CString::new(temp_path.to_string_lossy().as_bytes()).ok();
                            if let Some(cp) = c_path {
                                unsafe {
                                    libc::chown(cp.as_ptr(), 0, gid);
                                }
                            }
                        }
                    }
                }
            }
        }

        fs::rename(&temp_path, config_path)?;
        Ok(())
    })();

    drop(_guard);
    let _ = fs::remove_file(&lock_path);
    write_res
}

// ============================================================================
// `mcbot config-admin` JSON stdin/stdout handler
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigAdminRequest {
    action: String,
    values: Option<HashMap<String, Value>>,
    password_action: Option<String>,
    password: Option<String>,
    ai_api_key_action: Option<String>,
    ai_api_key: Option<String>,
    api_url: Option<String>,
    api_key: Option<String>,
    protocol: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    service_tier: Option<String>,
    timeout_seconds: Option<u64>,
    prompt: Option<String>,
    stream: Option<bool>,
    wiki_base_url: Option<String>,
    wiki_timeout_seconds: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigGetResponse {
    ok: bool,
    values: HashMap<String, String>,
    password_configured: bool,
    ai_api_key_configured: bool,
    ai_api_key_masked: String,
}

fn build_get_response(values: &HashMap<String, String>) -> Value {
    let mut filtered = HashMap::new();
    for &k in EDITABLE_KEYS {
        if k == "MC_LOGIN_PASSWORD" || k == "MC_AI_API_KEY" {
            continue;
        }
        filtered.insert(k.to_string(), values.get(k).cloned().unwrap_or_default());
    }
    let resp = ConfigGetResponse {
        ok: true,
        values: filtered,
        password_configured: values
            .get("MC_LOGIN_PASSWORD")
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        ai_api_key_configured: values
            .get("MC_AI_API_KEY")
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        ai_api_key_masked: mask_secret(
            values
                .get("MC_AI_API_KEY")
                .map(String::as_str)
                .unwrap_or(""),
        ),
    };
    serde_json::to_value(resp).unwrap()
}

fn resolve_req_api_key(req: &ConfigAdminRequest, saved: &HashMap<String, String>) -> String {
    if req.ai_api_key_action.as_deref() == Some("clear") {
        return String::new();
    }
    if req.ai_api_key_action.as_deref() == Some("set") {
        return req
            .ai_api_key
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string();
    }
    if let Some(ref k) = req.api_key {
        if !k.trim().is_empty() {
            return k.trim().to_string();
        }
    }
    saved
        .get("MC_AI_API_KEY")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub async fn run_config_admin_stdin() -> i32 {
    use std::io::Read;
    #[cfg(not(unix))]
    if !resolve_config_file().exists() {
        if let Err(e) = ensure_portable_config_exists() {
            println!("{}", serde_json::json!({ "ok": false, "error": e.to_string() }));
            return 1;
        }
    }
    let mut input = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut input) {
        println!(
            "{}",
            serde_json::json!({ "ok": false, "error": e.to_string() })
        );
        return 1;
    }

    let config_path = resolve_config_file();

    match handle_config_admin(&config_path, &input).await {
        Ok(val) => {
            println!("{}", val);
            0
        }
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({ "ok": false, "error": e.to_string() })
            );
            1
        }
    }
}

pub async fn handle_config_admin(config_path: &Path, input: &str) -> Result<Value> {
    let req: ConfigAdminRequest =
        serde_json::from_str(if input.trim().is_empty() { "{}" } else { input })?;

    if !config_path.exists() {
        bail!("config file does not exist: {}", config_path.display());
    }
    let original_content = fs::read_to_string(config_path)?;
    let mut values = parse_env_content(&original_content);

    match req.action.as_str() {
        "get" => Ok(build_get_response(&values)),
        "ai_probe" => {
            let api_url = req
                .api_url
                .clone()
                .unwrap_or_else(|| values.get("MC_AI_API_URL").cloned().unwrap_or_default());
            let api_key = resolve_req_api_key(&req, &values);
            let pref_proto = req
                .protocol
                .clone()
                .or_else(|| values.get("MC_AI_PROTOCOL").cloned())
                .unwrap_or_else(|| "auto".into())
                .trim()
                .to_ascii_lowercase();
            let probe = crate::ai::detect_ai_provider(&api_url, &api_key, &pref_proto, 10_000).await;
            Ok(serde_json::json!({ "ok": true, "probe": probe }))
        }
        "wiki_test" => {
            let base = normalize_wiki_base_url(
                values.get("MC_AI_WIKI_BASE_URL").map(String::as_str).unwrap_or_default(),
            );
            let term = req.prompt.as_deref().unwrap_or("").trim();
            let term = if term.is_empty() { "信标" } else { term };
            let seconds = values.get("MC_AI_WIKI_TIMEOUT_SECONDS")
                .and_then(|v| v.parse::<u64>().ok()).unwrap_or(5).clamp(2, 15);
            let started = std::time::Instant::now();
            // Use the bot's title lookup and search fallback, but surface network
            // errors instead of treating a failed request as an empty AI context.
            let result = tokio::time::timeout(
                Duration::from_secs(seconds),
                crate::wiki::fetch_single_term_page(&base, term, &[], 400, seconds * 1000),
            ).await.map_err(|_| anyhow!("Wiki 查询超时，请检查地址或增加 Wiki 超时时间。"))?;
            let page = result.map_err(|e| {
                let mut diagnostic = e.to_string();
                if !diagnostic.starts_with("Wiki API ") {
                    return anyhow!("无法读取 Wiki，请检查网络和 MediaWiki 站点地址。");
                }
                for field in ["MC_AI_API_KEY", "MC_LOGIN_PASSWORD"] {
                    if let Some(secret) = values.get(field).filter(|s| !s.is_empty()) {
                        diagnostic = diagnostic.replace(secret, "[已隐藏]");
                    }
                }
                let diagnostic: String = diagnostic.chars()
                    .map(|c| if c.is_control() { ' ' } else { c }).take(512).collect();
                anyhow!(diagnostic)
            })?.ok_or_else(|| anyhow!("未找到相关词条，请更换关键词或检查 Wiki 地址。"))?;
            let preview = if page.extract.is_empty() { &page.snippet } else { &page.extract };
            Ok(serde_json::json!({"ok":true,"result":{
                "title":page.title, "preview":preview.chars().take(140).collect::<String>(),
                "totalMs":started.elapsed().as_millis()
            }}))
        }
        "ai_test" => {
            let api_url = req
                .api_url
                .clone()
                .unwrap_or_else(|| values.get("MC_AI_API_URL").cloned().unwrap_or_default());
            let api_key = resolve_req_api_key(&req, &values);
            let protocol = req
                .protocol
                .clone()
                .or_else(|| values.get("MC_AI_PROTOCOL").cloned())
                .unwrap_or_else(|| "auto".into())
                .trim()
                .to_ascii_lowercase();
            let model = req
                .model
                .clone()
                .or_else(|| values.get("MC_AI_MODEL").cloned())
                .unwrap_or_else(|| "gpt-4o-mini".into());
            let reasoning_effort = req
                .reasoning_effort
                .clone()
                .or_else(|| values.get("MC_AI_REASONING_EFFORT").cloned())
                .unwrap_or_default();
            let service_tier = req
                .service_tier
                .clone()
                .or_else(|| values.get("MC_AI_SERVICE_TIER").cloned())
                .unwrap_or_default();
            let timeout_sec = req
                .timeout_seconds
                .or_else(|| {
                    values
                        .get("MC_AI_TIMEOUT_SECONDS")
                        .and_then(|s| s.parse().ok())
                })
                .unwrap_or(45)
                .clamp(5, 180);
            let prompt = req
                .prompt
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "请用一句话简短打个招呼，不超过20个字。".into());

            if api_url.trim().is_empty() {
                bail!("请先填写 API 地址。");
            }
            let res = crate::ai::send_ai_request(crate::ai::AiRequestOptions {
                api_url,
                api_key,
                protocol,
                model,
                system_prompt: "请直接简短回答，不要使用 Markdown。".into(),
                messages: vec![crate::ai::ChatMessage {
                    role: "user".into(),
                    content: prompt,
                }],
                reasoning_effort,
                service_tier,
                max_tokens: 160,
                timeout_ms: timeout_sec * 1000,
                stream: req.stream.unwrap_or(true),
                preview: None,
                allow_chat_fallback: None,
                tools: None,
                first_round_tool_choice: None,
                downgrade_on_silent_tool_ignore: false,
                max_tool_rounds: 0,
            }, None)
            .await.map_err(|e| {
                // Keep the provider's diagnostic while excluding request URLs and secrets.
                anyhow!(e.diagnostic())
            })?;
            Ok(serde_json::json!({ "ok": true, "result": res }))
        }
        "ai_tool_test" => {
            let api_url = req
                .api_url
                .clone()
                .unwrap_or_else(|| values.get("MC_AI_API_URL").cloned().unwrap_or_default());
            let api_key = resolve_req_api_key(&req, &values);
            let protocol = req
                .protocol
                .clone()
                .or_else(|| values.get("MC_AI_PROTOCOL").cloned())
                .unwrap_or_else(|| "auto".into())
                .trim()
                .to_ascii_lowercase();
            let model = req
                .model
                .clone()
                .or_else(|| values.get("MC_AI_MODEL").cloned())
                .unwrap_or_else(|| "gpt-4o-mini".into());
            let reasoning_effort = req
                .reasoning_effort
                .clone()
                .or_else(|| values.get("MC_AI_REASONING_EFFORT").cloned())
                .unwrap_or_default();
            let service_tier = req
                .service_tier
                .clone()
                .or_else(|| values.get("MC_AI_SERVICE_TIER").cloned())
                .unwrap_or_default();
            let timeout_sec = req
                .timeout_seconds
                .or_else(|| {
                    values
                        .get("MC_AI_TIMEOUT_SECONDS")
                        .and_then(|s| s.parse().ok())
                })
                .unwrap_or(45)
                .clamp(5, 180);
            let wiki_base_url = normalize_wiki_base_url(
                req.wiki_base_url
                    .as_deref()
                    .or_else(|| values.get("MC_AI_WIKI_BASE_URL").map(String::as_str))
                    .unwrap_or(DEFAULT_WIKI_BASE_URL),
            );
            let wiki_timeout_sec = req
                .wiki_timeout_seconds
                .or_else(|| {
                    values
                        .get("MC_AI_WIKI_TIMEOUT_SECONDS")
                        .and_then(|s| s.parse().ok())
                })
                .unwrap_or(5)
                .clamp(2, 15);
            let prompt = req
                .prompt
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "下半砖铺一层地毯能避免小黑瞬移上面吗？".into());

            let report = crate::ai::run_ai_tool_self_test(
                &api_url,
                &api_key,
                &protocol,
                &model,
                &reasoning_effort,
                &service_tier,
                timeout_sec * 1000,
                &wiki_base_url,
                wiki_timeout_sec * 1000,
                &prompt,
            )
            .await;
            Ok(serde_json::json!({ "ok": true, "toolTest": report }))
        }
        "update" => {
            let input_map = req
                .values
                .ok_or_else(|| anyhow!("values must be an object"))?;
            for (k, v) in input_map {
                if !EDITABLE_KEYS.contains(&k.as_str()) {
                    bail!("field is not editable: {}", k);
                }
                let s = match v {
                    Value::String(s) => s,
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                values.insert(k, s);
            }
            match req.password_action.as_deref() {
                Some("set") => {
                    let p = req.password.unwrap_or_default();
                    if p.is_empty()
                        || p.contains('\r')
                        || p.contains('\n')
                        || p.contains('\0')
                        || p.len() > 256
                        || p.trim().is_empty()
                    {
                        bail!("MC_LOGIN_PASSWORD is invalid");
                    }
                    values.insert("MC_LOGIN_PASSWORD".into(), p);
                }
                Some("clear") => {
                    values.remove("MC_LOGIN_PASSWORD");
                }
                _ => {}
            }
            match req.ai_api_key_action.as_deref() {
                Some("set") => {
                    let k = req.ai_api_key.unwrap_or_default().trim().to_string();
                    if k.is_empty()
                        || k.contains('\r')
                        || k.contains('\n')
                        || k.contains('\0')
                        || k.len() > 512
                    {
                        bail!("MC_AI_API_KEY is invalid");
                    }
                    values.insert("MC_AI_API_KEY".into(), k);
                }
                Some("clear") => {
                    values.remove("MC_AI_API_KEY");
                }
                _ => {}
            }
            validate_env_map(&mut values)?;
            #[cfg(windows)]
            BotConfig::from_lookup(|key| values.get(key).cloned())?;
            write_env_atomic(config_path, &values, &original_content)?;
            Ok(build_get_response(&values))
        }
        _ => bail!("action must be get, update, ai_probe, ai_test, wiki_test, or ai_tool_test"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_snapshot_handles_key_removal_and_rejects_invalid_values() {
        let mut values = parse_env_content("MC_HOST=localhost\nMC_USERNAME=TestBot\nMC_AI_API_KEY=old-test-key\n");
        let original = BotConfig::from_lookup(|key| values.get(key).cloned()).unwrap();
        values.remove("MC_AI_API_KEY");
        values.insert("MC_AI_MODEL".into(), "new-model".into());
        let next = BotConfig::from_lookup(|key| values.get(key).cloned()).unwrap();
        assert!(next.ai_api_key.is_empty());
        assert_eq!(next.ai_model, "new-model");
        assert_eq!(original.ai_api_key, "old-test-key");
        values.insert("MC_AI_MAX_CONCURRENT".into(), "0".into());
        assert!(BotConfig::from_lookup(|key| values.get(key).cloned()).is_err());
    }

    #[test]
    fn test_env_roundtrip_and_offline_only() {
        let raw = "# Comment\nMC_HOST=\"play.example.com\"\nMC_USERNAME=\"Bot\"\nMC_AUTH=\"offline\"\nMC_VERSION=\"26.1\"\nCUSTOM_UNMANAGED=keep\n";
        let mut map = parse_env_content(raw);
        assert_eq!(map.get("MC_HOST").unwrap(), "play.example.com");
        assert!(validate_env_map(&mut map).is_ok());

        let rendered = render_env_content(&map, raw);
        assert!(rendered.contains("# Comment"));
        assert!(rendered.contains("CUSTOM_UNMANAGED=keep"));
        assert!(rendered.contains("MC_AUTH=\"offline\""));

        map.insert("MC_AUTH".into(), "microsoft".into());
        assert!(validate_env_map(&mut map).is_err());
    }
}
