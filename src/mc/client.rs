use crate::mc::codec::{
    extract_chat_text, read_raw_packet, strip_mc_formatting, write_raw_packet, PacketReader,
    PacketWriter,
};
use crate::mc::protocol::{
    offline_uuid, protocol_spec, protocol_to_display_version, resolve_protocol_version,
    ProtocolSpec, CFG_C2S_ACCEPT_CODE_OF_CONDUCT, CFG_C2S_COOKIE_RESPONSE, CFG_C2S_CUSTOM_PAYLOAD,
    CFG_C2S_FINISH_CONFIGURATION, CFG_C2S_KEEP_ALIVE, CFG_C2S_PONG, CFG_C2S_RESOURCE_PACK_RECEIVE,
    CFG_C2S_SELECT_KNOWN_PACKS, CFG_C2S_SETTINGS, CFG_S2C_ADD_RESOURCE_PACK,
    CFG_S2C_CODE_OF_CONDUCT, CFG_S2C_COOKIE_REQUEST, CFG_S2C_DISCONNECT,
    CFG_S2C_FINISH_CONFIGURATION, CFG_S2C_KEEP_ALIVE, CFG_S2C_PING, CFG_S2C_SELECT_KNOWN_PACKS,
    LOGIN_C2S_COOKIE_RESPONSE, LOGIN_C2S_LOGIN_ACKNOWLEDGED, LOGIN_C2S_LOGIN_START,
    LOGIN_C2S_PLUGIN_RESPONSE, LOGIN_S2C_COMPRESS, LOGIN_S2C_COOKIE_REQUEST, LOGIN_S2C_DISCONNECT,
    LOGIN_S2C_ENCRYPTION_BEGIN, LOGIN_S2C_PLUGIN_REQUEST, LOGIN_S2C_SUCCESS, MAX_PROTOCOL,
    MIN_PROTOCOL, SUPPORTED_RANGE_LABEL,
};
use crate::mc::srv::Endpoint;
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct PacketDebugEntry {
    pub time: String,
    pub dir: &'static str,
    pub state: &'static str,
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct PlayerEntry {
    pub username: String,
    pub latency_ms: Option<i32>,
    pub listed: bool,
}

#[derive(Debug, Clone)]
pub enum McEvent {
    Login {
        username: String,
        uuid: String,
        protocol: i32,
        world: Option<String>,
        max_players: Option<u32>,
    },
    Spawn {
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
        world: Option<String>,
    },
    Position {
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
    },
    WorldChanged {
        world: String,
    },
    PlayersUpdated {
        players: Vec<String>,
        bot_latency_ms: Option<i32>,
    },
    Chat {
        plain_text: String,
        json_message: Option<Value>,
        position: &'static str,
        sender: Option<String>,
    },
    Kicked {
        reason: String,
        last_packets: Vec<PacketDebugEntry>,
    },
    PacketDebug(PacketDebugEntry),
}

#[derive(Debug, Clone)]
pub enum McCommand {
    Chat(String),
    #[cfg_attr(not(unix), allow(dead_code))]
    Command(String),
    Look { yaw: f32, pitch: f32 },
    Disconnect,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SessionSettings {
    pub allow_look: bool,
    pub debug_packets: bool,
}

#[derive(Debug, Clone)]
pub struct ConnectOptions {
    pub host: String,
    pub port: u16,
    pub username: String,
    /// `"auto"` or specific MC version/protocol string (770-775).
    pub version: String,
    pub runtime: tokio::sync::watch::Receiver<SessionSettings>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnState {
    Login,
    Configuration,
    Play,
}

impl ConnState {
    fn as_str(self) -> &'static str {
        match self {
            ConnState::Login => "login",
            ConnState::Configuration => "configuration",
            ConnState::Play => "play",
        }
    }
}

struct DebugRing {
    enabled: bool,
    entries: VecDeque<PacketDebugEntry>,
}

impl DebugRing {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            entries: VecDeque::with_capacity(64),
        }
    }

    fn record(
        &mut self,
        dir: &'static str,
        state: ConnState,
        name: impl Into<String>,
        detail: impl Into<String>,
        tx: &mpsc::Sender<McEvent>,
    ) {
        if !self.enabled {
            return;
        }
        let entry = PacketDebugEntry {
            time: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            dir,
            state: state.as_str(),
            name: name.into(),
            detail: detail.into(),
        };
        if self.entries.len() >= 60 {
            self.entries.pop_front();
        }
        self.entries.push_back(entry.clone());
        let _ = tx.try_send(McEvent::PacketDebug(entry));
    }

    fn snapshot(&self) -> Vec<PacketDebugEntry> {
        self.entries.iter().cloned().collect()
    }
}

