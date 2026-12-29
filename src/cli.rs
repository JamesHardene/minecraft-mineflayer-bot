use crate::ai::{ai_protocol_label, analyze_ai_url, parse_incoming_whisper};
use crate::config::{
    default_control_endpoint, default_data_dir, mask_secret, normalize_url_input,
    normalize_wiki_base_url, AI_PROTOCOLS, DEFAULT_WIKI_BASE_URL, MC_WIKI_MODES,
};
use crate::wiki::{search_minecraft_wiki, wiki_mode_label, WikiSearchOptions};
use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, FixedOffset, Utc};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
#[cfg(unix)]
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const APP_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const REFRESH_MS: u64 = 2000;

fn status_file_path() -> String {
    env::var("MCBOT_STATUS_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            default_data_dir()
                .join("status.json")
                .to_string_lossy()
                .into_owned()
        })
}

fn control_socket_path() -> String {
    env::var("MCBOT_CONTROL_SOCKET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_control_endpoint().to_string_lossy().into_owned())
}

#[cfg(unix)]
fn service_name() -> String {
    env::var("MCBOT_SERVICE_NAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "minecraft-bot.service".to_string())
}

#[cfg(unix)]
fn config_admin_bin() -> String {
    env::var("MCBOT_CONFIG_ADMIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/usr/local/sbin/mcbot-config".to_string())
}

#[cfg(unix)]
fn update_helper_bin() -> String {
    env::var("MCBOT_UPDATE_HELPER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/usr/local/sbin/mcbot-update".to_string())
}

fn github_repo() -> String {
    env::var("MCBOT_GITHUB_REPO")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "JamesHardene/minecraft-mineflayer-bot".to_string())
}

fn no_color() -> bool {
    env::var("NO_COLOR").map(|v| !v.is_empty()).unwrap_or(false) || !io::stdout().is_terminal()
}

fn paint(code: &str, value: &str) -> String {
    if no_color() {
        value.to_string()
    } else {
        format!("\x1b[{}m{}\x1b[0m", code, value)
    }
}

#[cfg(unix)]
fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

fn read_status() -> Value {
    let path = status_file_path();
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(v) if v.is_object() => v,
            Ok(_) => json!({
                "status": "read_error",
                "serverName": "-",
                "serverAddress": "-",
                "botUsername": "-",
                "botUuid": null,
                "lastError": "status file does not contain a JSON object"
            }),
            Err(e) => json!({
                "status": "read_error",
                "serverName": "-",
                "serverAddress": "-",
                "botUsername": "-",
                "botUuid": null,
                "lastError": e.to_string()
            }),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({
            "status": "not_started",
            "serverName": "-",
            "serverAddress": "-",
            "botUsername": "-",
            "botUuid": null,
            "lastError": "status file does not exist; the service may not have started yet"
        }),
        Err(e) => json!({
            "status": "read_error",
            "serverName": "-",
            "serverAddress": "-",
            "botUsername": "-",
            "botUuid": null,
            "lastError": e.to_string()
        }),
    }
}

fn val_str(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn value_or_dash(opt: Option<String>) -> String {
    opt.filter(|s| !s.is_empty()).unwrap_or_else(|| "-".into())
}

fn format_duration_ms(ms: i64) -> String {
    if ms < 0 {
        return "-".into();
    }
    let mut secs = ms / 1000;
    let days = secs / 86400;
    secs %= 86400;
    let hours = secs / 3600;
    secs %= 3600;
    let minutes = secs / 60;
    secs %= 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{}d", days));
    }
    if hours > 0 || !parts.is_empty() {
        parts.push(format!("{}h", hours));
    }
    if minutes > 0 || !parts.is_empty() {
        parts.push(format!("{}m", minutes));
    }
    parts.push(format!("{}s", secs));
    parts.join(" ")
}

fn duration_since(iso: Option<&str>, end_iso: Option<&str>) -> String {
    let Some(start_str) = iso else {
        return "-".into();
    };
    let Ok(start_dt) = DateTime::parse_from_rfc3339(start_str) else {
        return "-".into();
    };
    let end_dt = if let Some(e) = end_iso {
        match DateTime::parse_from_rfc3339(e) {
            Ok(dt) => dt.with_timezone(&Utc),
            Err(_) => return "-".into(),
        }
    } else {
        Utc::now()
    };
    let diff = end_dt
        .signed_duration_since(start_dt.with_timezone(&Utc))
        .num_milliseconds();
    format_duration_ms(diff)
}

fn format_time_utc8(iso: Option<&str>) -> String {
    let Some(s) = iso else {
        return "-".into();
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(s) else {
        return "-".into();
    };
    let tz = FixedOffset::east_opt(8 * 3600).unwrap();
    dt.with_timezone(&tz).format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn format_clock_time_utc8(iso: Option<&str>) -> String {
    let dt = iso
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(Utc::now);
    let tz = FixedOffset::east_opt(8 * 3600).unwrap();
    dt.with_timezone(&tz).format("%H:%M:%S").to_string()
}

fn format_position(pos: Option<&Value>) -> String {
    let Some(p) = pos else {
        return "-".into();
    };
    let (Some(x), Some(y), Some(z)) = (
        p.get("x").and_then(Value::as_f64),
        p.get("y").and_then(Value::as_f64),
        p.get("z").and_then(Value::as_f64),
    ) else {
        return "-".into();
    };
    format!("{:.2}, {:.2}, {:.2}", x, y, z)
}

fn status_label(status: &str) -> String {
    let (label, color) = match status {
        "starting" => ("启动中", "33"),
        "connecting" => ("连接中", "33"),
        "logged_in" => ("已登录，等待出生点", "33"),
        "online" => ("在线", "32"),
        "reconnecting" => ("等待重连", "33"),
        "offline" => ("离线", "31"),
        "kicked" => ("被服务器踢出", "31"),
        "error" => ("错误", "31"),
        "stopping" => ("停止中", "33"),
        "stopped" => ("已停止", "90"),
        "not_started" => ("未启动", "90"),
        "read_error" => ("状态读取失败", "31"),
        other => (other, "37"),
    };
    paint(color, label)
}

fn metric_line(label: &str, value: String) -> String {
    format!("{}{}", paint("36", &format!("{:<14}", label)), value)
}

fn append_status_fields(lines: &mut Vec<String>, st: &Value) {
    let status_str = st.get("status").and_then(Value::as_str).unwrap_or("-");
    lines.push(metric_line("状态", status_label(status_str)));
    lines.push(metric_line(
        "机器人用户名",
        value_or_dash(val_str(st, "botUsername")),
    ));
    lines.push(metric_line(
        "机器人 UUID",
        value_or_dash(val_str(st, "botUuid")),
    ));
    lines.push(metric_line(
        "服务器名称",
        value_or_dash(val_str(st, "serverName").or_else(|| val_str(st, "host"))),
    ));
    let addr = val_str(st, "serverAddress").or_else(|| {
        val_str(st, "host").map(|h| {
            let p = st.get("port").and_then(Value::as_u64).unwrap_or(25565);
            format!("{}:{}", h, p)
        })
    });
    lines.push(metric_line("服务器地址", value_or_dash(addr)));
    let lat = st
        .get("latencyMs")
        .and_then(Value::as_i64)
        .map(|ms| format!("{} ms", ms));
    lines.push(metric_line("服务器延迟", value_or_dash(lat)));
    let players = st
        .get("onlinePlayers")
        .and_then(Value::as_u64)
        .map(|n| format!("{}（可见列表）", n));
    lines.push(metric_line("服务器人数", value_or_dash(players)));
    lines.push(metric_line("所在世界", value_or_dash(val_str(st, "world"))));
    lines.push(metric_line("机器人坐标", format_position(st.get("position"))));
    lines.push(metric_line(
        "机器人运行时间",
        duration_since(st.get("startedAt").and_then(Value::as_str), None),
    ));
    lines.push(metric_line(
        "连接运行时间",
        duration_since(
            st.get("connectedAt").and_then(Value::as_str),
            st.get("disconnectedAt").and_then(Value::as_str),
        ),
    ));
    lines.push(metric_line(
        "重连次数",
        value_or_dash(val_str(st, "reconnectAttempt")),
    ));
    lines.push(metric_line(
        "最后更新",
        format_time_utc8(st.get("lastUpdateAt").and_then(Value::as_str)),
    ));

    if let Some(next_rc) = st.get("nextReconnectAt").and_then(Value::as_str) {
        lines.push(metric_line("下次重连", format_time_utc8(Some(next_rc))));
    }
    if let Some(kick) = st.get("kickedReason").and_then(Value::as_str) {
        if !kick.is_empty() {
            lines.push(metric_line("踢出原因", paint("31", kick)));
        }
    }
    if let Some(err) = st.get("lastError").and_then(Value::as_str) {
        if !err.is_empty() {
            lines.push(metric_line("最近错误", paint("31", err)));
        }
    }
}

fn render_status(st: &Value) -> String {
    let mut lines = Vec::new();
    lines.push(paint("1;36", "Minecraft 挂机机器人状态 (Rust v2)"));
    lines.push(String::new());
    append_status_fields(&mut lines, st);
    lines.push(String::new());
    lines.join("\n")
}

fn print_once() {
    println!("{}", render_status(&read_status()));
}

fn watch_status() -> Result<()> {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        print_once();
        return Ok(());
    }
    terminal::enable_raw_mode()?;
    let result = (|| -> Result<()> {
        loop {
            print!("\x1b[2J\x1b[H{}\r\n(按 q 或 Ctrl+C 退出)", render_status(&read_status()).replace('\n', "\r\n"));
            io::stdout().flush()?;
            if event::poll(Duration::from_millis(REFRESH_MS))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind != KeyEventKind::Press {
                        continue;
                    }
                    if k.code == KeyCode::Char('q')
                        || k.code == KeyCode::Char('Q')
                        || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL))
                    {
                        break;
                    }
                }
            }
        }
        Ok(())
    })();
    let _ = terminal::disable_raw_mode();
    println!();
    result
}

// ============================================================================
// Control Unix Socket Client
// ============================================================================

#[cfg(unix)]
async fn one_shot_control(op: &str, text: &str) -> Result<Value> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::time::timeout;

    let sock = control_socket_path();
    let stream = timeout(Duration::from_secs(10), UnixStream::connect(&sock))
        .await
        .map_err(|_| anyhow!("连接控制 socket 超时：{}", sock))??;
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    let req_id = format!(
        "cli-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let payload = json!({ "id": req_id, "op": op, "text": text });
    w.write_all(format!("{}\n", payload).as_bytes()).await?;
    w.flush().await?;

    let mut line = String::new();
    timeout(Duration::from_secs(10), async {
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                bail!("控制连接已关闭");
            }
            let msg: Value = serde_json::from_str(line.trim())?;
            if msg.get("id").and_then(Value::as_str) == Some(req_id.as_str()) {
                if msg.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(msg);
                }
                let err = msg
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("机器人拒绝了请求");
                bail!("{}", err);
            }
        }
    })
    .await
    .map_err(|_| anyhow!("等待机器人响应超时"))?
}

#[cfg(not(unix))]
#[derive(serde::Deserialize)]
struct WindowsControl {
    host: String,
    port: u16,
    token: String,
    pid: u32,
}

#[cfg(not(unix))]
impl WindowsControl {
    fn parse(raw: &str) -> Result<Self> {
        let endpoint: Self = serde_json::from_str(raw)?;
        if endpoint.host != "127.0.0.1"
            || endpoint.port == 0
            || endpoint.pid == 0
            || endpoint.token.len() != 32
            || !endpoint.token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            bail!("本地控制端点无效");
        }
        Ok(endpoint)
    }

    // The synchronous CLI menu also calls this on a Tokio runtime thread.
    // Bound every read and require a matching reply before reporting success.
    fn request(&self, op: &str) -> Result<Value> {
        use std::io::{BufRead, Read};
        let addr = ([127, 0, 0, 1], self.port).into();
        let timeout = Duration::from_millis(600);
        let mut stream = std::net::TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_write_timeout(Some(timeout))?;
        stream.set_read_timeout(Some(timeout))?;
        let id = rand::random::<u32>();
        writeln!(stream, "{}", json!({"id": id, "op": op, "token": self.token}))?;
        let mut line = String::new();
        io::BufReader::new(stream).take(1024 * 1024).read_line(&mut line)?;
        let reply: Value = serde_json::from_str(&line)?;
        if reply["ok"] != true || reply["op"] != op || reply["id"] != id {
            bail!("机器人未确认控制请求 {op}");
        }
        if op == "status" && reply["status"]["processPid"] != self.pid {
            bail!("机器人进程与控制端点不匹配");
        }
        Ok(reply)
    }
}

#[cfg(not(unix))]
fn read_windows_control_info() -> Result<WindowsControl> {
    let path = control_socket_path();
    let raw = fs::read_to_string(&path)
        .map_err(|_| anyhow!("机器人未运行或尚未就绪（找不到 {}）", path))?;
    WindowsControl::parse(&raw)
}

