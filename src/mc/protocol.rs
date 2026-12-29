use md5::{Digest, Md5};
use uuid::Uuid;

pub const MIN_PROTOCOL: i32 = 770;
pub const MAX_PROTOCOL: i32 = 775;
pub const DEFAULT_MC_VERSION: &str = "26.1";
pub const SUPPORTED_RANGE_LABEL: &str = "1.21.5 ~ 26.1 (protocol 770 ~ 775)";

/// Offline-mode UUID v3 matching Minecraft's `UUID.nameUUIDFromBytes("OfflinePlayer:" + username)`.
pub fn offline_uuid(username: &str) -> Uuid {
    let mut hasher = Md5::new();
    hasher.update(b"OfflinePlayer:");
    hasher.update(username.as_bytes());
    let mut bytes: [u8; 16] = hasher.finalize().into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Resolve a configured MC version string (e.g. "26.1", "1.21.11", "775") into a protocol number.
pub fn resolve_protocol_version(version_str: &str) -> Result<i32, String> {
    let trimmed = version_str.trim();
    if let Ok(num) = trimmed.parse::<i32>() {
        if (MIN_PROTOCOL..=MAX_PROTOCOL).contains(&num) {
            return Ok(num);
        }
        return Err(format!(
            "不支持配置的协议号 {}（当前仅支持 {}）",
            num, SUPPORTED_RANGE_LABEL
        ));
    }

    match trimmed {
        "1.21.5" => Ok(770),
        "1.21.6" => Ok(771),
        "1.21.7" | "1.21.8" => Ok(772),
        "1.21.9" | "1.21.10" => Ok(773),
        "1.21.11" => Ok(774),
        "26.1" | "26.1.1" | "26.1.2" => Ok(775),
        other => Err(format!(
            "不支持配置的协议版本 {}（当前仅支持 {}）。请在 mcbot 菜单 3 中将 MC_VERSION 设为 {} 或 auto",
            other, SUPPORTED_RANGE_LABEL, DEFAULT_MC_VERSION
        )),
    }
}

pub fn protocol_to_display_version(protocol: i32) -> &'static str {
    match protocol {
        770 => "1.21.5",
        771 => "1.21.6",
        772 => "1.21.8",
        773 => "1.21.10",
        774 => "1.21.11",
        775 => "26.1",
        _ => "unknown",
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PlayS2cIds {
    pub chunk_batch_finished: i32,
    pub cookie_request: i32,
    pub kick_disconnect: i32,
    pub profileless_chat: i32,
    pub keep_alive: i32,
    pub login: i32,
    pub ping: i32,
    pub player_chat: i32,
    pub player_remove: i32,
    pub player_info: i32,
    pub position: i32,
    pub add_resource_pack: i32,
    pub respawn: i32,
    pub combat_kill: i32,
    pub update_health: i32,
    pub held_item_slot: i32,
    pub start_configuration: i32,
    pub system_chat: i32,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct PlayC2sIds {
    pub teleport_confirm: i32,
    pub chat_command: i32,
    pub chat_message: i32,
    pub chunk_batch_received: i32,
    pub client_command: i32,
    pub settings: i32,
    pub configuration_acknowledged: i32,
    pub cookie_response: i32,
    pub custom_payload: i32,
    pub keep_alive: i32,
    pub position: i32,
    pub position_look: i32,
    pub look: i32,
    pub flying: i32,
    pub player_loaded: i32,
    pub pong: i32,
    pub resource_pack_receive: i32,
    pub held_item_slot: i32,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct ProtocolSpec {
    pub protocol: i32,
    pub has_code_of_conduct: bool,
    pub play_s2c: PlayS2cIds,
    pub play_c2s: PlayC2sIds,
}

// Login S2C (identical across 770-775)
pub const LOGIN_S2C_DISCONNECT: i32 = 0x00;
pub const LOGIN_S2C_ENCRYPTION_BEGIN: i32 = 0x01;
pub const LOGIN_S2C_SUCCESS: i32 = 0x02;
pub const LOGIN_S2C_COMPRESS: i32 = 0x03;
pub const LOGIN_S2C_PLUGIN_REQUEST: i32 = 0x04;
pub const LOGIN_S2C_COOKIE_REQUEST: i32 = 0x05;

// Login C2S (identical across 770-775)
pub const LOGIN_C2S_LOGIN_START: i32 = 0x00;
pub const LOGIN_C2S_PLUGIN_RESPONSE: i32 = 0x02;
pub const LOGIN_C2S_LOGIN_ACKNOWLEDGED: i32 = 0x03;
pub const LOGIN_C2S_COOKIE_RESPONSE: i32 = 0x04;

// Configuration S2C (identical across 770-775; 0x13 added in 773+)
pub const CFG_S2C_COOKIE_REQUEST: i32 = 0x00;
#[allow(dead_code)]
pub const CFG_S2C_CUSTOM_PAYLOAD: i32 = 0x01;
pub const CFG_S2C_DISCONNECT: i32 = 0x02;
pub const CFG_S2C_FINISH_CONFIGURATION: i32 = 0x03;
pub const CFG_S2C_KEEP_ALIVE: i32 = 0x04;
pub const CFG_S2C_PING: i32 = 0x05;
pub const CFG_S2C_ADD_RESOURCE_PACK: i32 = 0x09;
pub const CFG_S2C_SELECT_KNOWN_PACKS: i32 = 0x0e;
pub const CFG_S2C_CODE_OF_CONDUCT: i32 = 0x13;

// Configuration C2S (identical across 770-775; 0x09 added in 773+)
pub const CFG_C2S_SETTINGS: i32 = 0x00;
pub const CFG_C2S_COOKIE_RESPONSE: i32 = 0x01;
pub const CFG_C2S_CUSTOM_PAYLOAD: i32 = 0x02;
pub const CFG_C2S_FINISH_CONFIGURATION: i32 = 0x03;
pub const CFG_C2S_KEEP_ALIVE: i32 = 0x04;
pub const CFG_C2S_PONG: i32 = 0x05;
pub const CFG_C2S_RESOURCE_PACK_RECEIVE: i32 = 0x06;
pub const CFG_C2S_SELECT_KNOWN_PACKS: i32 = 0x07;
pub const CFG_C2S_ACCEPT_CODE_OF_CONDUCT: i32 = 0x09;

pub fn protocol_spec(protocol: i32) -> Result<ProtocolSpec, String> {
    match protocol {
        770 => Ok(ProtocolSpec {
            protocol: 770,
            has_code_of_conduct: false,
            play_s2c: PlayS2cIds {
                chunk_batch_finished: 0x0b,
                cookie_request: 0x15,
                kick_disconnect: 0x1c,
                profileless_chat: 0x1d,
                keep_alive: 0x26,
                login: 0x2b,
                ping: 0x36,
                player_chat: 0x3a,
                player_remove: 0x3e,
                player_info: 0x3f,
                position: 0x41,
                add_resource_pack: 0x4a,
                respawn: 0x4b,
                combat_kill: 0x3d,
                update_health: 0x61,
                held_item_slot: 0x62,
                start_configuration: 0x6f,
                system_chat: 0x72,
            },
            play_c2s: PlayC2sIds {
                teleport_confirm: 0x00,
                chat_command: 0x05,
                chat_message: 0x07,
                chunk_batch_received: 0x09,
                client_command: 0x0a,
                settings: 0x0c,
                configuration_acknowledged: 0x0e,
                cookie_response: 0x13,
                custom_payload: 0x14,
                keep_alive: 0x1a,
                position: 0x1c,
                position_look: 0x1d,
                look: 0x1e,
                flying: 0x1f,
                player_loaded: 0x2a,
                pong: 0x2b,
                resource_pack_receive: 0x2f,
                held_item_slot: 0x33,
            },
        }),
        771 | 772 => Ok(ProtocolSpec {
            protocol,
            has_code_of_conduct: false,
            play_s2c: PlayS2cIds {
                chunk_batch_finished: 0x0b,
                cookie_request: 0x15,
                kick_disconnect: 0x1c,
                profileless_chat: 0x1d,
                keep_alive: 0x26,
                login: 0x2b,
                ping: 0x36,
                player_chat: 0x3a,
                player_remove: 0x3e,
                player_info: 0x3f,
                position: 0x41,
                add_resource_pack: 0x4a,
                respawn: 0x4b,
                combat_kill: 0x3d,
                update_health: 0x61,
                held_item_slot: 0x62,
                start_configuration: 0x6f,
                system_chat: 0x72,
            },
            play_c2s: PlayC2sIds {
                teleport_confirm: 0x00,
                chat_command: 0x06,
                chat_message: 0x08,
                chunk_batch_received: 0x0a,
                client_command: 0x0b,
                settings: 0x0d,
                configuration_acknowledged: 0x0f,
                cookie_response: 0x14,
                custom_payload: 0x15,
                keep_alive: 0x1b,
                position: 0x1d,
                position_look: 0x1e,
                look: 0x1f,
                flying: 0x20,
                player_loaded: 0x2b,
                pong: 0x2c,
                resource_pack_receive: 0x30,
                held_item_slot: 0x34,
            },
        }),
        773 | 774 => Ok(ProtocolSpec {
            protocol,
            has_code_of_conduct: true,
            play_s2c: PlayS2cIds {
                chunk_batch_finished: 0x0b,
                cookie_request: 0x15,
                kick_disconnect: 0x20,
                profileless_chat: 0x21,
                keep_alive: 0x2b,
                login: 0x30,
                ping: 0x3b,
                player_chat: 0x3f,
                player_remove: 0x43,
                player_info: 0x44,
                position: 0x46,
                add_resource_pack: 0x4f,
                respawn: 0x50,
                combat_kill: 0x42,
                update_health: 0x66,
                held_item_slot: 0x67,
                start_configuration: 0x74,
                system_chat: 0x77,
            },
            play_c2s: PlayC2sIds {
                teleport_confirm: 0x00,
                chat_command: 0x06,
                chat_message: 0x08,
                chunk_batch_received: 0x0a,
                client_command: 0x0b,
                settings: 0x0d,
                configuration_acknowledged: 0x0f,
                cookie_response: 0x14,
                custom_payload: 0x15,
                keep_alive: 0x1b,
                position: 0x1d,
                position_look: 0x1e,
                look: 0x1f,
                flying: 0x20,
                player_loaded: 0x2b,
                pong: 0x2c,
                resource_pack_receive: 0x30,
                held_item_slot: 0x34,
            },
        }),
        775 => Ok(ProtocolSpec {
            protocol: 775,
            has_code_of_conduct: true,
            play_s2c: PlayS2cIds {
                chunk_batch_finished: 0x0b,
                cookie_request: 0x15,
                kick_disconnect: 0x20,
                profileless_chat: 0x21,
                keep_alive: 0x2c,
                login: 0x31,
                ping: 0x3d,
                player_chat: 0x41,
                player_remove: 0x45,
                player_info: 0x46,
                position: 0x48,
                add_resource_pack: 0x51,
                respawn: 0x52,
                combat_kill: 0x44,
                update_health: 0x68,
                held_item_slot: 0x69,
                start_configuration: 0x76,
                system_chat: 0x79,
            },
            play_c2s: PlayC2sIds {
                teleport_confirm: 0x00,
                chat_command: 0x07,
                chat_message: 0x09,
                chunk_batch_received: 0x0b,
                client_command: 0x0c,
                settings: 0x0e,
                configuration_acknowledged: 0x10,
                cookie_response: 0x15,
                custom_payload: 0x16,
                keep_alive: 0x1c,
                position: 0x1e,
                position_look: 0x1f,
                look: 0x20,
                flying: 0x21,
                player_loaded: 0x2c,
                pong: 0x2d,
                resource_pack_receive: 0x31,
                held_item_slot: 0x35,
            },
        }),
        other => Err(format!(
            "不支持该服务器协议版本 {}（当前仅支持 {}）。请在 mcbot 菜单 3 中将 MC_VERSION 设为 {} 或其他受支持版本",
            other, SUPPORTED_RANGE_LABEL, DEFAULT_MC_VERSION
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_offline_uuid() {
        // Java UUID.nameUUIDFromBytes("OfflinePlayer:Steve".getBytes(UTF_8))
        let u = offline_uuid("Steve");
        assert_eq!(u.to_string(), "5627dd98-e6be-3c21-b8a8-e92344183641");
    }

    #[test]
    fn test_protocol_range() {
        for p in 770..=775 {
            assert!(protocol_spec(p).is_ok());
        }
        assert!(protocol_spec(769).is_err());
        assert!(protocol_spec(776).is_err());
        assert_eq!(resolve_protocol_version("1.21.5").unwrap(), 770);
        assert_eq!(resolve_protocol_version("1.21.6").unwrap(), 771);
        assert_eq!(resolve_protocol_version("1.21.8").unwrap(), 772);
        assert_eq!(resolve_protocol_version("1.21.10").unwrap(), 773);
        assert_eq!(resolve_protocol_version("1.21.11").unwrap(), 774);
        assert_eq!(resolve_protocol_version("26.1").unwrap(), 775);
        assert!(resolve_protocol_version("1.21.4").is_err());
    }
}