/// Perform a Minecraft Server List Ping (SLP) to auto-detect the server's protocol version.
async fn probe_server_protocol(host: &str, port: u16, target: &Endpoint) -> Result<(i32, String)> {
    let mut stream = timeout(Duration::from_secs(10), TcpStream::connect(target.address()))
        .await
        .map_err(|_| anyhow!("连接服务器超时（状态探测）：{}:{}", target.host, target.port))?
        .map_err(|e| anyhow!("状态探测无法连接 {}:{}：{e}", target.host, target.port))?;
    let _ = stream.set_nodelay(true);

    // Handshake (id=0x00, protocol=775, host, port, next_state=1 Status)
    let mut hs = PacketWriter::with_id(0x00);
    hs.write_varint(MAX_PROTOCOL);
    hs.write_string(host);
    hs.write_u16(port);
    hs.write_varint(1);
    write_raw_packet(&mut stream, &hs.into_bytes(), None).await?;

    // Status Request (id=0x00, empty)
    let req = PacketWriter::with_id(0x00);
    write_raw_packet(&mut stream, &req.into_bytes(), None).await?;

    let (pkt_id, body) = timeout(Duration::from_secs(10), read_raw_packet(&mut stream, None))
        .await
        .map_err(|_| anyhow!("等待服务器状态响应超时"))??;
    if pkt_id != 0x00 {
        bail!("意外的状态响应包 ID: 0x{:02x}", pkt_id);
    }
    let mut r = PacketReader::new(&body);
    let json_str = r.read_string()?;
    let v: Value = serde_json::from_str(&json_str)
        .map_err(|e| anyhow!("解析服务器状态 JSON 失败: {}", e))?;
    let proto = v
        .get("version")
        .and_then(|ver| ver.get("protocol"))
        .and_then(|p| p.as_i64())
        .ok_or_else(|| anyhow!("服务器状态响应中缺少 version.protocol"))? as i32;
    let ver_name = v
        .get("version")
        .and_then(|ver| ver.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("unknown")
        .to_string();

    if !(MIN_PROTOCOL..=MAX_PROTOCOL).contains(&proto) {
        bail!(
            "不支持该服务器协议版本 {}（{}，当前仅支持 {}）。请在 mcbot 菜单 3 中将 MC_VERSION 设为受支持版本或安装 ViaBackwards",
            ver_name,
            proto,
            SUPPORTED_RANGE_LABEL
        );
    }
    Ok((proto, ver_name))
}

fn build_vanilla_brand_packet(packet_id: i32) -> Vec<u8> {
    let mut w = PacketWriter::with_id(packet_id);
    w.write_string("minecraft:brand");
    // Brand payload is a Minecraft VarInt-prefixed UTF-8 string "vanilla"
    w.write_varint(7);
    w.write_bytes(b"vanilla");
    w.into_bytes()
}

fn build_client_settings_packet(packet_id: i32) -> Vec<u8> {
    let mut w = PacketWriter::with_id(packet_id);
    w.write_string("en_US"); // locale
    w.write_i8(8); // viewDistance
    w.write_varint(0); // chatFlags (enabled)
    w.write_bool(true); // chatColors
    w.write_u8(0x7f); // skinParts (all enabled)
    w.write_varint(1); // mainHand (right)
    w.write_bool(false); // enableTextFiltering
    w.write_bool(true); // enableServerListing
    w.write_varint(0); // particleStatus (0 = all)
    w.into_bytes()
}

fn build_chat_packet(spec: &ProtocolSpec, text: &str) -> Vec<u8> {
    let trimmed = text.trim();
    if let Some(cmd) = trimmed.strip_prefix('/') {
        let mut w = PacketWriter::with_id(spec.play_c2s.chat_command);
        w.write_string(cmd);
        w.into_bytes()
    } else {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut w = PacketWriter::with_id(spec.play_c2s.chat_message);
        w.write_string(trimmed);
        w.write_i64(ts); // timestamp
        w.write_i64(0); // salt (unsigned offline chat)
        w.write_bool(false); // has signature = false
        w.write_varint(0); // message count / offset
        w.write_bytes(&[0u8; 3]); // acknowledged bitset (20 bits = 3 bytes)
        w.write_u8(0); // checksum
        w.into_bytes()
    }
}

fn build_command_packet(spec: &ProtocolSpec, command: &str) -> Vec<u8> {
    let cmd = command.trim().trim_start_matches('/');
    let mut w = PacketWriter::with_id(spec.play_c2s.chat_command);
    w.write_string(cmd);
    w.into_bytes()
}

/// Run a single Minecraft connection session until disconnected, kicked, or commanded to stop.
/// Returns `Ok(true)` if cleanly kicked/stopped, `Ok(false)` on EOF/clean disconnect, `Err` on transport/protocol error.
pub async fn run_session(
    opts: ConnectOptions,
    event_tx: mpsc::Sender<McEvent>,
    cmd_rx: mpsc::Receiver<McCommand>,
) -> Result<bool> {
    // Resolve once so automatic version detection and login use the same SRV target.
    let target = Endpoint::resolve(&opts.host, opts.port).await;
    run_session_at(opts, event_tx, cmd_rx, target).await
}

async fn run_session_at(
    opts: ConnectOptions,
    event_tx: mpsc::Sender<McEvent>,
    mut cmd_rx: mpsc::Receiver<McCommand>,
    target: Endpoint,
) -> Result<bool> {
    let protocol = if opts.version.eq_ignore_ascii_case("auto") {
        let (p, _) = probe_server_protocol(&opts.host, opts.port, &target).await?;
        p
    } else {
        resolve_protocol_version(&opts.version).map_err(|e| anyhow!(e))?
    };
    let spec = protocol_spec(protocol).map_err(|e| anyhow!(e))?;

    let mut stream = timeout(Duration::from_secs(15), TcpStream::connect(target.address()))
        .await
        .map_err(|_| anyhow!("连接服务器超时：{}:{}", target.host, target.port))?
        .map_err(|e| anyhow!("无法连接 {}:{}：{e}", target.host, target.port))?;
    let _ = stream.set_nodelay(true);

    let mut compression: Option<i32> = None;
    let mut state = ConnState::Login;
    let mut runtime = opts.runtime;
    let mut debug_ring = DebugRing::new(runtime.borrow_and_update().debug_packets);
    let mut watching = true;

    // 1. Handshake (next_state = 2 Login)
    let mut hs = PacketWriter::with_id(0x00);
    hs.write_varint(protocol);
    hs.write_string(&opts.host);
    hs.write_u16(opts.port);
    hs.write_varint(2);
    write_raw_packet(&mut stream, &hs.into_bytes(), compression).await?;
    debug_ring.record(
        "C->S",
        state,
        "handshake",
        format!(
            "proto={} ({}) {}:{}",
            protocol,
            protocol_to_display_version(protocol),
            opts.host,
            opts.port
        ),
        &event_tx,
    );

    // 2. Login Start (offline UUID v3)
    let my_offline_uuid = offline_uuid(&opts.username);
    let mut ls = PacketWriter::with_id(LOGIN_C2S_LOGIN_START);
    ls.write_string(&opts.username);
    ls.write_uuid(my_offline_uuid);
    write_raw_packet(&mut stream, &ls.into_bytes(), compression).await?;
    debug_ring.record(
        "C->S",
        state,
        "login_start",
        format!("user={} uuid={}", opts.username, my_offline_uuid),
        &event_tx,
    );

    let mut bot_uuid = my_offline_uuid;
    let mut bot_username = opts.username.clone();
    let mut world_name: Option<String> = None;
    let mut life = RespawnState::default();
    let mut spawned = false;
    let mut player_loaded_sent = false;
    let mut _server_held_slot: i32 = 0;

    let mut pos_x: f64 = 0.0;
    let mut pos_y: f64 = 0.0;
    let mut pos_z: f64 = 0.0;
    let mut pos_yaw: f32 = 0.0;
    let mut pos_pitch: f32 = 0.0;

    let mut players: HashMap<Uuid, PlayerEntry> = HashMap::new();

    // Send brand + client settings helper (called ONCE on entering Configuration)
    async fn send_config_init(
        stream: &mut TcpStream,
        compression: Option<i32>,
        debug_ring: &mut DebugRing,
        event_tx: &mpsc::Sender<McEvent>,
    ) -> Result<()> {
        let brand = build_vanilla_brand_packet(CFG_C2S_CUSTOM_PAYLOAD);
        write_raw_packet(stream, &brand, compression).await?;
        debug_ring.record(
            "C->S",
            ConnState::Configuration,
            "custom_payload",
            "minecraft:brand=vanilla",
            event_tx,
        );
        let settings = build_client_settings_packet(CFG_C2S_SETTINGS);
        write_raw_packet(stream, &settings, compression).await?;
        debug_ring.record(
            "C->S",
            ConnState::Configuration,
            "settings",
            "locale=en_US viewDistance=8",
            event_tx,
        );
        Ok(())
    }

    let mut packets = super::codec::PacketBuffer::default();
    loop {
        tokio::select! {
            change = runtime.changed(), if watching => {
                watching = change.is_ok();
                debug_ring.enabled = runtime.borrow_and_update().debug_packets;
                if !debug_ring.enabled {
                    debug_ring.entries.clear();
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(McCommand::Disconnect) | None => {
                        return Ok(false);
                    }
                    Some(McCommand::Chat(text)) => {
                        if state == ConnState::Play {
                            let pkt = build_chat_packet(&spec, &text);
                            write_raw_packet(&mut stream, &pkt, compression).await?;
                            debug_ring.record("C->S", state, "chat", format!("len={}", text.len()), &event_tx);
                        }
                    }
                    Some(McCommand::Command(command)) => {
                        if state == ConnState::Play {
                            let pkt = build_command_packet(&spec, &command);
                            write_raw_packet(&mut stream, &pkt, compression).await?;
                            debug_ring.record("C->S", state, "chat_command", format!("len={}", command.len()), &event_tx);
                        }
                    }
                    Some(McCommand::Look { yaw, pitch }) => {
                        if state == ConnState::Play && runtime.borrow().allow_look {
                            pos_yaw = yaw;
                            pos_pitch = pitch;
                            let mut w = PacketWriter::with_id(spec.play_c2s.look);
                            w.write_f32(yaw);
                            w.write_f32(pitch);
                            w.write_u8(0x01); // onGround = true
                            write_raw_packet(&mut stream, &w.into_bytes(), compression).await?;
                            debug_ring.record("C->S", state, "look", format!("yaw={:.2} pitch={:.2}", yaw, pitch), &event_tx);
                        }
                    }
                }
            }
            pkt = packets.read(&mut stream, compression) => {
                let (pkt_id, body) = match pkt {
                    Ok(v) => v,
                    Err(e) => {
                        let msg = e.to_string();
                        if msg.contains("early eof") || msg.contains("unexpected end of file") {
                            return Ok(false);
                        }
                        return Err(e);
                    }
                };

                match state {
                    ConnState::Login => {
                        match pkt_id {
                            LOGIN_S2C_DISCONNECT => {
                                let mut r = PacketReader::new(&body);
                                let raw_json = r.read_string().unwrap_or_default();
                                let reason = parse_json_or_raw_reason(&raw_json);
                                debug_ring.record("S->C", state, "disconnect", reason.clone(), &event_tx);
                                let _ = event_tx.send(McEvent::Kicked {
                                    reason,
                                    last_packets: debug_ring.snapshot(),
                                }).await;
                                return Ok(true);
                            }
                            LOGIN_S2C_ENCRYPTION_BEGIN => {
                                bail!("服务器开启了正版验证 (online-mode=true)，当前 v2.0 仅支持离线登录 (MC_AUTH=offline)");
                            }
                            LOGIN_S2C_COMPRESS => {
                                let mut r = PacketReader::new(&body);
                                let threshold = r.read_varint()?;
                                compression = if threshold >= 0 { Some(threshold) } else { None };
                                debug_ring.record("S->C", state, "compress", format!("threshold={}", threshold), &event_tx);
                            }
                            LOGIN_S2C_PLUGIN_REQUEST => {
                                let mut r = PacketReader::new(&body);
                                let msg_id = r.read_varint()?;
                                let channel = r.read_string().unwrap_or_default();
                                debug_ring.record("S->C", state, "login_plugin_request", format!("id={} ch={}", msg_id, channel), &event_tx);
                                let mut resp = PacketWriter::with_id(LOGIN_C2S_PLUGIN_RESPONSE);
                                resp.write_varint(msg_id);
                                resp.write_bool(false); // not understood
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            }
                            LOGIN_S2C_COOKIE_REQUEST => {
                                let mut r = PacketReader::new(&body);
                                let key = r.read_string()?;
                                let mut resp = PacketWriter::with_id(LOGIN_C2S_COOKIE_RESPONSE);
                                resp.write_string(&key);
                                resp.write_bool(false);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            }
                            LOGIN_S2C_SUCCESS => {
                                let mut r = PacketReader::new(&body);
                                bot_uuid = r.read_uuid()?;
                                bot_username = r.read_string()?;
                                debug_ring.record("S->C", state, "login_success", format!("user={} uuid={}", bot_username, bot_uuid), &event_tx);

                                // Send Login Acknowledged and enter Configuration
                                let ack = PacketWriter::with_id(LOGIN_C2S_LOGIN_ACKNOWLEDGED);
                                write_raw_packet(&mut stream, &ack.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "login_acknowledged", "", &event_tx);

                                state = ConnState::Configuration;
                                send_config_init(&mut stream, compression, &mut debug_ring, &event_tx).await?;
                            }
                            _ => {}
                        }
                    }

                    ConnState::Configuration => {
                        match pkt_id {
                            CFG_S2C_COOKIE_REQUEST => {
                                let mut r = PacketReader::new(&body);
                                let key = r.read_string()?;
                                let mut resp = PacketWriter::with_id(CFG_C2S_COOKIE_RESPONSE);
                                resp.write_string(&key);
                                resp.write_bool(false);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            }
                            CFG_S2C_DISCONNECT => {
                                let mut r = PacketReader::new(&body);
                                let nbt = r.read_anonymous_nbt().unwrap_or(Value::Null);
                                let reason = strip_mc_formatting(&extract_chat_text(&nbt)).trim().to_string();
                                debug_ring.record("S->C", state, "disconnect", reason.clone(), &event_tx);
                                let _ = event_tx.send(McEvent::Kicked {
                                    reason: if reason.is_empty() { "disconnected in configuration".into() } else { reason },
                                    last_packets: debug_ring.snapshot(),
                                }).await;
                                return Ok(true);
                            }
                            CFG_S2C_KEEP_ALIVE => {
                                let mut r = PacketReader::new(&body);
                                let id = r.read_i64()?;
                                debug_ring.record("S->C", state, "keep_alive", format!("id={}", id), &event_tx);
                                let mut resp = PacketWriter::with_id(CFG_C2S_KEEP_ALIVE);
                                resp.write_i64(id);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "keep_alive", format!("id={}", id), &event_tx);
                            }
                            CFG_S2C_PING => {
                                let mut r = PacketReader::new(&body);
                                let id = r.read_i32()?;
                                debug_ring.record("S->C", state, "ping", format!("id={}", id), &event_tx);
                                let mut resp = PacketWriter::with_id(CFG_C2S_PONG);
                                resp.write_i32(id);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "pong", format!("id={}", id), &event_tx);
                            }
                            CFG_S2C_SELECT_KNOWN_PACKS => {
                                debug_ring.record("S->C", state, "select_known_packs", "", &event_tx);
                                let mut resp = PacketWriter::with_id(CFG_C2S_SELECT_KNOWN_PACKS);
                                resp.write_varint(0); // 0 known packs
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "select_known_packs", "packs=0", &event_tx);
                            }
                            CFG_S2C_ADD_RESOURCE_PACK => {
                                let mut r = PacketReader::new(&body);
                                if let Ok(pack_uuid) = r.read_uuid() {
                                    // Accepted (3) then Successfully loaded (0)
                                    for status in [3, 0] {
                                        let mut resp = PacketWriter::with_id(CFG_C2S_RESOURCE_PACK_RECEIVE);
                                        resp.write_uuid(pack_uuid);
                                        resp.write_varint(status);
                                        write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                    }
                                    debug_ring.record("C->S", state, "resource_pack_receive", format!("uuid={} accepted+loaded", pack_uuid), &event_tx);
                                }
                            }
                            CFG_S2C_CODE_OF_CONDUCT if spec.has_code_of_conduct => {
                                debug_ring.record("S->C", state, "code_of_conduct", "", &event_tx);
                                let resp = PacketWriter::with_id(CFG_C2S_ACCEPT_CODE_OF_CONDUCT);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "accept_code_of_conduct", "", &event_tx);
                            }
                            CFG_S2C_FINISH_CONFIGURATION => {
                                debug_ring.record("S->C", state, "finish_configuration", "", &event_tx);
                                let resp = PacketWriter::with_id(CFG_C2S_FINISH_CONFIGURATION);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "finish_configuration", "", &event_tx);
                                state = ConnState::Play;
                            }
                            _ => {
                                // Zero-copy discard: registry_data, tags, feature_flags, custom_payload, etc.
                            }
                        }
                    }

                    ConnState::Play => {
                        let s2c = &spec.play_s2c;
                        let c2s = &spec.play_c2s;

                        if pkt_id == s2c.keep_alive {
                            let mut r = PacketReader::new(&body);
                            let id = r.read_i64()?;
                            debug_ring.record("S->C", state, "keep_alive", format!("id={}", id), &event_tx);
                            let mut resp = PacketWriter::with_id(c2s.keep_alive);
                            resp.write_i64(id);
                            write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            debug_ring.record("C->S", state, "keep_alive", format!("id={}", id), &event_tx);
                        } else if pkt_id == s2c.ping {
                            let mut r = PacketReader::new(&body);
                            let id = r.read_i32()?;
                            debug_ring.record("S->C", state, "ping", format!("id={}", id), &event_tx);
                            let mut resp = PacketWriter::with_id(c2s.pong);
                            resp.write_i32(id);
                            write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            debug_ring.record("C->S", state, "pong", format!("id={}", id), &event_tx);
                        } else if pkt_id == s2c.login {
                            life = RespawnState::default();
                            life.entity = PacketReader::new(&body).read_i32().ok();
                            let max_players = parse_play_login(&body).ok().and_then(|(world, limit)| {
                                world_name = Some(world);
                                limit
                            });
                            _server_held_slot = 0;
                            player_loaded_sent = false;
                            debug_ring.record("S->C", state, "login", format!("world={:?}", world_name), &event_tx);
                            let _ = event_tx.send(McEvent::Login {
                                username: bot_username.clone(),
                                uuid: bot_uuid.to_string(),
                                protocol,
                                world: world_name.clone(),
                                max_players,
                            }).await;
                        } else if pkt_id == s2c.respawn {
                            life.requested = false;
                            player_loaded_sent = false;
                            if let Ok(w) = parse_spawn_info_world(&body) {
                                world_name = Some(w.clone());
                                debug_ring.record("S->C", state, "respawn", format!("world={}", w), &event_tx);
                                let _ = event_tx.send(McEvent::WorldChanged { world: w }).await;
                            } else {
                                debug_ring.record("S->C", state, "respawn", "", &event_tx);
                            }
                        } else if pkt_id == s2c.position {
                            let mut r = PacketReader::new(&body);
                            let teleport_id = r.read_varint()?;
                            let x = r.read_f64()?;
                            let y = r.read_f64()?;
                            let z = r.read_f64()?;
                            let _dx = r.read_f64()?;
                            let _dy = r.read_f64()?;
                            let _dz = r.read_f64()?;
                            let yaw = r.read_f32()?;
                            let pitch = r.read_f32()?;
                            let flags = r.read_u32()?;

                            pos_x = if (flags & 0x01) != 0 { pos_x + x } else { x };
                            pos_y = if (flags & 0x02) != 0 { pos_y + y } else { y };
                            pos_z = if (flags & 0x04) != 0 { pos_z + z } else { z };
                            pos_yaw = if (flags & 0x08) != 0 { pos_yaw + yaw } else { yaw };
                            pos_pitch = if (flags & 0x10) != 0 { pos_pitch + pitch } else { pitch };

                            debug_ring.record(
                                "S->C",
                                state,
                                "position",
                                format!("tid={} ({:.2},{:.2},{:.2}) flags=0x{:x}", teleport_id, pos_x, pos_y, pos_z, flags),
                                &event_tx,
                            );

                            // Matrix AntiCheat compliance: immediately send teleport_confirm + exact position_look in arrival order
                            let mut tc = PacketWriter::with_id(c2s.teleport_confirm);
                            tc.write_varint(teleport_id);
                            write_raw_packet(&mut stream, &tc.into_bytes(), compression).await?;
                            debug_ring.record("C->S", state, "teleport_confirm", format!("tid={}", teleport_id), &event_tx);

                            let mut pl = PacketWriter::with_id(c2s.position_look);
                            pl.write_f64(pos_x);
                            pl.write_f64(pos_y);
                            pl.write_f64(pos_z);
                            pl.write_f32(pos_yaw);
                            pl.write_f32(pos_pitch);
                            pl.write_u8(0x00); // MovementFlags: onGround=false
                            write_raw_packet(&mut stream, &pl.into_bytes(), compression).await?;
                            debug_ring.record(
                                "C->S",
                                state,
                                "position_look",
                                format!("({:.2},{:.2},{:.2}) yaw={:.1} pitch={:.1}", pos_x, pos_y, pos_z, pos_yaw, pos_pitch),
                                &event_tx,
                            );

                            // Send player_loaded once per world (770-775)
                            if !player_loaded_sent {
                                player_loaded_sent = true;
                                let loaded = PacketWriter::with_id(c2s.player_loaded);
                                write_raw_packet(&mut stream, &loaded.into_bytes(), compression).await?;
                                debug_ring.record("C->S", state, "player_loaded", "", &event_tx);
                            }

                            if !spawned {
                                spawned = true;
                                let _ = event_tx.send(McEvent::Spawn {
                                    x: pos_x,
                                    y: pos_y,
                                    z: pos_z,
                                    yaw: pos_yaw,
                                    pitch: pos_pitch,
                                    world: world_name.clone(),
                                }).await;
                            } else {
                                let _ = event_tx.send(McEvent::Position {
                                    x: pos_x,
                                    y: pos_y,
                                    z: pos_z,
                                    yaw: pos_yaw,
                                    pitch: pos_pitch,
                                }).await;
                            }
                        } else if pkt_id == s2c.chunk_batch_finished {
                            let mut r = PacketReader::new(&body);
                            let batch_size = r.read_varint().unwrap_or(0);
                            debug_ring.record("S->C", state, "chunk_batch_finished", format!("batchSize={}", batch_size), &event_tx);
                            let mut resp = PacketWriter::with_id(c2s.chunk_batch_received);
                            resp.write_f32(20.0);
                            write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            debug_ring.record("C->S", state, "chunk_batch_received", "20.0", &event_tx);
                        } else if pkt_id == s2c.held_item_slot {
                            let mut r = PacketReader::new(&body);
                            if let Ok(slot) = r.read_varint() {
                                if (0..9).contains(&slot) {
                                    _server_held_slot = slot;
                                    debug_ring.record("S->C", state, "held_item_slot", format!("slot={}", slot), &event_tx);
                                }
                            }
                        } else if pkt_id == s2c.start_configuration {
                            debug_ring.record("S->C", state, "start_configuration", "", &event_tx);
                            let ack = PacketWriter::with_id(c2s.configuration_acknowledged);
                            write_raw_packet(&mut stream, &ack.into_bytes(), compression).await?;
                            debug_ring.record("C->S", state, "configuration_acknowledged", "", &event_tx);
                            state = ConnState::Configuration;
                            send_config_init(&mut stream, compression, &mut debug_ring, &event_tx).await?;
                        } else if pkt_id == s2c.cookie_request {
                            let mut r = PacketReader::new(&body);
                            if let Ok(key) = r.read_string() {
                                let mut resp = PacketWriter::with_id(c2s.cookie_response);
                                resp.write_string(&key);
                                resp.write_bool(false);
                                write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                            }
                        } else if pkt_id == s2c.add_resource_pack {
                            let mut r = PacketReader::new(&body);
                            if let Ok(pack_uuid) = r.read_uuid() {
                                for status in [3, 0] {
                                    let mut resp = PacketWriter::with_id(c2s.resource_pack_receive);
                                    resp.write_uuid(pack_uuid);
                                    resp.write_varint(status);
                                    write_raw_packet(&mut stream, &resp.into_bytes(), compression).await?;
                                }
                            }
                        } else if pkt_id == s2c.update_health || pkt_id == s2c.combat_kill {
                            if let Some(packet) = life.request(&spec, pkt_id, &body) {
                                write_raw_packet(&mut stream, &packet, compression).await?;
                                let signal = if pkt_id == s2c.combat_kill { "combat_kill" } else { "update_health" };
                                debug_ring.record("C->S", state, "perform_respawn", signal, &event_tx);
                            }
                        } else if pkt_id == s2c.kick_disconnect {
                            let mut r = PacketReader::new(&body);
                            let nbt = r.read_anonymous_nbt().unwrap_or(Value::Null);
                            let reason = strip_mc_formatting(&extract_chat_text(&nbt)).trim().to_string();
                            debug_ring.record("S->C", state, "kick_disconnect", reason.clone(), &event_tx);
                            let _ = event_tx.send(McEvent::Kicked {
                                reason: if reason.is_empty() { "kicked by server".into() } else { reason },
                                last_packets: debug_ring.snapshot(),
                            }).await;
                            return Ok(true);
                        } else if pkt_id == s2c.system_chat {
                            let mut r = PacketReader::new(&body);
                            if let Ok(nbt) = r.read_anonymous_nbt() {
                                let is_action_bar = r.read_bool().unwrap_or(false);
                                if !is_action_bar {
                                    let plain = strip_mc_formatting(&extract_chat_text(&nbt)).trim().to_string();
                                    if !plain.is_empty() {
                                        let _ = event_tx.send(McEvent::Chat {
                                            plain_text: plain,
                                            json_message: Some(nbt),
                                            position: "system",
                                            sender: None,
                                        }).await;
                                    }
                                }
                            }
                        } else if pkt_id == s2c.profileless_chat {
                            if let Ok((plain, json_msg, sender)) = parse_profileless_chat(&body) {
                                if !plain.is_empty() {
                                    let _ = event_tx.send(McEvent::Chat {
                                        plain_text: plain,
                                        json_message: json_msg,
                                        position: "chat",
                                        sender,
                                    }).await;
                                }
                            }
                        } else if pkt_id == s2c.player_chat {
                            if let Ok((plain, json_msg, sender)) = parse_player_chat(&body) {
                                if !plain.is_empty() {
                                    let _ = event_tx.send(McEvent::Chat {
                                        plain_text: plain,
                                        json_message: json_msg,
                                        position: "chat",
                                        sender,
                                    }).await;
                                }
                            }
                        } else if pkt_id == s2c.player_info {
                            if parse_player_info(&body, &mut players).is_ok() {
                                emit_players(&players, bot_uuid, &bot_username, &event_tx).await;
                            }
                        } else if pkt_id == s2c.player_remove {
                            let mut r = PacketReader::new(&body);
                            if let Ok(count) = r.read_varint() {
                                for _ in 0..count.clamp(0, 4096) {
                                    if let Ok(u) = r.read_uuid() {
                                        players.remove(&u);
                                    }
                                }
                                emit_players(&players, bot_uuid, &bot_username, &event_tx).await;
                            }
                        }
                        // All other 125+ Play S2C packets (chunks, entities, particles, light, etc.) are discarded zero-copy.
                    }
                }
            }
        }
    }
}