#[cfg(not(unix))]
async fn one_shot_control(op: &str, text: &str) -> Result<Value> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;
    use tokio::time::timeout;

    let WindowsControl { host, port, token, .. } = read_windows_control_info()?;
    let addr = format!("{}:{}", host, port);
    let stream = timeout(Duration::from_secs(5), TcpStream::connect(&addr))
        .await
        .map_err(|_| anyhow!("连接本地控制端口超时（{}），请确认机器人正在运行", addr))?
        .map_err(|e| anyhow!("无法连接本地控制端口（{}）：{}", addr, e))?;
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    let req_id = format!(
        "cli-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let payload = json!({ "id": req_id, "token": token, "op": op, "text": text });
    w.write_all(format!("{}\n", payload).as_bytes()).await?;
    w.flush().await?;

    let mut line = String::new();
    timeout(Duration::from_secs(10), async {
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                bail!("控制连接已关闭");
            }
            let msg: Value = serde_json::from_str(line.trim())?;
            if msg.get("id").and_then(Value::as_str) == Some(req_id.as_str()) {
                if msg.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(msg);
                }
                let err = msg
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("机器人拒绝了请求");
                bail!("{}", err);
            }
        }
    })
    .await
    .map_err(|_| anyhow!("等待机器人响应超时"))?
}

#[cfg(unix)]
async fn chat_console() -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::time::timeout;

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("mcbot chat 需要交互式 TTY；请使用 mcbot say 或 mcbot command 发送单条内容");
    }

    let sock = control_socket_path();
    let stream = timeout(Duration::from_secs(10), UnixStream::connect(&sock))
        .await
        .map_err(|_| anyhow!("连接控制 socket 超时：{}", sock))??;
    let (r, mut w) = stream.into_split();
    let mut sock_reader = BufReader::new(r);

    w.write_all(b"{\"id\":\"subscribe\",\"op\":\"subscribe\"}\n")
        .await?;
    w.flush().await?;

    println!("输入普通文本让机器人发言；以 / 开头的内容会作为 Minecraft 指令发送。");
    println!(":status 查看状态，:help 查看帮助，:quit 或 :exit 退出。");
    print!("> ");
    io::stdout().flush()?;

    let mut stdin_reader = BufReader::new(tokio::io::stdin());
    let mut sock_line = String::new();
    let mut in_line = String::new();

    loop {
        sock_line.clear();
        in_line.clear();
        tokio::select! {
            res = sock_reader.read_line(&mut sock_line) => {
                match res {
                    Ok(0) | Err(_) => {
                        println!("\n控制连接已关闭。");
                        break;
                    }
                    Ok(_) => {
                        if let Ok(msg) = serde_json::from_str::<Value>(sock_line.trim()) {
                            let ev = msg.get("event").and_then(Value::as_str).unwrap_or("");
                            let op = msg.get("op").and_then(Value::as_str).unwrap_or("");
                            if ev == "message" {
                                let t = format_clock_time_utc8(msg.get("time").and_then(Value::as_str));
                                let text = msg.get("text").and_then(Value::as_str).unwrap_or("");
                                print!("\r\x1b[K{}\n> ", paint("33", &format!("[{}] {}", t, text)));
                                io::stdout().flush()?;
                            } else if ev == "status" {
                                let st = msg.get("status").and_then(|s| s.get("status")).and_then(Value::as_str).unwrap_or("-");
                                print!("\r\x1b[K{}\n> ", paint("90", &format!("[状态] {}", st)));
                                io::stdout().flush()?;
                            } else if op == "status" && msg.get("ok").and_then(Value::as_bool) == Some(true) {
                                if let Some(st) = msg.get("status") {
                                    print!("\r\x1b[K{}\n> ", render_status(st));
                                    io::stdout().flush()?;
                                }
                            } else if (op == "say" || op == "command") && msg.get("ok").and_then(Value::as_bool) == Some(true) {
                                let txt = msg.get("text").or_else(|| msg.get("command")).and_then(Value::as_str).unwrap_or("");
                                print!("\r\x1b[K{}\n> ", paint("32", &format!("[已发送] {}", txt)));
                                io::stdout().flush()?;
                            } else if msg.get("id").is_some() && msg.get("ok").and_then(Value::as_bool) == Some(false) {
                                let err = msg.get("error").and_then(Value::as_str).unwrap_or("请求失败");
                                print!("\r\x1b[K{}\n> ", paint("31", &format!("[错误] {}", err)));
                                io::stdout().flush()?;
                            }
                        }
                    }
                }
            }
            res = stdin_reader.read_line(&mut in_line) => {
                match res {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let input = in_line.trim();
                        if input.is_empty() {
                            print!("> ");
                            io::stdout().flush()?;
                            continue;
                        }
                        if input == ":quit" || input == ":exit" {
                            break;
                        }
                        if input == ":help" {
                            println!("输入普通文本让机器人发言；以 / 开头的内容会作为 Minecraft 指令发送。");
                            println!(":status 查看状态，:help 查看帮助，:quit 或 :exit 退出。");
                            print!("> ");
                            io::stdout().flush()?;
                            continue;
                        }
                        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
                        let req = if input == ":status" {
                            json!({ "id": format!("status-{}", ts), "op": "status" })
                        } else if input.starts_with('/') {
                            json!({ "id": format!("command-{}", ts), "op": "command", "text": input })
                        } else {
                            json!({ "id": format!("say-{}", ts), "op": "say", "text": input })
                        };
                        w.write_all(format!("{}\n", req).as_bytes()).await?;
                        w.flush().await?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(not(unix))]
async fn chat_console() -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;
    use tokio::time::timeout;

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("mcbot chat 需要交互式终端；请使用 mcbot say 或 mcbot command 发送单条内容");
    }

    let WindowsControl { host, port, token, .. } = read_windows_control_info()?;
    let addr = format!("{}:{}", host, port);
    let stream = timeout(Duration::from_secs(5), TcpStream::connect(&addr))
        .await
        .map_err(|_| anyhow!("连接本地控制端口超时（{}），请确认机器人正在运行", addr))?
        .map_err(|e| anyhow!("无法连接本地控制端口（{}）：{}", addr, e))?;
    let (r, mut w) = stream.into_split();
    let mut sock_reader = BufReader::new(r);

    let sub_req = json!({ "id": "subscribe", "token": token, "op": "subscribe" });
    w.write_all(format!("{}\n", sub_req).as_bytes()).await?;
    w.flush().await?;

    println!("输入普通文本让机器人发言；以 / 开头的内容会作为 Minecraft 指令发送。");
    println!(":status 查看状态，:help 查看帮助，:quit 或 :exit 退出。");
    print!("> ");
    io::stdout().flush()?;

    let mut stdin_reader = BufReader::new(tokio::io::stdin());
    let mut sock_line = String::new();
    let mut in_line = String::new();

    loop {
        sock_line.clear();
        in_line.clear();
        tokio::select! {
            res = sock_reader.read_line(&mut sock_line) => {
                match res {
                    Ok(0) | Err(_) => {
                        println!("\n控制连接已关闭。");
                        break;
                    }
                    Ok(_) => {
                        if let Ok(msg) = serde_json::from_str::<Value>(sock_line.trim()) {
                            let ev = msg.get("event").and_then(Value::as_str).unwrap_or("");
                            let op = msg.get("op").and_then(Value::as_str).unwrap_or("");
                            if ev == "message" {
                                let t = format_clock_time_utc8(msg.get("time").and_then(Value::as_str));
                                let text = msg.get("text").and_then(Value::as_str).unwrap_or("");
                                print!("\r\x1b[K{}\n> ", paint("33", &format!("[{}] {}", t, text)));
                                io::stdout().flush()?;
                            } else if ev == "status" {
                                let st = msg.get("status").and_then(|s| s.get("status")).and_then(Value::as_str).unwrap_or("-");
                                print!("\r\x1b[K{}\n> ", paint("90", &format!("[状态] {}", st)));
                                io::stdout().flush()?;
                            } else if op == "status" && msg.get("ok").and_then(Value::as_bool) == Some(true) {
                                if let Some(st) = msg.get("status") {
                                    print!("\r\x1b[K{}\n> ", render_status(st));
                                    io::stdout().flush()?;
                                }
                            } else if (op == "say" || op == "command") && msg.get("ok").and_then(Value::as_bool) == Some(true) {
                                let txt = msg.get("text").or_else(|| msg.get("command")).and_then(Value::as_str).unwrap_or("");
                                print!("\r\x1b[K{}\n> ", paint("32", &format!("[已发送] {}", txt)));
                                io::stdout().flush()?;
                            } else if msg.get("id").is_some() && msg.get("ok").and_then(Value::as_bool) == Some(false) {
                                let err = msg.get("error").and_then(Value::as_str).unwrap_or("请求失败");
                                print!("\r\x1b[K{}\n> ", paint("31", &format!("[错误] {}", err)));
                                io::stdout().flush()?;
                            }
                        }
                    }
                }
            }
            res = stdin_reader.read_line(&mut in_line) => {
                match res {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let input = in_line.trim();
                        if input.is_empty() {
                            print!("> ");
                            io::stdout().flush()?;
                            continue;
                        }
                        if input == ":quit" || input == ":exit" {
                            break;
                        }
                        if input == ":help" {
                            println!("输入普通文本让机器人发言；以 / 开头的内容会作为 Minecraft 指令发送。");
                            println!(":status 查看状态，:help 查看帮助，:quit 或 :exit 退出。");
                            print!("> ");
                            io::stdout().flush()?;
                            continue;
                        }
                        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
                        let req = if input == ":status" {
                            json!({ "id": format!("status-{}", ts), "token": token, "op": "status" })
                        } else if input.starts_with('/') {
                            json!({ "id": format!("command-{}", ts), "token": token, "op": "command", "text": input })
                        } else {
                            json!({ "id": format!("say-{}", ts), "token": token, "op": "say", "text": input })
                        };
                        w.write_all(format!("{}\n", req).as_bytes()).await?;
                        w.flush().await?;
                    }
                }
            }
        }
    }
    Ok(())
}

// ============================================================================
// Systemd / Windows Background Process & Config Admin Helpers
// ============================================================================

#[cfg(unix)]
fn run_systemctl(action: &str) -> Result<()> {
    let svc = service_name();
    let status = if is_root() {
        Command::new("systemctl").args([action, &svc]).status()?
    } else {
        Command::new("sudo")
            .args(["systemctl", action, &svc])
            .status()?
    };
    if !status.success() {
        bail!("systemctl {} failed", action);
    }
    Ok(())
}

#[cfg(unix)]
fn read_service_state() -> (String, String) {
    let svc = service_name();
    let query = |action: &str| -> String {
        Command::new("systemctl")
            .args([action, &svc])
            .output()
            .map(|o| {
                let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if s.is_empty() {
                    String::from_utf8_lossy(&o.stderr).trim().to_string()
                } else {
                    s
                }
            })
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".into())
    };
    (query("is-active"), query("is-enabled"))
}

#[cfg(unix)]
fn config_admin_request(request: &Value) -> Result<Value> {
    let bin = config_admin_bin();
    let mut cmd = if is_root() {
        Command::new(&bin)
    } else {
        let mut c = Command::new("sudo");
        c.arg(&bin);
        c
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{}", request)?;
    }
    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last_line = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .last();
    let Some(line) = last_line else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "{}",
            if stderr.is_empty() {
                "配置管理器没有返回结果".into()
            } else {
                stderr
            }
        );
    };
    let resp: Value = serde_json::from_str(line)?;
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("配置更新失败");
        bail!("{}", err);
    }
    Ok(resp)
}

#[cfg(not(unix))]
fn ensure_windows_config_exists() -> Result<std::path::PathBuf> {
    crate::config::ensure_portable_config_exists()
}

#[cfg(not(unix))]
fn is_windows_daemon_alive() -> bool {
    read_windows_control_info().and_then(|info| info.request("status")).is_ok()
}

#[cfg(not(unix))]
fn read_service_state() -> (String, String) {
    if is_windows_daemon_alive() {
        ("active".to_string(), "后台进程".to_string())
    } else {
        ("inactive".to_string(), "便携模式".to_string())
    }
}

