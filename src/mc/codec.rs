use anyhow::{bail, Result};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde_json::{Map, Value};
use std::io::{Read, Write};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

pub const MAX_PACKET_SIZE: usize = 8 * 1024 * 1024; // 8 MiB safety cap

pub struct PacketWriter {
    buf: Vec<u8>,
}

impl PacketWriter {
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(64),
        }
    }

    pub fn with_id(packet_id: i32) -> Self {
        let mut w = Self::new();
        w.write_varint(packet_id);
        w
    }

    pub fn write_varint(&mut self, value: i32) {
        let mut v = value as u32;
        loop {
            if (v & !0x7f) == 0 {
                self.buf.push(v as u8);
                return;
            }
            self.buf.push(((v & 0x7f) | 0x80) as u8);
            v >>= 7;
        }
    }

    pub fn write_bool(&mut self, value: bool) {
        self.buf.push(if value { 1 } else { 0 });
    }

    pub fn write_u8(&mut self, value: u8) {
        self.buf.push(value);
    }

    pub fn write_i8(&mut self, value: i8) {
        self.buf.push(value as u8);
    }

    pub fn write_u16(&mut self, value: u16) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_i32(&mut self, value: i32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_i64(&mut self, value: i64) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_f32(&mut self, value: f32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_f64(&mut self, value: f64) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn write_string(&mut self, s: &str) {
        self.write_varint(s.len() as i32);
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub fn write_uuid(&mut self, uuid: Uuid) {
        self.buf.extend_from_slice(uuid.as_bytes());
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

pub struct PacketReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> PacketReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        if self.pos + len > self.data.len() {
            bail!(
                "unexpected EOF: need {} bytes, have {}",
                len,
                self.remaining()
            );
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    pub fn skip(&mut self, len: usize) -> Result<()> {
        let _ = self.read_bytes(len)?;
        Ok(())
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    pub fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_bool(&mut self) -> Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_u32(&mut self) -> Result<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i64(&mut self) -> Result<i64> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_f64(&mut self) -> Result<f64> {
        let b = self.read_bytes(8)?;
        Ok(f64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub fn read_varint(&mut self) -> Result<i32> {
        let mut num_read = 0u32;
        let mut result = 0u32;
        loop {
            let byte = self.read_u8()?;
            if num_read == 5 { bail!("VarInt too big"); }
            result |= ((byte & 0x7f) as u32) << (7 * num_read);
            num_read += 1;

            if (byte & 0x80) == 0 {
                return Ok(result as i32);
            }
        }
    }

    pub fn read_string(&mut self) -> Result<String> {
        let len = self.read_varint()?;
        if len < 0 || (len as usize) > 1_048_576 {
            bail!("invalid string length: {}", len);
        }
        let bytes = self.read_bytes(len as usize)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn read_uuid(&mut self) -> Result<Uuid> {
        let b = self.read_bytes(16)?;
        let mut arr = [0u8; 16];
        arr.copy_from_slice(b);
        Ok(Uuid::from_bytes(arr))
    }

    pub fn read_byte_array(&mut self) -> Result<Vec<u8>> {
        let len = self.read_varint()?;
        if len < 0 || (len as usize) > MAX_PACKET_SIZE {
            bail!("invalid byte array length: {}", len);
        }
        Ok(self.read_bytes(len as usize)?.to_vec())
    }

    /// Decode a network-format (nameless root, 1.20.2+) NBT tag into a `serde_json::Value`.
    pub fn read_anonymous_nbt(&mut self) -> Result<Value> {
        let tag_type = self.read_u8()?;
        if tag_type == 0 {
            return Ok(Value::Null);
        }
        self.read_nbt_payload(tag_type, 0)
    }

    fn read_nbt_string(&mut self) -> Result<String> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_nbt_payload(&mut self, tag_type: u8, depth: usize) -> Result<Value> {
        if depth > 64 {
            bail!("NBT nesting depth exceeded");
        }
        match tag_type {
            0 => Ok(Value::Null),
            1 => Ok(Value::from(self.read_i8()?)),
            2 => Ok(Value::from(self.read_i16()?)),
            3 => Ok(Value::from(self.read_i32()?)),
            4 => Ok(Value::from(self.read_i64()?)),
            5 => Ok(Value::from(self.read_f32()?)),
            6 => Ok(Value::from(self.read_f64()?)),
            7 => {
                let len = self.read_i32()?;
                if len < 0 || (len as usize) > MAX_PACKET_SIZE {
                    bail!("invalid NBT byte array len {}", len);
                }
                self.skip(len as usize)?;
                Ok(Value::Array(Vec::new()))
            }
            8 => Ok(Value::String(self.read_nbt_string()?)),
            9 => {
                let elem_type = self.read_u8()?;
                let len = self.read_i32()?;
                if len < 0 || (len as usize) > 65536 {
                    bail!("invalid NBT list len {}", len);
                }
                let mut arr = Vec::with_capacity((len as usize).min(64));
                for _ in 0..len {
                    arr.push(self.read_nbt_payload(elem_type, depth + 1)?);
                }
                Ok(Value::Array(arr))
            }
            10 => {
                let mut map = Map::new();
                loop {
                    let child_type = self.read_u8()?;
                    if child_type == 0 {
                        break;
                    }
                    let key = self.read_nbt_string()?;
                    let val = self.read_nbt_payload(child_type, depth + 1)?;
                    map.insert(key, val);
                }
                Ok(Value::Object(map))
            }
            11 => {
                let len = self.read_i32()?;
                if len < 0 || (len as usize) > 1_048_576 {
                    bail!("invalid NBT int array len {}", len);
                }
                self.skip((len as usize) * 4)?;
                Ok(Value::Array(Vec::new()))
            }
            12 => {
                let len = self.read_i32()?;
                if len < 0 || (len as usize) > 1_048_576 {
                    bail!("invalid NBT long array len {}", len);
                }
                self.skip((len as usize) * 8)?;
                Ok(Value::Array(Vec::new()))
            }
            other => bail!("unknown NBT tag type {}", other),
        }
    }
}

/// Extract plain text from a Minecraft Text Component (JSON or decoded NBT Value).
pub fn extract_chat_text(node: &Value) -> String {
    extract_chat_text_inner(node, 0)
}

fn extract_chat_text_inner(node: &Value, depth: usize) -> String {
    if depth > 24 {
        return String::new();
    }
    match node {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(arr) => {
            let mut out = String::new();
            for item in arr {
                out.push_str(&extract_chat_text_inner(item, depth + 1));
            }
            out
        }
        Value::Object(map) => {
            let mut text = String::new();
            if let Some(v) = map.get("text") {
                text.push_str(&extract_chat_text_inner(v, depth + 1));
            } else if let Some(v) = map.get("") {
                text.push_str(&extract_chat_text_inner(v, depth + 1));
            } else if let Some(v) = map.get("translate") {
                let key = extract_chat_text_inner(v, depth + 1);
                let fallback = map
                    .get("fallback")
                    .map(|fb| extract_chat_text_inner(fb, depth + 1));
                let with_args: Vec<String> = match map.get("with") {
                    Some(Value::Array(arr)) => arr
                        .iter()
                        .map(|item| extract_chat_text_inner(item, depth + 1))
                        .collect(),
                    Some(other) => vec![extract_chat_text_inner(other, depth + 1)],
                    None => Vec::new(),
                };
                text.push_str(&format_translation(&key, fallback.as_deref(), &with_args));
            } else if let Some(v) = map.get("fallback") {
                text.push_str(&extract_chat_text_inner(v, depth + 1));
            }
            if let Some(extra) = map.get("extra") {
                text.push_str(&extract_chat_text_inner(extra, depth + 1));
            }
            text
        }
    }
}

fn substitute_mc_placeholders(template: &str, args: &[String]) -> Option<String> {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    let mut next_arg = 0usize;
    let mut matched = false;

    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'%' {
                out.push('%');
                i += 2;
                matched = true;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b's' {
                if let Some(arg) = args.get(next_arg) {
                    out.push_str(arg);
                    next_arg += 1;
                    i += 2;
                    matched = true;
                    continue;
                }
            }
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j + 1 < bytes.len() && bytes[j] == b'$' && bytes[j + 1] == b's' {
                if let Ok(pos) = template[i + 1..j].parse::<usize>() {
                    if let Some(arg) = pos.checked_sub(1).and_then(|idx| args.get(idx)) {
                        out.push_str(arg);
                        i = j + 2;
                        matched = true;
                        continue;
                    }
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    if matched {
        Some(out)
    } else {
        None
    }
}

fn format_translation(key: &str, fallback: Option<&str>, args: &[String]) -> String {
    match key {
        "chat.type.text" if args.len() >= 2 => format!("<{}> {}", args[0], args[1]),
        "chat.type.announcement" if args.len() >= 2 => format!("[{}] {}", args[0], args[1]),
        "chat.type.emote" if args.len() >= 2 => format!("* {} {}", args[0], args[1]),
        "commands.message.display.incoming" if args.len() >= 2 => {
            format!("{} whispers to you: {}", args[0], args[1])
        }
        "commands.message.display.outgoing" if args.len() >= 2 => {
            format!("You whisper to {}: {}", args[0], args[1])
        }
        "multiplayer.player.joined" if !args.is_empty() => {
            format!("{} joined the game", args[0])
        }
        "multiplayer.player.left" if !args.is_empty() => {
            format!("{} left the game", args[0])
        }
        _ => {
            if let Some(fb) = fallback {
                substitute_mc_placeholders(fb, args).unwrap_or_else(|| fb.to_string())
            } else if let Some(formatted) = substitute_mc_placeholders(key, args) {
                formatted
            } else if args.is_empty() {
                key.to_string()
            } else {
                format!("{} ({})", key, args.join(", "))
            }
        }
    }
}

pub fn strip_mc_formatting(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}


#[derive(Default)]
pub struct PacketBuffer {
    ready: bool,
    prefix: u32,
    shift: u32,
    filled: usize,
    frame: Vec<u8>,
    decoded: Vec<u8>,
}

impl PacketBuffer {
    // Progress survives cancellation when the command branch wins select!.
    pub async fn read<'a, R: AsyncRead + Unpin>(
        &'a mut self, reader: &mut R, compression: Option<i32>,
    ) -> Result<(i32, &'a [u8])> {
        if self.ready {
            self.frame.clear();
            self.decoded.clear();
            self.frame.shrink_to(256 * 1024);
            self.decoded.shrink_to(256 * 1024);
            self.ready = false;
        }
        while self.frame.is_empty() {
            let byte = reader.read_u8().await?;
            if self.shift == 28 && byte > 7 { bail!("invalid frame length"); }
            self.prefix |= u32::from(byte & 127) << self.shift;
            self.shift += 7;
            if byte < 128 {
                let len = self.prefix as usize;
                if len == 0 || len > MAX_PACKET_SIZE { bail!("invalid packet length: {}", len); }
                self.frame.resize(len, 0);
                self.prefix = 0;
                self.shift = 0;
            }
        }
        while self.filled < self.frame.len() {
            let n = reader.read(&mut self.frame[self.filled..]).await?;
            if n == 0 { bail!("unexpected end of file in packet"); }
            self.filled += n;
        }
        self.filled = 0;
        self.ready = true;
        let payload = if compression.is_some() {
            let mut r = PacketReader::new(&self.frame);
            let len = r.read_varint()? as usize;
            if len > MAX_PACKET_SIZE { bail!("invalid decompressed length"); }
            if len == 0 {
                &self.frame[r.pos..]
            } else {
                self.decoded.clear();
                ZlibDecoder::new(&self.frame[r.pos..]).take(len as u64 + 1)
                    .read_to_end(&mut self.decoded)?;
                if self.decoded.len() != len { bail!("decompressed length mismatch"); }
                &self.decoded[..]
            }
        } else { &self.frame[..] };
        let mut pr = PacketReader::new(payload);
        let id = pr.read_varint()?;
        Ok((id, &payload[pr.pos..]))
    }
}

pub async fn read_raw_packet<R: AsyncRead + Unpin>(
    reader: &mut R, compression: Option<i32>,
) -> Result<(i32, Vec<u8>)> {
    let mut packets = PacketBuffer::default();
    let (id, body) = packets.read(reader, compression).await?;
    Ok((id, body.to_vec()))
}

pub async fn write_raw_packet<W: AsyncWrite + Unpin>(
    writer: &mut W,
    packet_bytes: &[u8],
    compression_threshold: Option<i32>,
) -> Result<()> {
    let frame = if let Some(threshold) = compression_threshold {
        if threshold >= 0 && packet_bytes.len() >= threshold as usize {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(packet_bytes)?;
            let compressed = encoder.finish()?;
            let mut inner = PacketWriter::new();
            inner.write_varint(packet_bytes.len() as i32);
            inner.write_bytes(&compressed);
            inner.into_bytes()
        } else {
            let mut inner = PacketWriter::new();
            inner.write_varint(0);
            inner.write_bytes(packet_bytes);
            inner.into_bytes()
        }
    } else {
        packet_bytes.to_vec()
    };

    let mut out = PacketWriter::new();
    out.write_varint(frame.len() as i32);
    out.write_bytes(&frame);
    writer.write_all(&out.into_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_varint_roundtrip() {
        for &v in &[0, 1, 127, 128, 255, 770, 775, 25565, 2_097_151, -1] {
            let mut w = PacketWriter::new();
            w.write_varint(v);
            let bytes = w.into_bytes();
            let mut r = PacketReader::new(&bytes);
            assert_eq!(r.read_varint().unwrap(), v);
            assert_eq!(r.remaining(), 0);
        }
    }

    #[test]
    fn test_anonymous_nbt_compound_and_chat() {
        let mut buf = Vec::new();
        buf.push(10); // TAG_Compound
        buf.push(8); // TAG_String
        buf.extend_from_slice(&4u16.to_be_bytes());
        buf.extend_from_slice(b"text");
        buf.extend_from_slice(&5u16.to_be_bytes());
        buf.extend_from_slice(b"hello");
        buf.push(9); // TAG_List
        buf.extend_from_slice(&5u16.to_be_bytes());
        buf.extend_from_slice(b"extra");
        buf.push(10); // element type = TAG_Compound
        buf.extend_from_slice(&1i32.to_be_bytes());
        buf.push(8);
        buf.extend_from_slice(&4u16.to_be_bytes());
        buf.extend_from_slice(b"text");
        buf.extend_from_slice(&6u16.to_be_bytes());
        buf.extend_from_slice(b" world");
        buf.push(0); // end inner compound
        buf.push(0); // end root compound

        let mut r = PacketReader::new(&buf);
        let val = r.read_anonymous_nbt().unwrap();
        assert_eq!(extract_chat_text(&val), "hello world");
    }

    #[test]
    fn test_translation_placeholders_and_fallback() {
        let single = serde_json::json!({
            "translate": "%s",
            "with": ["[生存] [传奇] <CY520> 我想去玩一个好玩的"]
        });
        assert_eq!(
            extract_chat_text(&single),
            "[生存] [传奇] <CY520> 我想去玩一个好玩的"
        );

        let positional = serde_json::json!({
            "translate": "[%2$s] <%1$s> %3$s (100%%)",
            "with": ["TUANTUAN", "生存", "现在下达一个命令"]
        });
        assert_eq!(
            extract_chat_text(&positional),
            "[生存] <TUANTUAN> 现在下达一个命令 (100%)"
        );

        let with_fallback = serde_json::json!({
            "translate": "custom.server.chat",
            "fallback": "<%s> %s",
            "with": ["CY520", "需要极致的工作"]
        });
        assert_eq!(extract_chat_text(&with_fallback), "<CY520> 需要极致的工作");

        let unknown_key = serde_json::json!({
            "translate": "custom.unknown.key",
            "with": ["arg1", "arg2"]
        });
        assert_eq!(
            extract_chat_text(&unknown_key),
            "custom.unknown.key (arg1, arg2)"
        );
    }

    #[test]
    fn test_translation_nested_components_and_extra() {
        let component = serde_json::json!({
            "translate": "<%s> %s",
            "with": [
                {"text": "玩家", "extra": [{"text": "甲"}]},
                {"translate": "%s", "with": [{"text": "中文消息🙂"}]}
            ],
            "extra": [{"text": "！"}]
        });
        assert_eq!(extract_chat_text(&component), "<玩家甲> 中文消息🙂！");
    }

    #[test]
    fn test_translation_placeholder_edge_cases() {
        let args = vec!["甲".to_string(), "乙".to_string()];
        assert_eq!(
            substitute_mc_placeholders("%2$s / %s / %1$s / %s", &args).as_deref(),
            Some("乙 / 甲 / 甲 / 乙")
        );
        assert_eq!(
            substitute_mc_placeholders("%s %s %s", &args).as_deref(),
            Some("甲 乙 %s")
        );
        assert_eq!(
            substitute_mc_placeholders("100%% 中文", &[]).as_deref(),
            Some("100% 中文")
        );
        for template in ["%", "%0$s", "%99$s", "%999999999999999999999999999999$s", "%d", "中文"] {
            assert_eq!(substitute_mc_placeholders(template, &args), None);
        }
    }

    #[test]
    fn test_translation_known_key_and_plain_fallback() {
        let vanilla = serde_json::json!({
            "translate": "chat.type.text",
            "with": ["CY520", "原版聊天"]
        });
        assert_eq!(extract_chat_text(&vanilla), "<CY520> 原版聊天");
        let fallback = serde_json::json!({
            "translate": "server.notice",
            "fallback": "服务器公告"
        });
        assert_eq!(extract_chat_text(&fallback), "服务器公告");
        assert_eq!(extract_chat_text(&serde_json::json!({"fallback": "纯文本"})), "纯文本");
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    #[tokio::test]
    async fn cancelled_prefix_and_payload_resume() {
        let (mut tx, mut rx) = tokio::io::duplex(256);
        let mut buf = PacketBuffer::default();
        for part in [&[0x80u8][..], &[1, 42, 7][..]] {
            tx.write_all(part).await.unwrap();
            assert!(futures_util::poll!(Box::pin(buf.read(&mut rx, None))).is_pending());
        }
        tx.write_all(&[7; 126]).await.unwrap();
        tx.write_all(&[1, 9]).await.unwrap();
        assert_eq!(buf.read(&mut rx, None).await.unwrap(), (42, &[7;127][..]));
        assert_eq!(buf.read(&mut rx, None).await.unwrap(), (9, &[][..]));
    }

    #[tokio::test]
    async fn compressed_and_plain_frames() {
        let (mut tx, mut rx) = tokio::io::duplex(512);
        let mut buf = PacketBuffer::default();
        for threshold in [Some(1), Some(100), None] {
            write_raw_packet(&mut tx, &[5,6,7], threshold).await.unwrap();
            assert_eq!(buf.read(&mut rx, threshold).await.unwrap(), (5, &[6,7][..]));
        }
        assert!(buf.read(&mut &[255u8;6][..], None).await.is_err());
    }
}