async fn emit_players(
    players: &HashMap<Uuid, PlayerEntry>,
    bot_uuid: Uuid,
    bot_username: &str,
    event_tx: &mpsc::Sender<McEvent>,
) {
    let mut names: Vec<String> = players
        .values()
        .filter(|p| !cfg!(windows) || p.listed)
        .map(|p| p.username.clone())
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    let latency = players
        .get(&bot_uuid)
        .and_then(|p| p.latency_ms)
        .or_else(|| {
            players
                .values()
                .find(|p| p.username.eq_ignore_ascii_case(bot_username))
                .and_then(|p| p.latency_ms)
        })
        .filter(|&ms| ms >= 0);
    let _ = event_tx.send(McEvent::PlayersUpdated {
        players: names,
        bot_latency_ms: latency,
    }).await;
}

fn parse_json_or_raw_reason(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') || trimmed.starts_with('"') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            let text = strip_mc_formatting(&extract_chat_text(&v))
                .replace('\r', "")
                .replace('\n', " | ");
            let clean = text.trim().to_string();
            if !clean.is_empty() {
                return clean;
            }
        }
    }
    strip_mc_formatting(trimmed).to_string()
}

// The server may announce the same death twice, in either order. Never
// interpret player chat, death broadcasts or dimension changes as a death.
#[derive(Default)]
struct RespawnState {
    entity: Option<i32>,
    requested: bool,
}