#[cfg(not(unix))]
fn stop_windows_daemon() -> Result<()> {
    let path = std::path::PathBuf::from(control_socket_path());
    if !path.try_exists()? {
        crate::config::try_control_lock(&path, "daemon")
            .map_err(|e| anyhow!("后台仍在启动或关闭，暂时无法停止：{e}"))?;
        return Ok(());
    }
    let info = read_windows_control_info()?;
    if let Err(err) = info.request("status") {
        if err.downcast_ref::<io::Error>().map(io::Error::kind) == Some(io::ErrorKind::ConnectionRefused) {
            // Only clean up a stale endpoint while no daemon owns it.
            let _guard = crate::config::try_control_lock(&path, "daemon")?;
            if read_windows_control_info()?.token == info.token {
                fs::remove_file(&path)?;
                return Ok(());
            }
        }
        bail!("无法确认后台身份，未停止任何进程：{err}");
    }
    info.request("shutdown")?;
    for _ in 0..50 {
        if !path.try_exists()? && crate::config::try_control_lock(&path, "daemon").is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("后台未在规定时间内退出，未强制结束进程")
}

#[cfg(not(unix))]
fn start_windows_daemon() -> Result<()> {
    if is_windows_daemon_alive() {
        return Ok(());
    }
    let cfg_path = ensure_windows_config_exists()?;
    let raw_cfg = fs::read_to_string(&cfg_path)?;
    let map = crate::config::parse_env_content(&raw_cfg);
    let host = map.get("MC_HOST").map(|s| s.trim()).unwrap_or("");
    let user = map.get("MC_USERNAME").map(|s| s.trim()).unwrap_or("");
    if host.is_empty() || host == "play.example.com" || user.is_empty() {
        bail!(
            "请先选择 2. 编辑配置 填写服务器地址和机器人用户名（配置文件：{}）",
            cfg_path.display()
        );
    }

    let path = std::path::PathBuf::from(control_socket_path());
    {
        let _guard = crate::config::try_control_lock(&path, "daemon")
            .map_err(|e| anyhow!("已有后台正在运行或控制端点无法使用：{e}"))?;
        if path.try_exists()? {
            if let Ok(info) = read_windows_control_info() {
                match info.request("status") {
                    Ok(_) => return Ok(()),
                    Err(err) if err.downcast_ref::<io::Error>().map(io::Error::kind)
                        == Some(io::ErrorKind::ConnectionRefused) => {}
                    Err(err) => bail!("当前控制端点仍在使用，无法确认后台状态：{err}"),
                }
            }
            // The daemon atomically replaces stale metadata once it is ready.
        }
    }
    let log_path = crate::config::default_log_file();
    if let Some(parent) = log_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let log_out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let log_err = log_out.try_clone()?;

    #[cfg(windows)]
    {
        // Redirecting the daemon's stdio does not close inherited copies of
        // the desktop CLI's pipes. Those copies keep the parent waiting for
        // EOF until the daemon exits, even after a successful start.
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{
            SetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        };
        for handle in [
            io::stdin().as_raw_handle(),
            io::stdout().as_raw_handle(),
            io::stderr().as_raw_handle(),
        ] {
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                continue;
            }
            // SAFETY: borrowed process standard handles, never closed here.
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
    }

    let exe = env::current_exe()?;
    let mut cmd = Command::new(&exe);
    cmd.arg("daemon")
        .env("MCBOT_CONFIG_FILE", &cfg_path)
        .env("MCBOT_CONTROL_SOCKET", &path)
        .env("MCBOT_STATUS_FILE", status_file_path())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;

    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            // A login rejection can complete before our first control poll.
            let snapshot = read_status();
            if status.success() && snapshot["processPid"] == child.id()
                && snapshot["status"] == "stopped" && snapshot["haltedOnKick"] == true
            {
                return Ok(());
            }
            bail!("后台进程意外退出（{status}），请检查配置和日志：{}", log_path.display());
        }
        if let Ok(info) = read_windows_control_info() {
            if info.pid == child.id() && info.request("status").is_ok() {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // This is the handle returned by spawn, never a PID read from the endpoint.
    child.kill()?;
    child.wait()?;
    bail!("等待后台就绪超时，启动已取消。请检查日志：{}", log_path.display())
}

#[cfg(not(unix))]
fn run_systemctl(action: &str) -> Result<()> {
    let path = std::path::PathBuf::from(control_socket_path());
    let _operation = crate::config::try_control_lock(&path, "operation")
        .map_err(|e| anyhow!("正在执行其他启停操作或控制目录不可用：{e}"))?;
    match action {
        "start" => start_windows_daemon(),
        "stop" => stop_windows_daemon(),
        "restart" => {
            stop_windows_daemon()?;
            start_windows_daemon()
        }
        other => bail!("不支持的操作：{}", other),
    }
}

#[cfg(all(windows, test))]
mod windows_control_tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;

    #[test]
    fn reject_invalid_control_metadata() {
        let mut data = json!({"host":"127.0.0.1","port":21000,"pid":10,"token":"0".repeat(32)});
        assert!(WindowsControl::parse(&data.to_string()).is_ok());
        for (key, invalid) in [
            ("port", json!(65536)), ("port", json!(0)), ("host", json!("192.0.2.1")),
            ("pid", json!(0)), ("token", json!("")), ("token", json!("X".repeat(32))),
        ] {
            let saved = data[key].take();
            data[key] = invalid;
            assert!(WindowsControl::parse(&data.to_string()).is_err());
            data[key] = saved;
        }
    }

    #[test]
    fn ready_requires_matching_process_and_ack() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let info = WindowsControl {
            host: "127.0.0.1".into(), port: listener.local_addr().unwrap().port(),
            token: "0".repeat(32), pid: 17,
        };
        let server = std::thread::spawn(move || {
            for (pid, ok) in [(17, true), (42, true), (17, false)] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                io::BufReader::new(&stream).read_line(&mut line).unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                let reply = json!({"id":req["id"],"op":req["op"],"ok":ok,"status":{"processPid":pid}});
                writeln!(stream, "{reply}").unwrap();
            }
        });
        assert!(info.request("status").is_ok());
        assert!(info.request("status").is_err());
        assert!(info.request("status").is_err());
        server.join().unwrap();
    }

    #[test]
    fn lifetime_lock_releases_without_removing_the_file() {
        use crate::config::try_control_lock;
        let dir = env::temp_dir().join(format!("mcbot-lock-test-{}", rand::random::<u64>()));
        let path = dir.join("control.json");
        let lock = try_control_lock(&path, "daemon").unwrap();
        assert!(try_control_lock(&path, "daemon").is_err());
        drop(lock);
        drop(try_control_lock(&path, "daemon").unwrap());
        fs::remove_file(dir.join("control.json.daemon.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

#[cfg(not(unix))]
fn config_admin_request(request: &Value) -> Result<Value> {
    let cfg_path = ensure_windows_config_exists()?;
    let exe = env::current_exe()?;
    let mut cmd = Command::new(&exe);
    cmd.arg("config-admin")
        .env("MCBOT_CONFIG_FILE", &cfg_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{}", request)?;
    }
    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last_line = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .last();
    let Some(line) = last_line else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "{}",
            if stderr.is_empty() {
                "配置管理器没有返回结果".into()
            } else {
                stderr
            }
        );
    };
    let resp: Value = serde_json::from_str(line)?;
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("配置更新失败");
        bail!("{}", err);
    }
    Ok(resp)
}

fn prompt_line(question: &str) -> Result<Option<String>> {
    print!("{}", question);
    io::stdout().flush()?;
    let mut buf = String::new();
    let n = io::stdin().read_line(&mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(buf.trim().to_string()))
}

fn prompt_secret(question: &str) -> Result<Option<String>> {
    print!("{}", question);
    io::stdout().flush()?;
    if !io::stdin().is_terminal() {
        return prompt_line("");
    }
    terminal::enable_raw_mode()?;
    let mut value = String::new();
    let res = (|| -> Result<Option<String>> {
        loop {
            if let Event::Key(k) = event::read()? {
                if k.kind != KeyEventKind::Press {
                    continue;
                }
                match k.code {
                    KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                        return Ok(None);
                    }
                    KeyCode::Enter => return Ok(Some(value)),
                    KeyCode::Backspace => {
                        value.pop();
                    }
                    KeyCode::Char(c) => value.push(c),
                    _ => {}
                }
            }
        }
    })();
    let _ = terminal::disable_raw_mode();
    println!();
    res
}

// ============================================================================
// Menu 3: Edit Config
// ============================================================================

struct ConfigField {
    key: &'static str,
    label: &'static str,
    fallback: &'static str,
    secret: bool,
}

const BASIC_CONFIG_FIELDS: &[ConfigField] = &[
    ConfigField { key: "MC_HOST", label: "服务器地址", fallback: "", secret: false },
    ConfigField { key: "MC_PORT", label: "服务器端口", fallback: "25565", secret: false },
    ConfigField { key: "MC_USERNAME", label: "机器人用户名", fallback: "", secret: false },
    ConfigField { key: "MC_VERSION", label: "协议版本 (770-775: 1.21.5~26.1，auto 自动探测)", fallback: "26.1", secret: false },
    ConfigField { key: "MC_SERVER_NAME", label: "服务器名称", fallback: "", secret: false },
    ConfigField { key: "MC_LOGIN_PASSWORD", label: "插件登录密码", fallback: "", secret: true },
];

const ADVANCED_CONFIG_FIELDS: &[ConfigField] = &[
    ConfigField { key: "MC_LOGIN_COMMAND", label: "登录命令", fallback: "/l", secret: false },
    ConfigField { key: "MC_LOGIN_DELAY_SECONDS", label: "登录延迟 (秒)", fallback: "3", secret: false },
    ConfigField { key: "MC_RECONNECT_INITIAL_SECONDS", label: "初始重连 (秒)", fallback: "5", secret: false },
    ConfigField { key: "MC_RECONNECT_MAX_SECONDS", label: "最大重连 (秒)", fallback: "300", secret: false },
    ConfigField { key: "MC_RECONNECT_JITTER_SECONDS", label: "重连抖动 (秒)", fallback: "3", secret: false },
    ConfigField { key: "MC_STATUS_INTERVAL_SECONDS", label: "状态刷新 (秒)", fallback: "3", secret: false },
    ConfigField { key: "MC_ANTIAFK", label: "Anti-AFK (true/false)", fallback: "true", secret: false },
    ConfigField { key: "MC_ANTIAFK_INTERVAL_SECONDS", label: "Anti-AFK 间隔 (秒)", fallback: "45", secret: false },
    ConfigField { key: "MC_PHYSICS_ENABLED", label: "物理模拟 (反作弊服建议 false)", fallback: "false", secret: false },
    ConfigField { key: "MC_AUTO_RECONNECT", label: "断线自动重连 (true/false)", fallback: "true", secret: false },
    ConfigField { key: "MC_STOP_ON_KICK", label: "被踢后停止重试 (true/false)", fallback: "true", secret: false },
    ConfigField { key: "MC_DEBUG_PACKETS", label: "日志输出数据包内容 (true/false)", fallback: "false", secret: false },
];

fn extract_values_map(resp: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(obj) = resp.get("values").and_then(Value::as_object) {
        for (k, v) in obj {
            map.insert(k.clone(), v.as_str().unwrap_or("").to_string());
        }
    }
    map
}

fn edit_config_menu() -> Result<()> {
    let current = config_admin_request(&json!({ "action": "get" }))?;
    let original = extract_values_map(&current);
    let mut draft = original.clone();
    let mut pwd_configured = current
        .get("passwordConfigured")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut pwd_action: Option<&'static str> = None;
    let mut pwd_value = String::new();
    let mut show_advanced = false;

    let all_fields: Vec<&ConfigField> = BASIC_CONFIG_FIELDS
        .iter()
        .chain(ADVANCED_CONFIG_FIELDS.iter())
        .collect();

    loop {
        let fields: Vec<&ConfigField> = if show_advanced {
            all_fields.clone()
        } else {
            BASIC_CONFIG_FIELDS.iter().collect()
        };

        let is_modified = |f: &ConfigField| -> bool {
            if f.secret {
                pwd_action.is_some()
            } else {
                draft.get(f.key).map(String::as_str).unwrap_or("")
                    != original.get(f.key).map(String::as_str).unwrap_or("")
            }
        };

        let dirty_count = all_fields.iter().filter(|f| is_modified(f)).count();
        println!(
            "\n{}{}",
            paint("1;36", "编辑配置（离线登录模式）"),
            if dirty_count > 0 {
                paint("33", &format!("（有 {} 项未保存修改）", dirty_count))
            } else {
                String::new()
            }
        );

        for (idx, field) in fields.iter().enumerate() {
            let modified = is_modified(field);
            let shown = if field.secret {
                match pwd_action {
                    Some("set") => "已修改（待保存）".to_string(),
                    Some("clear") => "将清除（待保存）".to_string(),
                    _ => {
                        if pwd_configured {
                            "已配置".to_string()
                        } else {
                            "未配置".to_string()
                        }
                    }
                }
            } else {
                let raw = draft.get(field.key).map(String::as_str).unwrap_or("");
                if !raw.is_empty() {
                    raw.to_string()
                } else if !field.fallback.is_empty() {
                    field.fallback.to_string()
                } else {
                    "-".to_string()
                }
            };
            let idx_text = if modified {
                format!("{:>3}", format!("*{}", idx + 1))
            } else {
                format!("{:>3}", idx + 1)
            };
            let line = format!(" {}. {}：{}", idx_text, field.label, shown);
            println!("{}", if modified { paint("1;33", &line) } else { line });
        }

        let adv_hint = if show_advanced {
            "a 收起高级项"
        } else {
            "a 展开高级项"
        };
        println!(
            "  {}",
            paint("90", &format!("[编号修改 | {} | s 保存并重启 | 0 取消返回]", adv_hint))
        );

        let Some(input) = prompt_line("配置> ")? else {
            return Ok(());
        };
        if input == "0" || input.eq_ignore_ascii_case("q") {
            if dirty_count > 0 {
                println!("已放弃未保存的修改。");
            }
            return Ok(());
        }
        if input.eq_ignore_ascii_case("a") {
            show_advanced = !show_advanced;
            continue;
        }
        if input.eq_ignore_ascii_case("s") {
            if dirty_count == 0 {
                println!("未作修改。");
                return Ok(());
            }
            draft.insert("MC_AUTH".into(), "offline".into());
            let mut req = json!({ "action": "update", "values": draft });
            if let Some(act) = pwd_action {
                req["passwordAction"] = json!(act);
                if act == "set" {
                    req["password"] = json!(pwd_value);
                }
            }
            config_admin_request(&req)?;
            #[cfg(unix)]
            {
                println!("配置已保存，正在重启服务...");
                if let Err(e) = run_systemctl("restart") {
                    eprintln!(
                        "[mcbot] 配置已保存，但服务重启失败：{}\n请执行 sudo systemctl restart {}",
                        e,
                        service_name()
                    );
                } else {
                    println!("服务已重启。");
                }
            }
            #[cfg(not(unix))]
            {
                if is_windows_daemon_alive() {
                    println!("配置已保存，正在重启后台进程...");
                    if let Err(e) = run_systemctl("restart") {
                        eprintln!("[mcbot] 配置已保存，但重启失败：{}", e);
                    } else {
                        println!("后台进程已重启。");
                    }
                } else {
                    println!("{}", paint("32", "配置已保存！可在主菜单选择 4. 启动服务 运行机器人。"));
                }
            }
            return Ok(());
        }

        let Ok(num) = input.parse::<usize>() else {
            println!("无效选项。");
            continue;
        };
        if num < 1 || num > fields.len() {
            println!("无效选项。");
            continue;
        }
        let field = fields[num - 1];
        if field.secret {
            if let Some(val) = prompt_secret("新插件密码（回车保留，输入 CLEAR 清除）：")? {
                if val == "CLEAR" {
                    pwd_action = Some("clear");
                    pwd_value.clear();
                    pwd_configured = false;
                } else if !val.is_empty() {
                    pwd_action = Some("set");
                    pwd_value = val;
                    pwd_configured = true;
                }
            }
        } else {
            let cur = draft
                .get(field.key)
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .unwrap_or(field.fallback);
            let shown_cur = if cur.is_empty() { "-" } else { cur };
            if let Some(next) = prompt_line(&format!("{} [{}]：", field.label, shown_cur))? {
                if !next.is_empty() {
                    draft.insert(field.key.to_string(), next);
                }
            }
        }
    }
}