impl RespawnState {
    fn request(&mut self, spec: &ProtocolSpec, id: i32, body: &[u8]) -> Option<Vec<u8>> {
        let mut reader = PacketReader::new(body);
        if id == spec.play_s2c.update_health {
            let health = reader.read_f32().ok()?;
            if !health.is_finite() { return None; }
            if health > 0.0 {
                self.requested = false;
                return None;
            }
        } else if id != spec.play_s2c.combat_kill || reader.read_varint().ok()? != self.entity? {
            return None;
        }
        if self.requested { return None; }
        self.requested = true;
        let mut packet = PacketWriter::with_id(spec.play_c2s.client_command);
        packet.write_varint(0);
        Some(packet.into_bytes())
    }
}

fn parse_play_login(body: &[u8]) -> Result<(String, Option<u32>)> {
    let mut r = PacketReader::new(body);
    let _entity_id = r.read_i32()?;
    let _is_hardcore = r.read_bool()?;
    let world_count = r.read_varint()?;
    for _ in 0..world_count.clamp(0, 1024) {
        let _ = r.read_string()?;
    }
    let max_players = r.read_varint()?;
    let _view_distance = r.read_varint()?;
    let _sim_distance = r.read_varint()?;
    let _reduced_debug = r.read_bool()?;
    let _respawn_screen = r.read_bool()?;
    let _limited_crafting = r.read_bool()?;
    // SpawnInfo starts here: dimension (varint), name (string)
    let _dimension = r.read_varint()?;
    let world = r.read_string()?;
    Ok((world, (max_players > 0).then_some(max_players as u32)))
}

fn parse_spawn_info_world(body: &[u8]) -> Result<String> {
    let mut r = PacketReader::new(body);
    let _dimension = r.read_varint()?;
    let world = r.read_string()?;
    Ok(world)
}

fn skip_chat_types_holder(r: &mut PacketReader<'_>) -> Result<Option<String>> {
    let id = r.read_varint()?;
    if id == 0 {
        // Inline ChatTypes { chat: ChatType, narration: ChatType }
        let chat_key = read_inline_chat_type(r)?;
        let _narration_key = read_inline_chat_type(r)?;
        Ok(Some(chat_key))
    } else {
        // Registry ID (id - 1)
        Ok(None)
    }
}

fn read_inline_chat_type(r: &mut PacketReader<'_>) -> Result<String> {
    let translation_key = r.read_string()?;
    let param_count = r.read_varint()?;
    for _ in 0..param_count.clamp(0, 16) {
        let _ = r.read_varint()?;
    }
    let _style = r.read_anonymous_nbt()?;
    Ok(translation_key)
}

fn parse_profileless_chat(body: &[u8]) -> Result<(String, Option<Value>, Option<String>)> {
    let mut r = PacketReader::new(body);
    let msg_nbt = r.read_anonymous_nbt()?;
    let inline_key = skip_chat_types_holder(&mut r).ok().flatten();
    let name_nbt = r.read_anonymous_nbt()?;
    let has_target = r.read_bool().unwrap_or(false);
    let target_nbt = if has_target {
        r.read_anonymous_nbt().ok()
    } else {
        None
    };

    let msg_text = strip_mc_formatting(&extract_chat_text(&msg_nbt));
    let sender_name = strip_mc_formatting(&extract_chat_text(&name_nbt));
    let key = inline_key.as_deref().unwrap_or("");

    let plain = if key == "commands.message.display.incoming" {
        format!("{} whispers to you: {}", sender_name, msg_text)
    } else if key == "commands.message.display.outgoing" {
        let target = target_nbt
            .as_ref()
            .map(|t| strip_mc_formatting(&extract_chat_text(t)))
            .unwrap_or_default();
        format!("You whisper to {}: {}", target, msg_text)
    } else if !sender_name.is_empty() {
        format!("<{}> {}", sender_name, msg_text)
    } else {
        msg_text
    };

    let json_msg = if !key.is_empty() {
        Some(serde_json::json!({
            "translate": key,
            "with": [name_nbt, msg_nbt]
        }))
    } else {
        Some(msg_nbt)
    };

    let sender = if sender_name.is_empty() {
        None
    } else {
        Some(sender_name)
    };
    Ok((plain.trim().to_string(), json_msg, sender))
}