// ============================================================================
// Menu 9: AI Settings (all 26 fields + w/m/t/f/k/p/c/s)
// ============================================================================

#[derive(Clone, Copy)]
enum AiFieldKind {
    Text,
    Secret,
    Bool,
    Protocol,
    Model,
    Effort,
    Tier,
    WikiMode,
    Clearable,
}

struct AiField {
    key: &'static str,
    label: &'static str,
    fallback: &'static str,
    kind: AiFieldKind,
}

const AI_CONFIG_FIELDS: &[AiField] = &[
    AiField { key: "MC_AI_ENABLED", label: "AI 私信自动回复开关", fallback: "false", kind: AiFieldKind::Bool },
    AiField { key: "MC_AI_PROTOCOL", label: "API 协议类型", fallback: "auto", kind: AiFieldKind::Protocol },
    AiField { key: "MC_AI_API_URL", label: "API 地址（支持域名 / /v1 / 完整端点）", fallback: "", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_API_KEY", label: "API Key", fallback: "", kind: AiFieldKind::Secret },
    AiField { key: "MC_AI_MODEL", label: "模型名称", fallback: "gpt-4o-mini", kind: AiFieldKind::Model },
    AiField { key: "MC_AI_REASONING_EFFORT", label: "思考强度", fallback: "", kind: AiFieldKind::Effort },
    AiField { key: "MC_AI_SERVICE_TIER", label: "OpenAI 速度档位 (service_tier)", fallback: "", kind: AiFieldKind::Tier },
    AiField { key: "MC_AI_CONTEXT_ENABLED", label: "上下文记忆开关", fallback: "true", kind: AiFieldKind::Bool },
    AiField { key: "MC_AI_MAX_HISTORY", label: "上下文保留轮数 (0-50)", fallback: "6", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_HISTORY_TTL_MINUTES", label: "上下文过期时间 (分钟, 1-1440)", fallback: "30", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_COOLDOWN_SECONDS", label: "单人冷却时间 (秒, 0-300)", fallback: "5", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_MAX_RPM", label: "全局每分钟上限 RPM (0=不限)", fallback: "20", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_MAX_RPH", label: "全局每小时上限 RPH (0=不限)", fallback: "200", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_MAX_CONCURRENT", label: "最大并发请求数 (1-20)", fallback: "3", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_TIMEOUT_SECONDS", label: "请求超时 (秒, 3-180)", fallback: "45", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_REPLY_COMMAND", label: "私信回复指令", fallback: "/m", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_SYSTEM_PROMPT", label: "系统提示词（输入 CLEAR 恢复默认）", fallback: "默认 Minecraft 助手提示词", kind: AiFieldKind::Clearable },
    AiField { key: "MC_AI_MAX_REPLY_LENGTH", label: "单条最大字数 (30-240)", fallback: "180", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_MAX_CHUNKS", label: "最大分段条数 (1-5)", fallback: "2", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_CHUNK_DELAY_MS", label: "分段发送间隔 (毫秒, 0-5000)", fallback: "800", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_WIKI_MODE", label: "Minecraft Wiki 查询模式", fallback: "auto", kind: AiFieldKind::WikiMode },
    AiField { key: "MC_AI_WIKI_BASE_URL", label: "Minecraft Wiki 地址", fallback: DEFAULT_WIKI_BASE_URL, kind: AiFieldKind::Text },
    AiField { key: "MC_AI_WIKI_TIMEOUT_SECONDS", label: "Wiki 查询超时 (秒, 2-15)", fallback: "5", kind: AiFieldKind::Text },
    AiField { key: "MC_AI_ALLOWLIST", label: "玩家白名单（逗号分隔，空=全部允许）", fallback: "", kind: AiFieldKind::Clearable },
    AiField { key: "MC_AI_BLOCKLIST", label: "玩家黑名单（逗号分隔）", fallback: "", kind: AiFieldKind::Clearable },
    AiField { key: "MC_AI_WHISPER_REGEX", label: "自定义私信匹配正则（可选）", fallback: "", kind: AiFieldKind::Clearable },
];

struct SecretDraft {
    configured: bool,
    masked: String,
    action: Option<&'static str>,
    value: String,
}

fn build_ai_admin_payload(
    action: &str,
    draft: &HashMap<String, String>,
    secret: &SecretDraft,
    extra: Value,
) -> Value {
    let mut payload = json!({
        "action": action,
        "apiUrl": draft.get("MC_AI_API_URL").map(String::as_str).unwrap_or(""),
        "protocol": draft.get("MC_AI_PROTOCOL").filter(|s| !s.is_empty()).map(String::as_str).unwrap_or("auto"),
        "model": draft.get("MC_AI_MODEL").filter(|s| !s.is_empty()).map(String::as_str).unwrap_or("gpt-4o-mini"),
        "reasoningEffort": draft.get("MC_AI_REASONING_EFFORT").map(String::as_str).unwrap_or(""),
        "serviceTier": draft.get("MC_AI_SERVICE_TIER").map(String::as_str).unwrap_or(""),
        "timeoutSeconds": draft.get("MC_AI_TIMEOUT_SECONDS").and_then(|s| s.parse::<u64>().ok()).unwrap_or(45)
    });
    if let Value::Object(map) = extra {
        for (k, v) in map {
            payload[k] = v;
        }
    }
    if secret.action == Some("set") {
        payload["aiApiKeyAction"] = json!("set");
        payload["aiApiKey"] = json!(secret.value);
    } else if secret.action == Some("clear") {
        payload["aiApiKeyAction"] = json!("clear");
    }
    payload
}

fn pick_protocol(current: &str) -> Result<String> {
    println!(
        "\n{}（当前：{}）",
        paint("1;36", "选择 API 协议类型"),
        ai_protocol_label(current)
    );
    for (idx, p) in AI_PROTOCOLS.iter().enumerate() {
        println!("  {}. {}", idx + 1, ai_protocol_label(p));
    }
    let Some(ans) = prompt_line("协议编号（回车保留）：")? else {
        return Ok(current.to_string());
    };
    if ans.is_empty() {
        return Ok(current.to_string());
    }
    if let Ok(idx) = ans.parse::<usize>() {
        if idx >= 1 && idx <= AI_PROTOCOLS.len() {
            return Ok(AI_PROTOCOLS[idx - 1].to_string());
        }
    }
    let lower = ans.to_ascii_lowercase();
    if AI_PROTOCOLS.contains(&lower.as_str()) {
        return Ok(lower);
    }
    println!("无效编号，保持原值。");
    Ok(current.to_string())
}

fn pick_effort(current: &str) -> Result<String> {
    const OPTS: &[(&str, &str)] = &[
        ("", "自动 / 不传（默认）"),
        ("none", "none（关闭思考）"),
        ("minimal", "minimal（极低）"),
        ("low", "low（低）"),
        ("medium", "medium（中）"),
        ("high", "high（高）"),
        ("xhigh", "xhigh（极高）"),
    ];
    println!(
        "\n{}（当前：{}）",
        paint("1;36", "设置思考强度"),
        if current.is_empty() { "自动/不传" } else { current }
    );
    for (idx, (_, label)) in OPTS.iter().enumerate() {
        println!("  {}. {}", idx + 1, label);
    }
    let Some(ans) = prompt_line("思考强度编号（回车保留）：")? else {
        return Ok(current.to_string());
    };
    if ans.is_empty() {
        return Ok(current.to_string());
    }
    if let Ok(idx) = ans.parse::<usize>() {
        if idx >= 1 && idx <= OPTS.len() {
            return Ok(OPTS[idx - 1].0.to_string());
        }
    }
    let lower = ans.to_ascii_lowercase();
    if lower == "auto" || lower == "clear" {
        return Ok(String::new());
    }
    if OPTS.iter().any(|(v, _)| *v == lower) {
        return Ok(lower);
    }
    println!("无效选项，保持原值。");
    Ok(current.to_string())
}

fn pick_service_tier(current: &str) -> Result<String> {
    const OPTS: &[(&str, &str)] = &[
        ("", "自动 / 不传（默认）"),
        ("default", "default（正常）"),
        ("flex", "flex（低价慢速）"),
        ("priority", "priority（fast / 优先高速）"),
        ("__custom__", "自定义值（如 ultra_fast / fast / scale）"),
    ];
    println!(
        "\n{}（当前：{}）",
        paint("1;36", "设置 OpenAI 速度档位 (service_tier)"),
        if current.is_empty() { "自动/不传" } else { current }
    );
    for (idx, (_, label)) in OPTS.iter().enumerate() {
        println!("  {}. {}", idx + 1, label);
    }
    let Some(ans) = prompt_line("速度档位编号（回车保留）：")? else {
        return Ok(current.to_string());
    };
    if ans.is_empty() {
        return Ok(current.to_string());
    }
    if let Ok(idx) = ans.parse::<usize>() {
        if idx >= 1 && idx <= OPTS.len() {
            let val = OPTS[idx - 1].0;
            if val == "__custom__" {
                if let Some(custom) = prompt_line("请输入自定义 service_tier 值（回车取消）：")? {
                    if !custom.is_empty() {
                        return Ok(custom);
                    }
                }
                return Ok(current.to_string());
            }
            return Ok(val.to_string());
        }
    }
    if ans.eq_ignore_ascii_case("auto") || ans.eq_ignore_ascii_case("clear") {
        return Ok(String::new());
    }
    Ok(ans)
}

fn pick_wiki_mode(current: &str) -> Result<String> {
    println!(
        "\n{}（当前：{}）",
        paint("1;36", "选择 Minecraft Wiki 查询模式"),
        wiki_mode_label(current)
    );
    for (idx, m) in MC_WIKI_MODES.iter().enumerate() {
        println!("  {}. {}", idx + 1, wiki_mode_label(m));
    }
    let Some(ans) = prompt_line("模式编号（回车保留）：")? else {
        return Ok(current.to_string());
    };
    if ans.is_empty() {
        return Ok(current.to_string());
    }
    if let Ok(idx) = ans.parse::<usize>() {
        if idx >= 1 && idx <= MC_WIKI_MODES.len() {
            return Ok(MC_WIKI_MODES[idx - 1].to_string());
        }
    }
    let lower = ans.to_ascii_lowercase();
    if MC_WIKI_MODES.contains(&lower.as_str()) {
        return Ok(lower);
    }
    println!("无效编号，保持原值。");
    Ok(current.to_string())
}

fn pick_model_from_list(models: &[String], current: &str) -> Result<String> {
    if models.is_empty() {
        let cur = if current.is_empty() { "gpt-4o-mini" } else { current };
        if let Some(manual) = prompt_line(&format!("未获取到模型列表，请手动输入模型名 [{}]：", cur))? {
            if !manual.is_empty() {
                return Ok(manual);
            }
        }
        return Ok(cur.to_string());
    }

    let mut filtered: Vec<String> = models.to_vec();
    let mut page = 0usize;
    let page_size = 20usize;

    loop {
        let total_pages = (filtered.len() + page_size - 1).max(1) / page_size;
        if page >= total_pages {
            page = total_pages - 1;
        }
        let start = page * page_size;
        let end = (start + page_size).min(filtered.len());
        println!(
            "\n{}（共 {} 个，第 {}/{} 页，当前：{}）",
            paint("1;36", "选择模型"),
            filtered.len(),
            page + 1,
            total_pages,
            if current.is_empty() { "-" } else { current }
        );
        for (i, m) in filtered[start..end].iter().enumerate() {
            let mark = if m == current {
                paint("32", " [当前]")
            } else {
                String::new()
            };
            println!("  {:>3}. {}{}", start + i + 1, m, mark);
        }
        println!(
            "  {}",
            paint("90", "[输入编号选择 | /关键词 筛选 | n 下一页 | p 上一页 | m 手动输入 | 回车保留当前]")
        );

        let Some(ans) = prompt_line("模型> ")? else {
            return Ok(current.to_string());
        };
        if ans.is_empty() {
            return Ok(current.to_string());
        }
        if ans.eq_ignore_ascii_case("n") && page + 1 < total_pages {
            page += 1;
            continue;
        }
        if ans.eq_ignore_ascii_case("p") && page > 0 {
            page -= 1;
            continue;
        }
        if ans.eq_ignore_ascii_case("m") {
            let cur = if current.is_empty() { "gpt-4o-mini" } else { current };
            if let Some(manual) = prompt_line(&format!("手动输入模型名称 [{}]：", cur))? {
                if !manual.is_empty() {
                    return Ok(manual);
                }
            }
            return Ok(current.to_string());
        }
        if let Some(kw) = ans.strip_prefix('/') {
            let kw_l = kw.trim().to_ascii_lowercase();
            filtered = if kw_l.is_empty() {
                models.to_vec()
            } else {
                models
                    .iter()
                    .filter(|m| m.to_ascii_lowercase().contains(&kw_l))
                    .cloned()
                    .collect()
            };
            page = 0;
            if filtered.is_empty() {
                println!("没有匹配的模型，已恢复完整列表。");
                filtered = models.to_vec();
            }
            continue;
        }
        if let Ok(num) = ans.parse::<usize>() {
            if num >= 1 && num <= filtered.len() {
                return Ok(filtered[num - 1].clone());
            }
        }
        return Ok(ans);
    }
}

fn run_ai_live_test(
    draft: &mut HashMap<String, String>,
    secret: &SecretDraft,
    allow_retry: bool,
    long: bool,
) -> Result<Option<Value>> {
    if draft.get("MC_AI_API_URL").map(|s| s.is_empty()).unwrap_or(true) {
        println!("{}", paint("33", "请先配置 API 地址后再测试。"));
        return Ok(None);
    }
    loop {
        let model = draft
            .get("MC_AI_MODEL")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or("gpt-4o-mini");
        let proto = draft
            .get("MC_AI_PROTOCOL")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or("auto");
        println!(
            "\n正在测试连通性与输出速度（模型：{}，协议：{}）...",
            model, proto
        );
        let payload = build_ai_admin_payload("ai_test", draft, secret, if long { json!({"prompt":"请用约120个汉字分三句话介绍 Minecraft 红石电路。"}) } else { json!({}) });
        match config_admin_request(&payload) {
            Ok(res) => {
                let r = res.get("result").cloned().unwrap_or(Value::Null);
                let p_str = r.get("protocol").and_then(Value::as_str).unwrap_or("");
                let fallback = r.get("fallbackUsed").and_then(Value::as_str);
                let reply = r.get("reply").and_then(Value::as_str).unwrap_or("");
                let endpoint = r.get("endpoint").and_then(Value::as_str).unwrap_or("");
                println!("  响应头 {} ms | 首个 SSE 数据块 {} ms | 文本事件 {} | 输入 Token {}",
                    r["headersMs"], r["firstDataMs"].as_u64().map(|v|v.to_string()).unwrap_or_else(||"-".into()),
                    r["textEvents"], r["inputTokens"].as_u64().map(|v|v.to_string()).unwrap_or_else(||"-".into()));
                let ttft = r.get("ttftMs").and_then(Value::as_u64).unwrap_or(0);
                let total_ms = r.get("totalMs").and_then(Value::as_u64).unwrap_or(0);
                let streamed = r.get("streamed").and_then(Value::as_bool).unwrap_or(false);
                let chars = r.get("outputChars").and_then(Value::as_u64).unwrap_or(0);
                let tps = r.get("tokensPerSec").and_then(Value::as_f64).unwrap_or(0.0);
                let cps = r.get("charsPerSec").and_then(Value::as_f64).unwrap_or(0.0);
                let tok_label = match r.get("outputTokens").and_then(Value::as_u64) {
                    Some(t) => format!("{} tok ({:.1} tok/s)", t, tps),
                    None => format!(
                        "约 {} tok ({:.1} tok/s 估算)",
                        ((chars as f64) * 0.7).round() as u64,
                        tps
                    ),
                };
                println!("{}", paint("1;32", "✓ 测试通过"));
                println!(
                    "  命中协议：{}{}",
                    ai_protocol_label(p_str),
                    if fallback.is_some() {
                        paint("33", "（Responses 不可用，已自动回退 Chat）")
                    } else {
                        String::new()
                    }
                );
                println!("  请求地址：{}", endpoint);
                println!("  回答预览：{}", paint("36", reply));
                println!(
                    "  首字时间 (TTFT)：{} ms{}",
                    ttft,
                    if streamed { "" } else { "（非流式响应）" }
                );
                println!("  整体耗时：{:.2} s", (total_ms as f64) / 1000.0);
                println!(
                    "  输出速度：{} | {:.1} 字/s（共 {} 字）",
                    tok_label, cps, chars
                );
                return Ok(Some(r));
            }
            Err(e) => {
                println!("{}", paint("31", &format!("✗ 测试失败：{}", e)));
                let has_params = !draft
                    .get("MC_AI_REASONING_EFFORT")
                    .map(String::is_empty)
                    .unwrap_or(true)
                    || !draft
                        .get("MC_AI_SERVICE_TIER")
                        .map(String::is_empty)
                        .unwrap_or(true);
                if allow_retry && has_params {
                    if let Some(ans) = prompt_line(
                        "可能是该模型或中转站不支持当前思考强度/速度档位，是否清除这两个参数并立即重测？[Y/n]：",
                    )? {
                        if ans.is_empty()
                            || ans.eq_ignore_ascii_case("y")
                            || ans.eq_ignore_ascii_case("yes")
                        {
                            draft.insert("MC_AI_REASONING_EFFORT".into(), String::new());
                            draft.insert("MC_AI_SERVICE_TIER".into(), String::new());
                            continue;
                        }
                    }
                }
                return Ok(None);
            }
        }
    }
}

fn run_ai_wizard(draft: &mut HashMap<String, String>, secret: &mut SecretDraft) -> Result<()> {
    println!("\n{}", paint("1;36", "=== AI 对话一键配置向导 ==="));
    println!("{}", paint("90", "按 Ctrl+C 可随时取消向导；回车通常保留当前值。"));

    let key_hint = if secret.action == Some("set") {
        format!("已修改 ({})", mask_secret(&secret.value))
    } else if secret.configured {
        format!(
            "已配置 ({})",
            if secret.masked.is_empty() { "***" } else { &secret.masked }
        )
    } else {
        "未配置".to_string()
    };

    if let Some(new_key) = prompt_secret(&format!("\n[1/7] 输入 API Key（当前：{}，回车保留）：", key_hint))? {
        if new_key == "CLEAR" {
            secret.action = Some("clear");
            secret.value.clear();
            secret.configured = false;
        } else if !new_key.is_empty() {
            secret.action = Some("set");
            secret.value = new_key;
            secret.configured = true;
        }
    }

    let cur_url = draft.get("MC_AI_API_URL").map(String::as_str).unwrap_or("");
    if let Some(raw_url) = prompt_line(&format!(
        "[2/7] 输入 API 地址（支持纯域名、/v1、或完整后缀）[当前：{}]：",
        if cur_url.is_empty() { "-" } else { cur_url }
    ))? {
        if !raw_url.is_empty() {
            draft.insert("MC_AI_API_URL".into(), normalize_url_input(&raw_url));
        }
    }
    let api_url = draft.get("MC_AI_API_URL").cloned().unwrap_or_default();
    if api_url.is_empty() {
        println!("{}", paint("33", "未填写 API 地址，已退出向导。"));
        return Ok(());
    }

    let info = analyze_ai_url(&api_url);
    let kind_desc = match info.kind {
        "full" => "完整接口端点",
        "v1_base" => "/v1 前缀地址",
        "gemini_base" => "Gemini 接口前缀",
        _ => "域名或基础前缀",
    };
    println!("\n已识别地址形式：{}（{}）", paint("36", kind_desc), api_url);
    println!("正在使用 API Key 自动探测协议并拉取模型列表（优先 OpenAI Responses）...");

    let mut detected_models: Vec<String> = Vec::new();
    let probe_payload = build_ai_admin_payload("ai_probe", draft, secret, json!({ "protocol": "auto" }));
    match config_admin_request(&probe_payload) {
        Ok(res) => {
            let probe = res.get("probe").cloned().unwrap_or(Value::Null);
            if probe.get("ok").and_then(Value::as_bool) == Some(true) {
                detected_models = probe
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
                let p = probe
                    .get("protocol")
                    .and_then(Value::as_str)
                    .unwrap_or("openai_responses");
                let set_proto = if p == "openai_responses" && info.kind != "full" {
                    "auto"
                } else {
                    p
                };
                draft.insert("MC_AI_PROTOCOL".into(), set_proto.to_string());
                println!(
                    "{}（发现 {} 个模型）",
                    paint("32", &format!("✓ 探测成功：{}", ai_protocol_label(p))),
                    detected_models.len()
                );
            } else {
                println!(
                    "{}",
                    paint("33", "未能自动拉取模型列表（部分中转站禁用 /models，不影响后续手动填模型）。")
                );
                let preset = info.detected_protocol.unwrap_or("auto");
                draft.insert("MC_AI_PROTOCOL".into(), preset.to_string());
                println!("已设协议策略：{}", ai_protocol_label(preset));
            }
        }
        Err(e) => {
            println!("{}", paint("33", &format!("自动探测异常：{}", e)));
        }
    }

    let cur_proto = draft
        .get("MC_AI_PROTOCOL")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "auto".into());
    if let Some(ans) = prompt_line(&format!(
        "当前协议：{}，是否手动切换协议？[y/N]：",
        ai_protocol_label(&cur_proto)
    ))? {
        if ans.eq_ignore_ascii_case("y") || ans.eq_ignore_ascii_case("yes") {
            let picked = pick_protocol(&cur_proto)?;
            draft.insert("MC_AI_PROTOCOL".into(), picked);
        }
    }

    println!("\n[3/7] 选择模型");
    let cur_model = draft
        .get("MC_AI_MODEL")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "gpt-4o-mini".into());
    let chosen_model = pick_model_from_list(&detected_models, &cur_model)?;
    println!("已选模型：{}", paint("36", &chosen_model));
    draft.insert("MC_AI_MODEL".into(), chosen_model);

    println!("\n[4/7] 思考强度与速度设置");
    let cur_eff = draft
        .get("MC_AI_REASONING_EFFORT")
        .cloned()
        .unwrap_or_default();
    let eff = pick_effort(&cur_eff)?;
    draft.insert("MC_AI_REASONING_EFFORT".into(), eff);

    let proto_now = draft
        .get("MC_AI_PROTOCOL")
        .map(String::as_str)
        .unwrap_or("auto");
    if matches!(proto_now, "auto" | "openai_responses" | "openai_chat") {
        let cur_tier = draft.get("MC_AI_SERVICE_TIER").cloned().unwrap_or_default();
        let tier = pick_service_tier(&cur_tier)?;
        draft.insert("MC_AI_SERVICE_TIER".into(), tier);
    } else {
        draft.insert("MC_AI_SERVICE_TIER".into(), String::new());
    }

    println!("\n[5/7] 实时连通性与速度测试");
    if let Some(test_res) = run_ai_live_test(draft, secret, true, false)? {
        if test_res.get("fallbackUsed").and_then(Value::as_str) == Some("openai_chat")
            && draft.get("MC_AI_PROTOCOL").map(String::as_str) == Some("auto")
        {
            if let Some(lock) = prompt_line(
                "该地址仅支持 Chat Completions，是否直接固定为 OpenAI Chat 以避免每次回退？[Y/n]：",
            )? {
                if lock.is_empty() || lock.eq_ignore_ascii_case("y") || lock.eq_ignore_ascii_case("yes") {
                    draft.insert("MC_AI_PROTOCOL".into(), "openai_chat".into());
                }
            }
        }
    }

    println!("\n{}（回车保留括号内默认值）", paint("1;36", "[6/7] 速率与防刷限制"));
    for (label, key, fb) in [
        ("单人冷却时间（秒，0-300）", "MC_AI_COOLDOWN_SECONDS", "5"),
        ("全局每分钟上限 RPM（0=不限）", "MC_AI_MAX_RPM", "20"),
        ("全局每小时上限 RPH（0=不限）", "MC_AI_MAX_RPH", "200"),
        ("最大并发请求数（1-20）", "MC_AI_MAX_CONCURRENT", "3"),
        ("单次请求超时（秒，3-180）", "MC_AI_TIMEOUT_SECONDS", "45"),
    ] {
        let cur = draft
            .get(key)
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(fb);
        if let Some(ans) = prompt_line(&format!("  {} [{}]：", label, cur))? {
            if !ans.is_empty() {
                draft.insert(key.to_string(), ans);
            }
        }
    }

    println!("\n{}", paint("1;36", "[7/7] 上下文记忆与开关"));
    let cur_ctx = draft
        .get("MC_AI_CONTEXT_ENABLED")
        .map(String::as_str)
        .unwrap_or("true")
        == "true";
    if let Some(ans) = prompt_line(&format!(
        "  是否开启多轮上下文记忆？[{}]：",
        if cur_ctx { "Y/n" } else { "y/N" }
    ))? {
        if !ans.is_empty() {
            let on = matches!(
                ans.to_ascii_lowercase().as_str(),
                "y" | "yes" | "1" | "true" | "on"
            );
            draft.insert(
                "MC_AI_CONTEXT_ENABLED".into(),
                if on { "true" } else { "false" }.into(),
            );
        }
    }
    if draft.get("MC_AI_CONTEXT_ENABLED").map(String::as_str) != Some("false") {
        for (label, key, fb) in [
            ("上下文保留轮数上限（1-50）", "MC_AI_MAX_HISTORY", "6"),
            ("上下文空闲过期时间（分钟，1-1440）", "MC_AI_HISTORY_TTL_MINUTES", "30"),
        ] {
            let cur = draft
                .get(key)
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .unwrap_or(fb);
            if let Some(ans) = prompt_line(&format!("  {} [{}]：", label, cur))? {
                if !ans.is_empty() {
                    draft.insert(key.to_string(), ans);
                }
            }
        }
    }

    if let Some(en) = prompt_line("  是否启用 AI 私信自动回复？[Y/n]：")? {
        if en.is_empty()
            || matches!(
                en.to_ascii_lowercase().as_str(),
                "y" | "yes" | "1" | "true" | "on"
            )
        {
            draft.insert("MC_AI_ENABLED".into(), "true".into());
        }
    }

    println!(
        "{}",
        paint("32", "\n向导已完成！请核对下方配置后输入 s 保存并重启服务。")
    );
    Ok(())
}

fn run_ai_tool_test_interactive(
    draft: &mut HashMap<String, String>,
    secret: &SecretDraft,
) -> Result<()> {
    if draft.get("MC_AI_API_URL").map(|s| s.is_empty()).unwrap_or(true) {
        println!("{}", paint("33", "请先配置 API 地址后再进行工具调用自测。"));
        return Ok(());
    }
    let default_prompt = "下半砖铺一层地毯能避免小黑瞬移上面吗？";
    let Some(custom) = prompt_line(&format!("输入测试问题（回车使用默认 \"{}\"）：", default_prompt))?
    else {
        return Ok(());
    };
    let prompt = if custom.is_empty() {
        default_prompt.to_string()
    } else {
        custom
    };
    let model = draft
        .get("MC_AI_MODEL")
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or("gpt-4o-mini");
    let proto = draft
        .get("MC_AI_PROTOCOL")
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or("auto");
    println!(
        "\n正在测试工具调用 (Tool Calling + zh.minecraft.wiki)，模型：{}，协议：{}...",
        model, proto
    );

    let payload = build_ai_admin_payload(
        "ai_tool_test",
        draft,
        secret,
        json!({
            "prompt": prompt,
            "wikiBaseUrl": draft.get("MC_AI_WIKI_BASE_URL").filter(|s| !s.is_empty()).map(String::as_str).unwrap_or(DEFAULT_WIKI_BASE_URL),
            "wikiTimeoutSeconds": draft.get("MC_AI_WIKI_TIMEOUT_SECONDS").and_then(|s| s.parse::<u64>().ok()).unwrap_or(5)
        }),
    );

    match config_admin_request(&payload) {
        Ok(res) => {
            let report = res.get("toolTest").cloned().unwrap_or(Value::Null);
            let Some(results) = report.get("results").and_then(Value::as_array) else {
                println!("{}", paint("33", "未返回有效自测结果。"));
                return Ok(());
            };
            println!(
                "\n{}（测试问题：{}）",
                paint("1;36", "工具调用自测结果"),
                report.get("prompt").and_then(Value::as_str).unwrap_or("")
            );
            for item in results {
                let p = item.get("protocol").and_then(Value::as_str).unwrap_or("");
                let st = item.get("status").and_then(Value::as_str).unwrap_or("");
                let ms = item.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
                let badge = match st {
                    "supported" => paint("1;32", "✓ 支持工具调用"),
                    "silent_ignore" => paint("33", "⚠ 静默忽略 tools（返回 200 但未调用工具）"),
                    "unsupported" => paint("31", "✗ 接口不支持 tools"),
                    _ => paint("31", "✗ 请求出错"),
                };
                println!(
                    "  • {}：{}（{:.2} s）",
                    ai_protocol_label(p),
                    badge,
                    (ms as f64) / 1000.0
                );
                if let Some(ep) = item.get("endpoint").and_then(Value::as_str) {
                    println!("    地址：{}", paint("90", ep));
                }
                if let Some(calls) = item.get("toolCalls").and_then(Value::as_array) {
                    if !calls.is_empty() {
                        let summary: Vec<String> = calls
                            .iter()
                            .map(|c| {
                                let name = c.get("name").and_then(Value::as_str).unwrap_or("");
                                let q = c.get("query").and_then(Value::as_str).unwrap_or("");
                                let titles: Vec<&str> = c
                                    .get("titles")
                                    .and_then(Value::as_array)
                                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                                    .unwrap_or_default();
                                let t_str = if titles.is_empty() {
                                    "无命中".to_string()
                                } else {
                                    titles.join(", ")
                                };
                                format!("{}(\"{}\") -> [{}]", name, q, t_str)
                            })
                            .collect();
                        println!("    工具调用：{}", paint("36", &summary.join("；")));
                    }
                }
                if let Some(reply) = item.get("reply").and_then(Value::as_str) {
                    if !reply.is_empty() {
                        let preview: String = reply.chars().take(140).collect();
                        println!("    回答预览：{}", preview);
                    }
                }
                if let Some(err) = item.get("error").and_then(Value::as_str) {
                    println!("    错误信息：{}", paint("31", err));
                }
            }
            if let Some(rec) = report.get("recommendation").and_then(Value::as_str) {
                println!("\n  {}{}", paint("1;33", "建议："), rec);
            }
            let rec_proto = report.get("recommendedProtocol").and_then(Value::as_str);
            if rec_proto == Some("openai_chat")
                && draft.get("MC_AI_PROTOCOL").map(String::as_str) != Some("openai_chat")
            {
                if let Some(ans) = prompt_line(
                    "是否将协议固定为 OpenAI Chat Completions (/v1/chat/completions)？[Y/n]：",
                )? {
                    if ans.is_empty() || ans.eq_ignore_ascii_case("y") || ans.eq_ignore_ascii_case("yes") {
                        draft.insert("MC_AI_PROTOCOL".into(), "openai_chat".into());
                        println!("{}", paint("32", "已切换协议为 openai_chat（请按 s 保存并重启服务生效）。"));
                    }
                }
            } else if rec_proto.is_none()
                && draft.get("MC_AI_WIKI_MODE").map(String::as_str) != Some("pre_search")
            {
                if let Some(ans) = prompt_line(
                    "当前中转站未响应工具调用，是否直接切换 Wiki 模式为 pre_search（智能前置检索）？[Y/n]：",
                )? {
                    if ans.is_empty() || ans.eq_ignore_ascii_case("y") || ans.eq_ignore_ascii_case("yes") {
                        draft.insert("MC_AI_WIKI_MODE".into(), "pre_search".into());
                        println!("{}", paint("32", "已切换 Wiki 模式为 pre_search（请按 s 保存并重启服务生效）。"));
                    }
                }
            }
        }
        Err(e) => {
            println!("{}", paint("31", &format!("✗ 工具调用自测失败：{}", e)));
        }
    }
    Ok(())
}