fn parse_player_chat(body: &[u8]) -> Result<(String, Option<Value>, Option<String>)> {
    let mut r = PacketReader::new(body);
    let _global_index = r.read_varint()?;
    let _sender_uuid = r.read_uuid()?;
    let _index = r.read_varint()?;
    if r.read_bool()? {
        r.skip(256)?; // signature
    }
    let plain_message = r.read_string()?;
    let _timestamp = r.read_i64()?;
    let _salt = r.read_i64()?;

    // previousMessages
    let prev_count = r.read_varint()?;
    for _ in 0..prev_count.clamp(0, 256) {
        let id = r.read_varint()?;
        if id == 0 {
            r.skip(256)?;
        }
    }

    // unsignedChatContent (option anonymousNbt)
    let unsigned_nbt = if r.read_bool()? {
        Some(r.read_anonymous_nbt()?)
    } else {
        None
    };

    // filterType
    let filter_type = r.read_varint()?;
    if filter_type == 2 {
        let mask_len = r.read_varint()?;
        for _ in 0..mask_len.clamp(0, 1024) {
            let _ = r.read_i64()?;
        }
    }

    let inline_key = skip_chat_types_holder(&mut r).ok().flatten();
    let network_name = r.read_anonymous_nbt()?;
    let has_target = r.read_bool().unwrap_or(false);
    let _target_name = if has_target {
        r.read_anonymous_nbt().ok()
    } else {
        None
    };

    let sender_name = strip_mc_formatting(&extract_chat_text(&network_name));
    let content_text = unsigned_nbt
        .as_ref()
        .map(|n| strip_mc_formatting(&extract_chat_text(n)))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| strip_mc_formatting(&plain_message));

    let key = inline_key.as_deref().unwrap_or("");
    let plain = if key == "commands.message.display.incoming" {
        format!("{} whispers to you: {}", sender_name, content_text)
    } else if !sender_name.is_empty() {
        format!("<{}> {}", sender_name, content_text)
    } else {
        content_text
    };

    let json_msg = if !key.is_empty() {
        Some(serde_json::json!({
            "translate": key,
            "with": [network_name, unsigned_nbt.unwrap_or(Value::String(plain_message))]
        }))
    } else {
        unsigned_nbt
    };

    let sender = if sender_name.is_empty() {
        None
    } else {
        Some(sender_name)
    };
    Ok((plain.trim().to_string(), json_msg, sender))
}