async fn test_wiki_lookup_interactive(draft: &HashMap<String, String>) -> Result<()> {
    let default_kw = "信标";
    let Some(q) = prompt_line(&format!(
        "输入要查询的 Minecraft Wiki 关键词（回车测试 \"{}\"）：",
        default_kw
    ))?
    else {
        return Ok(());
    };
    let keyword = if q.is_empty() { default_kw } else { q.as_str() };
    let base_url = normalize_wiki_base_url(
        draft
            .get("MC_AI_WIKI_BASE_URL")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(DEFAULT_WIKI_BASE_URL),
    );
    let timeout_ms = draft
        .get("MC_AI_WIKI_TIMEOUT_SECONDS")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(5)
        .clamp(2, 15)
        * 1000;
    println!("正在查询 {}：{}...", base_url, keyword);
    let started = std::time::Instant::now();
    let before = crate::wiki::cache_counts();
    let res = search_minecraft_wiki(
        keyword,
        WikiSearchOptions {
            base_url: &base_url,
            timeout_ms,
            ..Default::default()
        },
        |_, _| {},
    )
    .await;
    let elapsed = started.elapsed().as_millis();
    let after = crate::wiki::cache_counts();
    println!("  Wiki 源缓存命中 {} 次，网络请求 {} 次", after.0-before.0, after.1-before.1);
    if res.pages.is_empty() {
        println!(
            "{}（{} ms）",
            paint("33", &format!("未找到与 \"{}\" 相关的 Wiki 词条", res.query)),
            elapsed
        );
        return Ok(());
    }
    println!(
        "{}（{} ms{}）",
        paint("1;32", &format!("✓ 命中 {} 个词条", res.pages.len())),
        elapsed,
        if res.cached { "，来自缓存" } else { "" }
    );
    for (i, p) in res.pages.iter().enumerate() {
        let raw = if !p.extract.is_empty() {
            &p.extract
        } else {
            &p.snippet
        };
        let preview: String = raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
        println!("  {}. {}  {}", i + 1, paint("36", &p.title), paint("90", &p.url));
        if !preview.is_empty() {
            println!("     {}", preview);
        }
    }
    Ok(())
}

fn test_whisper_match_interactive(draft: &HashMap<String, String>) -> Result<()> {
    let default_line = "[JamesHardener -> 我] 你好";
    let Some(line) = prompt_line(&format!(
        "输入一条游戏聊天记录测试私信识别（回车使用示例 \"{}\"）：",
        default_line
    ))?
    else {
        return Ok(());
    };
    let text = if line.is_empty() { default_line } else { line.as_str() };
    let bot_name = draft.get("MC_USERNAME").map(String::as_str).unwrap_or("");
    let custom_re = draft
        .get("MC_AI_WHISPER_REGEX")
        .filter(|s| !s.is_empty())
        .map(|pat| Regex::new(&format!("(?i){}", pat)))
        .transpose()?;
    match parse_incoming_whisper(text, None, bot_name, custom_re.as_ref()) {
        Some(w) => {
            println!(
                "{} 发送者={}，内容={}",
                paint("32", "✓ 识别为私信！"),
                paint("36", &w.sender),
                paint("36", &w.content)
            );
            let cmd = draft
                .get("MC_AI_REPLY_COMMAND")
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .unwrap_or("/m");
            println!("  将回复指令：{} {} <AI回复内容>", cmd, w.sender);
        }
        None => {
            println!(
                "{}（若为插件特殊格式，可配置项 26 自定义私信匹配正则）。",
                paint("33", "✗ 未命中私信规则")
            );
        }
    }
    Ok(())
}