fn parse_player_info(body: &[u8], players: &mut HashMap<Uuid, PlayerEntry>) -> Result<()> {
    let mut r = PacketReader::new(body);
    let actions = r.read_u8()?;
    let count = r.read_varint()?;
    for _ in 0..count.clamp(0, 4096) {
        let uuid = r.read_uuid()?;
        if (actions & 0x01) != 0 {
            // add_player: name (string) + properties array
            let name = r.read_string()?;
            let prop_count = r.read_varint()?;
            for _ in 0..prop_count.clamp(0, 64) {
                let _pname = r.read_string()?;
                let _pval = r.read_string()?;
                if r.read_bool()? {
                    let _psig = r.read_string()?;
                }
            }
            let entry = players.entry(uuid).or_insert_with(|| PlayerEntry {
                username: name.clone(),
                latency_ms: None,
                listed: false,
            });
            entry.username = name;
        }
        if (actions & 0x02) != 0 {
            // initialize_chat: option<chat_session>
            if r.read_bool()? {
                let _session_uuid = r.read_uuid()?;
                let _expire_time = r.read_i64()?;
                let _pub_key = r.read_byte_array()?;
                let _key_sig = r.read_byte_array()?;
            }
        }
        if (actions & 0x04) != 0 {
            // update_game_mode
            let _ = r.read_varint()?;
        }
        if (actions & 0x08) != 0 {
            let listed = r.read_bool()?;
            if let Some(entry) = players.get_mut(&uuid) {
                entry.listed = listed;
            }
        }
        if (actions & 0x10) != 0 {
            // update_latency
            let latency = r.read_varint()?;
            if let Some(entry) = players.get_mut(&uuid) {
                entry.latency_ms = Some(latency);
            }
        }
        if (actions & 0x20) != 0 {
            // update_display_name: option<anonymousNbt>
            if r.read_bool()? {
                let _ = r.read_anonymous_nbt()?;
            }
        }
        if (actions & 0x40) != 0 {
            // update_list_order (varint) - NOTE: bit 6 in 770-775 is update_hat (bool) or update_list_order
            // In minecraft-data 770-775: flags = [add_player(0), initialize_chat(1), update_game_mode(2),
            //   update_listed(3), update_latency(4), update_display_name(5), update_hat(6), update_list_order(7)]
            // Order of fields in packet container is: displayName, listPriority (if bit 7), showHat (if bit 6)
            // We parse in exact wire order below!
        }
        // Wire order after displayName is:
        //   if bit 7 (update_list_order = 0x80): varint
        //   if bit 6 (update_hat = 0x40): bool
        if (actions & 0x80) != 0 {
            let _ = r.read_varint()?;
        }
        if (actions & 0x40) != 0 {
            let _ = r.read_bool()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod srv_tests {
    use super::*;

    #[test]
    fn respawn_on_first_local_death_signal_only() {
        for (version, kill, health, command) in [
            (770, 0x3d, 0x61, 0x0a), (771, 0x3d, 0x61, 0x0b),
            (772, 0x3d, 0x61, 0x0b), (773, 0x42, 0x66, 0x0b),
            (774, 0x42, 0x66, 0x0b), (775, 0x44, 0x68, 0x0c),
        ] {
            let spec = protocol_spec(version).unwrap();
            let mut life = RespawnState::default();
            let mine = [0xac, 0x02, 8, 0, 0]; // entity 300, empty text component
            assert_eq!(life.request(&spec, kill, &mine), None);
            life.entity = Some(300);
            assert_eq!(life.request(&spec, kill, &[1]), None);
            assert_eq!(life.request(&spec, kill, &[0x80]), None);
            assert_eq!(life.request(&spec, health, &f32::NAN.to_be_bytes()), None);
            assert_eq!(life.request(&spec, kill, &mine), Some(vec![command, 0]));
            assert_eq!(life.request(&spec, health, &[0; 4]), None);
            assert_eq!(life.request(&spec, health, &20f32.to_be_bytes()), None);
            assert_eq!(life.request(&spec, health, &[0; 4]), Some(vec![command, 0]));
            assert_eq!(life.request(&spec, kill, &mine), None);
        }
    }

    #[test]
    fn login_reports_player_limit_and_world() -> Result<()> {
        for limit in [0, 20, 250] {
            let mut packet = PacketWriter::with_id(0);
            packet.write_i32(123);
            packet.write_bool(false);
            packet.write_varint(1);
            packet.write_string("minecraft:overworld");
            for value in [limit, 12, 8, 0, 1, 0, 0] { packet.write_varint(value); }
            packet.write_string("minecraft:overworld");
            let (world, max) = parse_play_login(&packet.into_bytes()[1..])?;
            assert_eq!(world, "minecraft:overworld");
            assert_eq!(max, (limit > 0).then_some(limit as u32));
        }
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn listed_players_and_bot_latency() -> Result<()> {
        let bot = Uuid::nil();
        let mut packet = PacketWriter::with_id(0x19);
        packet.write_varint(2);
        for (id, name, listed) in [(bot, "Bot", true), (Uuid::from_u128(1), "Hidden", false)] {
            packet.write_uuid(id);
            packet.write_string(name);
            packet.write_varint(0);
            packet.write_bool(listed);
            packet.write_varint(52);
        }
        let mut players = HashMap::new();
        parse_player_info(&packet.into_bytes(), &mut players)?;
        let (tx, mut rx) = mpsc::channel(1);
        emit_players(&players, bot, "Bot", &tx).await;
        assert!(matches!(rx.recv().await, Some(McEvent::PlayersUpdated {players, bot_latency_ms:Some(52)}) if players == ["Bot"]));
        Ok(())
    }

    #[tokio::test]
    async fn auto_probe_and_login_use_same_target_but_keep_virtual_host() -> Result<()> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let target = Endpoint {
            host: "127.0.0.1".into(),
            port: listener.local_addr()?.port(),
        };
        let opts = ConnectOptions {
            host: "virtual.invalid".into(),
            port: 25565,
            username: "TestBot".into(),
            version: "auto".into(),
            runtime: tokio::sync::watch::channel(SessionSettings::default()).1,
        };
        let (events, _rx) = mpsc::channel(8);
        let (_tx, commands) = mpsc::channel(8);
        let server = async {
            for state in [1, 2] {
                let (mut peer, _) = listener.accept().await?;
                let (id, body) = read_raw_packet(&mut peer, None).await?;
                assert_eq!(id, 0);
                let mut packet = PacketReader::new(&body);
                assert_eq!(packet.read_varint()?, MAX_PROTOCOL);
                assert_eq!(packet.read_string()?, "virtual.invalid");
                assert_eq!(packet.read_u16()?, 25565);
                assert_eq!(packet.read_varint()?, state);
                let (id, _) = read_raw_packet(&mut peer, None).await?;
                assert_eq!(id, 0);
                if state == 1 {
                    let mut reply = PacketWriter::with_id(0);
                    reply.write_string(&serde_json::json!({"version":{"protocol":MAX_PROTOCOL}}).to_string());
                    write_raw_packet(&mut peer, &reply.into_bytes(), None).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        let client = run_session_at(opts, events, commands, target);
        tokio::select! {
            result = server => result,
            result = client => bail!("client closed before login: {result:?}"),
            _ = tokio::time::sleep(Duration::from_secs(3)) => bail!("local handshake timed out"),
        }
    }
}