async fn ai_menu() -> Result<()> {
    let current = config_admin_request(&json!({ "action": "get" }))?;
    let original = extract_values_map(&current);
    let mut draft = original.clone();
    let mut secret = SecretDraft {
        configured: current
            .get("aiApiKeyConfigured")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        masked: current
            .get("aiApiKeyMasked")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action: None,
        value: String::new(),
    };
    let mut cached_models: Vec<String> = Vec::new();

    loop {
        let is_modified = |f: &AiField| -> bool {
            if matches!(f.kind, AiFieldKind::Secret) {
                secret.action.is_some()
            } else {
                draft.get(f.key).map(String::as_str).unwrap_or("")
                    != original.get(f.key).map(String::as_str).unwrap_or("")
            }
        };

        let dirty_count = AI_CONFIG_FIELDS.iter().filter(|f| is_modified(f)).count();
        let enabled = draft.get("MC_AI_ENABLED").map(String::as_str) == Some("true");
        let ctx_on = draft.get("MC_AI_CONTEXT_ENABLED").map(String::as_str) != Some("false");

        println!(
            "\n{}  状态: {}{}",
            paint("1;36", "AI 私信对话设置"),
            if enabled {
                paint("32", "已开启")
            } else {
                paint("90", "未开启")
            },
            if dirty_count > 0 {
                paint("33", &format!("（有 {} 项未保存修改）", dirty_count))
            } else {
                String::new()
            }
        );

        for (idx, field) in AI_CONFIG_FIELDS.iter().enumerate() {
            let modified = is_modified(field);
            let mut shown = match field.kind {
                AiFieldKind::Secret => match secret.action {
                    Some("set") => format!("已修改 ({}，待保存)", mask_secret(&secret.value)),
                    Some("clear") => "将清除（待保存）".to_string(),
                    _ => {
                        if secret.configured {
                            format!(
                                "已配置 ({})",
                                if secret.masked.is_empty() { "***" } else { &secret.masked }
                            )
                        } else {
                            "未配置".to_string()
                        }
                    }
                },
                AiFieldKind::Bool => {
                    let v = draft
                        .get(field.key)
                        .filter(|s| !s.is_empty())
                        .map(String::as_str)
                        .unwrap_or(field.fallback)
                        == "true";
                    if v { "开启 (true)" } else { "关闭 (false)" }.to_string()
                }
                AiFieldKind::Protocol => {
                    let v = draft
                        .get(field.key)
                        .filter(|s| !s.is_empty())
                        .map(String::as_str)
                        .unwrap_or("auto");
                    ai_protocol_label(v).to_string()
                }
                AiFieldKind::Effort | AiFieldKind::Tier => {
                    let v = draft.get(field.key).map(String::as_str).unwrap_or("");
                    if v.is_empty() { "自动（不传）" } else { v }.to_string()
                }
                AiFieldKind::WikiMode => {
                    let v = draft
                        .get(field.key)
                        .filter(|s| !s.is_empty())
                        .map(String::as_str)
                        .unwrap_or("auto");
                    wiki_mode_label(v).to_string()
                }
                _ => {
                    let raw = draft.get(field.key).map(String::as_str).unwrap_or("");
                    if !raw.is_empty() {
                        raw.to_string()
                    } else if !field.fallback.is_empty() {
                        field.fallback.to_string()
                    } else {
                        "-".to_string()
                    }
                }
            };
            if (field.key == "MC_AI_MAX_HISTORY" || field.key == "MC_AI_HISTORY_TTL_MINUTES")
                && !ctx_on
            {
                shown = format!("{} (上下文已关)", shown);
            }
            let idx_text = if modified {
                format!("{:>3}", format!("*{}", idx + 1))
            } else {
                format!("{:>3}", idx + 1)
            };
            let line = format!(" {}. {}：{}", idx_text, field.label, shown);
            println!("{}", if modified { paint("1;33", &line) } else { line });
        }

        println!(
            "  {}",
            paint("90", "[w 一键配置向导 | m 拉取并选模型 | t 流式测速 | tt 长文测速 | f 工具自测 | k 测试Wiki | p 测试私信 | c 清空上下文]")
        );
        println!("  {}", paint("90", "[编号单项修改 | s 保存并重启 | 0 返回主菜单]"));

        let Some(input) = prompt_line("AI> ")? else {
            return Ok(());
        };
        if input == "0" || input.eq_ignore_ascii_case("q") {
            if dirty_count > 0 {
                println!("已放弃未保存的 AI 配置修改。");
            }
            return Ok(());
        }

        let lower = input.to_ascii_lowercase();
        match lower.as_str() {
            "w" => {
                if let Err(e) = run_ai_wizard(&mut draft, &mut secret) {
                    eprintln!("[mcbot] {}", e);
                }
            }
            mode @ ("t" | "tt") => {
                if let Err(e) = run_ai_live_test(&mut draft, &secret, true, mode == "tt") {
                    eprintln!("[mcbot] {}", e);
                }
            }
            "f" => {
                if let Err(e) = run_ai_tool_test_interactive(&mut draft, &secret) {
                    eprintln!("[mcbot] {}", e);
                }
            }
            "m" => {
                if draft.get("MC_AI_API_URL").map(|s| s.is_empty()).unwrap_or(true) {
                    println!("{}", paint("33", "请先配置 API 地址（项 3）或运行向导 w。"));
                    continue;
                }
                println!("正在探测协议并拉取模型列表...");
                let payload = build_ai_admin_payload("ai_probe", &draft, &secret, json!({}));
                match config_admin_request(&payload) {
                    Ok(res) => {
                        let probe = res.get("probe").cloned().unwrap_or(Value::Null);
                        cached_models = probe
                            .get("models")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                            .unwrap_or_default();
                        if probe.get("ok").and_then(Value::as_bool) == Some(true) {
                            let p = probe.get("protocol").and_then(Value::as_str).unwrap_or("");
                            println!(
                                "{}（{}）",
                                paint("32", &format!("✓ 拉取成功，共 {} 个模型", cached_models.len())),
                                ai_protocol_label(p)
                            );
                        } else {
                            println!("{}", paint("33", "未能自动拉取模型列表，将进入手动输入。"));
                        }
                        let cur = draft
                            .get("MC_AI_MODEL")
                            .filter(|s| !s.is_empty())
                            .cloned()
                            .unwrap_or_else(|| "gpt-4o-mini".into());
                        let chosen = pick_model_from_list(&cached_models, &cur)?;
                        draft.insert("MC_AI_MODEL".into(), chosen);
                    }
                    Err(e) => eprintln!("[mcbot] {}", e),
                }
            }
            "k" => {
                if let Err(e) = test_wiki_lookup_interactive(&draft).await {
                    eprintln!("[mcbot] {}", e);
                }
            }
            "p" => {
                if let Err(e) = test_whisper_match_interactive(&draft) {
                    eprintln!("[mcbot] {}", e);
                }
            }
            "c" => match one_shot_control("clear_ai_history", "").await {
                Ok(res) => {
                    let cleared = res.get("cleared").and_then(Value::as_u64).unwrap_or(0);
                    println!(
                        "{}",
                        paint("32", &format!("已清空在线机器人的 AI 上下文缓存（共 {} 位玩家）。", cleared))
                    );
                }
                Err(e) => println!("{}", paint("33", &format!("清空失败（机器人可能未运行）：{}", e))),
            },
            "s" => {
                if dirty_count == 0 {
                    println!("未作修改。");
                    return Ok(());
                }
                let mut req = json!({ "action": "update", "values": draft });
                if let Some(act) = secret.action {
                    req["aiApiKeyAction"] = json!(act);
                    if act == "set" {
                        req["aiApiKey"] = json!(secret.value);
                    }
                }
                config_admin_request(&req)?;
                #[cfg(unix)]
                {
                    println!("AI 配置已保存，正在重启服务...");
                    if let Err(e) = run_systemctl("restart") {
                        eprintln!(
                            "[mcbot] 配置已保存，但服务重启失败：{}\n请执行 sudo systemctl restart {}",
                            e,
                            service_name()
                        );
                    } else {
                        println!("服务已重启。");
                    }
                }
                #[cfg(not(unix))]
                {
                    if is_windows_daemon_alive() {
                        println!("AI 配置已保存，正在重启后台进程...");
                        if let Err(e) = run_systemctl("restart") {
                            eprintln!("[mcbot] 配置已保存，但重启失败：{}", e);
                        } else {
                            println!("后台进程已重启。");
                        }
                    } else {
                        println!("{}", paint("32", "AI 配置已保存！可在主菜单选择 4. 启动服务 运行机器人。"));
                    }
                }
                return Ok(());
            }
            _ => {
                let Ok(num) = input.parse::<usize>() else {
                    println!("无效选项。");
                    continue;
                };
                if num < 1 || num > AI_CONFIG_FIELDS.len() {
                    println!("无效选项。");
                    continue;
                }
                let field = &AI_CONFIG_FIELDS[num - 1];
                match field.kind {
                    AiFieldKind::Secret => {
                        if let Some(val) = prompt_secret("新 AI API Key（回车保留，输入 CLEAR 清除）：")? {
                            if val == "CLEAR" {
                                secret.action = Some("clear");
                                secret.value.clear();
                                secret.configured = false;
                            } else if !val.is_empty() {
                                secret.action = Some("set");
                                secret.value = val;
                                secret.configured = true;
                            }
                        }
                    }
                    AiFieldKind::Bool => {
                        let cur = draft
                            .get(field.key)
                            .filter(|s| !s.is_empty())
                            .map(String::as_str)
                            .unwrap_or(field.fallback)
                            == "true";
                        if let Some(next) = prompt_line(&format!(
                            "{}（true/false，回车直接切换）[当前：{}]：",
                            field.label, cur
                        ))? {
                            let val = if next.is_empty() {
                                !cur
                            } else {
                                matches!(
                                    next.to_ascii_lowercase().as_str(),
                                    "true" | "1" | "yes" | "on"
                                )
                            };
                            draft.insert(
                                field.key.to_string(),
                                if val { "true" } else { "false" }.into(),
                            );
                        }
                    }
                    AiFieldKind::Protocol => {
                        let cur = draft
                            .get(field.key)
                            .filter(|s| !s.is_empty())
                            .cloned()
                            .unwrap_or_else(|| "auto".into());
                        draft.insert(field.key.to_string(), pick_protocol(&cur)?);
                    }
                    AiFieldKind::Effort => {
                        let cur = draft.get(field.key).cloned().unwrap_or_default();
                        draft.insert(field.key.to_string(), pick_effort(&cur)?);
                    }
                    AiFieldKind::Tier => {
                        let cur = draft.get(field.key).cloned().unwrap_or_default();
                        draft.insert(field.key.to_string(), pick_service_tier(&cur)?);
                    }
                    AiFieldKind::WikiMode => {
                        let cur = draft
                            .get(field.key)
                            .filter(|s| !s.is_empty())
                            .cloned()
                            .unwrap_or_else(|| "auto".into());
                        draft.insert(field.key.to_string(), pick_wiki_mode(&cur)?);
                    }
                    AiFieldKind::Model => {
                        let cur = draft
                            .get(field.key)
                            .filter(|s| !s.is_empty())
                            .cloned()
                            .unwrap_or_else(|| "gpt-4o-mini".into());
                        if !cached_models.is_empty() {
                            draft.insert(
                                field.key.to_string(),
                                pick_model_from_list(&cached_models, &cur)?,
                            );
                        } else if let Some(next) = prompt_line(&format!(
                            "{} [{}]（输入 m 可联网拉取列表）：",
                            field.label, cur
                        ))? {
                            if next.eq_ignore_ascii_case("m")
                                && !draft.get("MC_AI_API_URL").map(|s| s.is_empty()).unwrap_or(true)
                            {
                                println!("正在拉取模型列表...");
                                let payload = build_ai_admin_payload("ai_probe", &draft, &secret, json!({}));
                                if let Ok(res) = config_admin_request(&payload) {
                                    cached_models = res
                                        .get("probe")
                                        .and_then(|p| p.get("models"))
                                        .and_then(Value::as_array)
                                        .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                                        .unwrap_or_default();
                                }
                                draft.insert(
                                    field.key.to_string(),
                                    pick_model_from_list(&cached_models, &cur)?,
                                );
                            } else if !next.is_empty() {
                                draft.insert(field.key.to_string(), next);
                            }
                        }
                    }
                    AiFieldKind::Text | AiFieldKind::Clearable => {
                        let clearable = matches!(field.kind, AiFieldKind::Clearable);
                        let cur = draft
                            .get(field.key)
                            .filter(|s| !s.is_empty())
                            .map(String::as_str)
                            .unwrap_or(field.fallback);
                        let hint = if clearable { "（输入 CLEAR 清除）" } else { "" };
                        if let Some(next) = prompt_line(&format!(
                            "{}{} [{}]：",
                            field.label,
                            hint,
                            if cur.is_empty() { "-" } else { cur }
                        ))? {
                            if !next.is_empty() {
                                if clearable && next == "CLEAR" {
                                    draft.insert(field.key.to_string(), String::new());
                                } else if field.key == "MC_AI_API_URL" {
                                    draft.insert(field.key.to_string(), normalize_url_input(&next));
                                } else if field.key == "MC_AI_WIKI_BASE_URL" {
                                    draft.insert(
                                        field.key.to_string(),
                                        normalize_wiki_base_url(&next),
                                    );
                                } else {
                                    draft.insert(field.key.to_string(), next);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ============================================================================
// Update, Uninstall, Main Menu & CLI Entrypoint
// ============================================================================

fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| -> [u64; 3] {
        let stripped = v.trim().trim_start_matches(['v', 'V']);
        let core = stripped.split('-').next().unwrap_or("");
        let mut parts = core.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
        [
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        ]
    };
    parse(a).cmp(&parse(b))
}

async fn fetch_latest_release_tag() -> Result<String> {
    let repo = github_repo();
    let client = reqwest::Client::builder()
        .user_agent("minecraft-bot-cli")
        .timeout(Duration::from_secs(10))
        .build()?;

    let urls = [
        format!("https://api.github.com/repos/{}/releases/latest", repo),
        format!(
            "https://gh-proxy.com/https://api.github.com/repos/{}/releases/latest",
            repo
        ),
    ];
    for u in urls {
        if let Ok(res) = client
            .get(&u)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            if res.status().is_success() {
                if let Ok(v) = res.json::<Value>().await {
                    if let Some(tag) = v.get("tag_name").and_then(Value::as_str) {
                        let t = tag.trim();
                        if !t.is_empty() {
                            return Ok(if t.starts_with('v') {
                                t.to_string()
                            } else {
                                format!("v{}", t)
                            });
                        }
                    }
                }
            }
        }
    }
    bail!("无法从 GitHub 获取最新 Release 版本")
}

#[cfg(unix)]
async fn update_menu() -> Result<()> {
    println!("当前版本：{}", paint("33", APP_VERSION));
    println!("正在检查 GitHub 最新版本...");
    let latest_tag = match fetch_latest_release_tag().await {
        Ok(t) => Some(t),
        Err(e) => {
            println!("{}", paint("33", &format!("检查最新版本失败：{}", e)));
            None
        }
    };

    let (prompt_text, default_yes) = if let Some(ref tag) = latest_tag {
        if compare_semver(APP_VERSION, tag) != std::cmp::Ordering::Less {
            println!("{}", paint("32", &format!("当前已是最新版本（{}）。", tag)));
            (format!("是否仍要强制重新安装 {}？[y/N]：", tag), false)
        } else {
            println!("发现新版本：{}（当前 {}）", paint("32", tag), APP_VERSION);
            (
                format!("是否立即更新到 {} 并重启服务（保留已有配置）？[Y/n]：", tag),
                true,
            )
        }
    } else {
        (
            "是否立即拉取最新版本并更新（保留已有配置）？[y/N]：".to_string(),
            false,
        )
    };

    let Some(ans) = prompt_line(&prompt_text)? else {
        println!("已取消更新。");
        return Ok(());
    };
    let lower = ans.to_ascii_lowercase();
    let confirmed = if default_yes {
        lower.is_empty() || lower == "y" || lower == "yes"
    } else {
        lower == "y" || lower == "yes"
    };
    if !confirmed {
        println!("已取消更新。");
        return Ok(());
    }

    let helper = update_helper_bin();
    if !Path::new(&helper).exists() {
        bail!("找不到更新脚本：{}；请使用 install.sh 手动重新安装一次", helper);
    }

    let mut cmd = if is_root() {
        Command::new(&helper)
    } else {
        let mut c = Command::new("sudo");
        c.arg(&helper);
        c
    };
    if let Some(ref tag) = latest_tag {
        cmd.arg(tag);
    }
    let st = cmd.status()?;
    if !st.success() {
        bail!("更新失败");
    }
    println!("{}", paint("32", "更新完成！请重新运行 mcbot 使用新版本。"));
    std::process::exit(0);
}

#[cfg(not(unix))]
async fn update_menu() -> Result<()> {
    println!("当前版本：{}", paint("33", APP_VERSION));
    println!("正在检查 GitHub 最新版本...");
    match fetch_latest_release_tag().await {
        Ok(tag) => {
            if compare_semver(APP_VERSION, &tag) != std::cmp::Ordering::Less {
                println!("{}", paint("32", &format!("当前已是最新版本（{}）。", tag)));
            } else {
                println!("发现新版本：{}（当前 {}）", paint("32", &tag), APP_VERSION);
            }
            println!(
                "Windows 便携版下载地址：https://github.com/{}/releases/tag/{}",
                github_repo(),
                tag
            );
            println!("下载 minecraft-bot-windows-amd64.zip 后解压覆盖 mcbot.exe 即可（保留 minecraft-bot.env 与 data 目录）。");
        }
        Err(e) => {
            println!("{}", paint("33", &format!("检查最新版本失败：{}", e)));
            println!("可手动访问：https://github.com/{}/releases", github_repo());
        }
    }
    let _ = prompt_line("按回车返回主菜单...")?;
    Ok(())
}

#[cfg(unix)]
fn uninstall_menu() -> Result<()> {
    let Some(confirm) =
        prompt_line("卸载将停止服务并删除程序、配置、状态和缓存。输入 UNINSTALL 确认：")?
    else {
        println!("已取消卸载。");
        return Ok(());
    };
    if confirm != "UNINSTALL" {
        println!("已取消卸载。");
        return Ok(());
    }
    let script = "/usr/local/sbin/mcbot-uninstall";
    let status = if is_root() {
        Command::new(script).status()?
    } else {
        Command::new("sudo").arg(script).status()?
    };
    if !status.success() {
        bail!("卸载失败");
    }
    std::process::exit(0);
}

#[cfg(not(unix))]
fn uninstall_menu() -> Result<()> {
    let Some(confirm) =
        prompt_line("将停止后台机器人并清理本地配置与运行数据（minecraft-bot.env 与 data/）。输入 UNINSTALL 确认：")?
    else {
        println!("已取消。");
        return Ok(());
    };
    if confirm != "UNINSTALL" {
        println!("已取消。");
        return Ok(());
    }
    run_systemctl("stop")?;
    let cfg_path = crate::config::resolve_config_file();
    let data_dir = default_data_dir();
    let _ = fs::remove_file(&cfg_path);
    let _ = fs::remove_dir_all(&data_dir);
    println!("{}", paint("32", "已停止后台进程并清理配置与数据。直接删除本目录即可完成卸载。"));
    Ok(())
}

#[cfg(unix)]
fn follow_logs() -> Result<()> {
    let svc = service_name();
    let _ = Command::new("journalctl")
        .args(["-u", &svc, "-f", "--no-pager"])
        .status()?;
    Ok(())
}

#[cfg(not(unix))]
fn follow_logs() -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let log_path = crate::config::default_log_file();
    if !log_path.exists() {
        println!("暂无日志文件（{}），请先启动服务。", log_path.display());
        let _ = prompt_line("按回车返回主菜单...")?;
        return Ok(());
    }
    println!("正在实时查看日志：{}（按 q 或 Ctrl+C 返回）\n", log_path.display());
    let raw = fs::read_to_string(&log_path).unwrap_or_default();
    let tail: Vec<&str> = raw.lines().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect();
    for line in tail {
        println!("{}", line);
    }
    let mut pos = fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    terminal::enable_raw_mode()?;
    let res = (|| -> Result<()> {
        loop {
            if let Ok(meta) = fs::metadata(&log_path) {
                if meta.len() < pos {
                    pos = 0;
                }
                if meta.len() > pos {
                    if let Ok(mut f) = fs::File::open(&log_path) {
                        if f.seek(SeekFrom::Start(pos)).is_ok() {
                            let mut buf = String::new();
                            if f.read_to_string(&mut buf).is_ok() && !buf.is_empty() {
                                pos += buf.len() as u64;
                                print!("{}", buf.replace('\n', "\r\n"));
                                let _ = io::stdout().flush();
                            }
                        }
                    }
                }
            }
            if event::poll(Duration::from_millis(250))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind != KeyEventKind::Press {
                        continue;
                    }
                    if k.code == KeyCode::Char('q')
                        || k.code == KeyCode::Char('Q')
                        || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL))
                    {
                        break;
                    }
                }
            }
        }
        Ok(())
    })();
    let _ = terminal::disable_raw_mode();
    println!();
    res
}

fn print_main_header() -> String {
    let (active, enabled) = read_service_state();
    let st = read_status();
    let svc_badge = if active == "active" {
        paint("32", &active)
    } else {
        paint("31", &active)
    };

    println!(
        "\n{} {}  服务: {} ({})",
        paint("1;36", "Minecraft 挂机机器人"),
        paint("33", APP_VERSION),
        svc_badge,
        enabled
    );
    let mut lines = Vec::new();
    append_status_fields(&mut lines, &st);
    println!("{}\n", lines.join("\n"));
    active
}

async fn main_menu() -> Result<()> {
    #[cfg(windows)]
    {
        let _ = crossterm::execute!(io::stdout(), crossterm::style::ResetColor);
        let _ = ensure_windows_config_exists();
    }
    loop {
        let active = print_main_header();
        let is_running = active == "active";
        let toggle_label = if is_running { "停止服务" } else { "启动服务" };
        println!("  1. 进入对话    2. 编辑配置    3. 查看日志");
        println!("  4. {}    5. 检查更新    6. 卸载", toggle_label);
        println!("  7. AI 设置     0. 退出        {}", paint("90", "(回车刷新)"));

        let Some(choice) = prompt_line("请选择> ")? else {
            return Ok(());
        };
        if choice == "0" || choice.eq_ignore_ascii_case("q") {
            return Ok(());
        }
        if choice.is_empty() {
            continue;
        }
        let res = match choice.as_str() {
            "1" => chat_console().await,
            "2" => edit_config_menu(),
            "3" => follow_logs(),
            "4" => {
                let act = if is_running { "stop" } else { "start" };
                let r = run_systemctl(act);
                if r.is_ok() {
                    println!("{}", if is_running { "服务已停止。" } else { "服务已启动。" });
                }
                r
            }
            "5" => update_menu().await,
            "6" => uninstall_menu(),
            "7" | "ai" | "AI" => ai_menu().await,
            _ => {
                println!("无效选项。");
                Ok(())
            }
        };
        if let Err(e) = res {
            eprintln!("[mcbot] {}", e);
        }
    }
}

fn print_help() {
    println!("mcbot {} — 高性能离线 Minecraft 挂机机器人 (协议 770-775 / 1.21.5~26.1)", APP_VERSION);
    println!();
    println!("用法:");
    println!("  mcbot                  进入交互式主菜单（直接展示详细状态）");
    println!("  mcbot once | status    单次打印状态面板");
    println!("  mcbot watch            实时刷新状态面板（按 q 退出）");
    println!("  mcbot say <内容>       在游戏聊天栏发言");
    println!("  mcbot command <指令>   发送 Minecraft 指令（如 mcbot command list）");
    println!("  mcbot chat             进入持续交互聊天/指令控制台");
    println!("  mcbot ai               直接进入 AI 设置菜单");
    #[cfg(unix)]
    {
        println!("  mcbot start|stop|restart  控制 systemd 服务");
        println!("  mcbot logs             实时跟踪 journalctl 服务日志");
        println!("  mcbot update           检查 GitHub 最新 Release 并原地更新");
        println!("  mcbot version          查看当前安装版本");
        println!("  mcbot daemon           前台运行机器人守护进程（systemd 入口）");
    }
    #[cfg(not(unix))]
    {
        println!("  mcbot start|stop|restart  控制本地后台机器人进程");
        println!("  mcbot logs             实时查看本地运行日志（data/mcbot.log）");
        println!("  mcbot update           检查 GitHub 最新 Release 版本");
        println!("  mcbot version          查看当前版本");
        println!("  mcbot daemon           前台运行机器人守护进程");
    }
    println!("  mcbot config-admin     受控配置管理 JSON stdin/stdout 入口");
}

pub async fn run_cli(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("menu");
    let rest = if args.len() > 1 {
        args[1..].join(" ")
    } else {
        String::new()
    };

    let res: Result<()> = match command {
        "menu" => {
            if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                print_once();
                Ok(())
            } else {
                main_menu().await
            }
        }
        "watch" => watch_status(),
        "once" | "status" => {
            print_once();
            Ok(())
        }
        "say" | "chat-once" => {
            if rest.trim().is_empty() {
                Err(anyhow!("聊天内容不能为空"))
            } else {
                one_shot_control("say", &rest).await.map(|r| {
                    println!(
                        "已发送：{}",
                        r.get("text").and_then(Value::as_str).unwrap_or(&rest)
                    );
                })
            }
        }
        "command" | "cmd" => {
            if rest.trim().is_empty() {
                Err(anyhow!("Minecraft 指令不能为空"))
            } else {
                one_shot_control("command", &rest).await.map(|r| {
                    println!(
                        "已发送指令：{}",
                        r.get("command").and_then(Value::as_str).unwrap_or(&rest)
                    );
                })
            }
        }
        "chat" | "console" => chat_console().await,
        "start" | "stop" | "restart" => run_systemctl(command),
        "logs" => follow_logs(),
        "ai" => {
            if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                Err(anyhow!("mcbot ai 需要交互式 TTY"))
            } else {
                ai_menu().await
            }
        }
        "update" => update_menu().await,
        "version" | "-v" | "--version" => {
            println!("{}", APP_VERSION);
            Ok(())
        }
        "help" | "-h" | "--help" => {
            print_help();
            Ok(())
        }
        other => Err(anyhow!("未知子命令：{}（运行 mcbot help 查看帮助）", other)),
    };

    match res {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("[mcbot] {}", e);
            1
        }
    }
}
