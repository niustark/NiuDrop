// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Protocol behaviour independently reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) Python runtime/probe scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! SoftBus framing, share-protocol TLV codec and payload envelopes.

use aes_gcm::{
    aead::{generic_array::typenum::U16, AeadInPlace, KeyInit, Payload},
    aes::Aes256,
    Aes128Gcm, Aes256Gcm, AesGcm,
};
use rand::RngCore;
use serde_json::Value;
use std::{io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

/// Frame marker used by all SoftBus message frames.
pub const MAGIC: u32 = 0xBABE_FACE;
/// Fixed outer frame header size in bytes.
pub const HEADER: usize = 24;
/// Maximum accepted payload for a framed message.
const PAYLOAD_CAP: u32 = 65_536;
/// Maximum number of TLV records accepted in one message.
const FIELD_CAP: usize = 32;

type Tag16Gcm = AesGcm<Aes256, U16>;

pub fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes
}

/// Compact JSON with every non-ASCII scalar escaped as UTF-16 `\uXXXX`.
pub fn json(value: &Value) -> Vec<u8> {
    let compact = value.to_string();
    let mut encoded = String::with_capacity(compact.len());
    for ch in compact.chars() {
        if ch.is_ascii() {
            encoded.push(ch);
        } else {
            let mut pair = [0u16; 2];
            for unit in ch.encode_utf16(&mut pair) {
                encoded.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    encoded.into_bytes()
}

/// Decode a JSON object, ignoring trailing NUL bytes added by C-style peers.
pub fn parse_json(data: &[u8]) -> io::Result<Value> {
    let trimmed = match data.iter().rposition(|byte| *byte != 0) {
        Some(last) => &data[..=last],
        None => &[],
    };
    let parsed: Value = serde_json::from_slice(trimmed)?;
    if parsed.is_object() {
        Ok(parsed)
    } else {
        Err(bad("JSON payload is not an object"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub magic: u32,
    pub module: u32,
    pub sequence: u64,
    pub flags: u32,
}

impl Header {
    pub fn new(module: u32, sequence: u64) -> Self {
        Self {
            magic: MAGIC,
            module,
            sequence,
            flags: 0,
        }
    }

    pub fn pack(&self, payload: &[u8]) -> Vec<u8> {
        let mut packet = Vec::with_capacity(HEADER + payload.len());
        packet.extend_from_slice(&self.magic.to_le_bytes());
        packet.extend_from_slice(&self.module.to_le_bytes());
        packet.extend_from_slice(&self.sequence.to_le_bytes());
        packet.extend_from_slice(&self.flags.to_le_bytes());
        packet.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        packet.extend_from_slice(payload);
        packet
    }

    fn decode(raw: [u8; HEADER]) -> io::Result<(Self, u32)> {
        let read_u32 = |at: usize| {
            u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]])
        };
        let mut seq = [0u8; 8];
        seq.copy_from_slice(&raw[8..16]);
        let header = Self {
            magic: read_u32(0),
            module: read_u32(4),
            sequence: u64::from_le_bytes(seq),
            flags: read_u32(16),
        };
        Ok((header, read_u32(20)))
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub header: Header,
    pub payload: Vec<u8>,
}

pub async fn read_frame<R: AsyncRead + Unpin>(stream: &mut R, wait: Duration) -> io::Result<Frame> {
    let exchange = async {
        let mut raw = [0u8; HEADER];
        stream.read_exact(&mut raw).await?;
        let (header, length) = Header::decode(raw)?;
        if header.magic != MAGIC || length > PAYLOAD_CAP {
            return Err(bad("frame header rejected"));
        }
        let mut payload = vec![0u8; length as usize];
        stream.read_exact(&mut payload).await?;
        Ok(Frame { header, payload })
    };
    match timeout(wait, exchange).await {
        Ok(result) => result,
        Err(_) => Err(io::ErrorKind::TimedOut.into()),
    }
}

pub async fn write<W: AsyncWrite + Unpin>(stream: &mut W, data: &[u8]) -> io::Result<()> {
    match timeout(Duration::from_secs(10), stream.write_all(data)).await {
        Ok(result) => result,
        Err(_) => Err(io::ErrorKind::TimedOut.into()),
    }
}

/// Encode an unsigned integer in 7-bit groups, least significant group first.
/// The final byte has its high bit set (the inverse of protobuf's layout).
pub fn varint(mut value: usize) -> Vec<u8> {
    assert!(value < (1 << 28), "varint out of range");
    let mut bytes = Vec::with_capacity(4);
    loop {
        let low = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            bytes.push(low | 0x80);
            return bytes;
        }
        bytes.push(low);
    }
}

fn take_varint(cursor: &mut &[u8]) -> io::Result<usize> {
    let mut result = 0usize;
    for group in 0..4 {
        let Some((&byte, tail)) = cursor.split_first() else {
            return Err(bad("varint ends prematurely"));
        };
        *cursor = tail;
        result |= usize::from(byte & 0x7f) << (group * 7);
        if byte >= 0x80 {
            return Ok(result);
        }
    }
    Err(bad("varint exceeds four groups"))
}

fn take_blob<'a>(cursor: &mut &'a [u8]) -> io::Result<&'a [u8]> {
    let length = take_varint(cursor)?;
    if length > cursor.len() {
        return Err(bad("field length exceeds input"));
    }
    let (blob, tail) = cursor.split_at(length);
    *cursor = tail;
    Ok(blob)
}

pub fn tlv(tag: usize, value: &[u8]) -> Vec<u8> {
    let mut record = varint(tag);
    record.extend_from_slice(&varint(value.len()));
    record.extend_from_slice(value);
    record
}

pub fn tlvs(mut data: &[u8]) -> io::Result<Vec<(usize, &[u8])>> {
    let mut fields = Vec::new();
    while !data.is_empty() {
        if fields.len() == FIELD_CAP {
            return Err(bad("too many TLV records"));
        }
        let tag = take_varint(&mut data)?;
        let value = take_blob(&mut data)?;
        fields.push((tag, value));
    }
    Ok(fields)
}

pub fn unwrap(data: &[u8], tag: usize) -> io::Result<&[u8]> {
    let fields = tlvs(data)?;
    match fields.as_slice() {
        [(actual, value)] if *actual == tag => Ok(value),
        _ => Err(bad("unexpected TLV tag")),
    }
}

pub fn field<'a>(fields: &[(usize, &'a [u8])], tag: usize) -> Option<&'a [u8]> {
    fields.iter().find_map(|(key, value)| (*key == tag).then_some(*value))
}

pub const PLAIN: u8 = 0;
pub const AES: u8 = 2;
pub const RSA: u8 = 3;

pub fn envelope(device_hash: &[u8; 16], mode: u8, metadata: &[u8], body: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(20 + metadata.len() + body.len());
    packet.extend_from_slice(device_hash);
    packet.extend_from_slice(&[0x81, 0xe5, 0x80 | mode]);
    packet.extend_from_slice(&varint(metadata.len()));
    packet.extend_from_slice(metadata);
    packet.extend_from_slice(&varint(body.len()));
    packet.extend_from_slice(body);
    packet
}

pub struct Envelope<'a> {
    pub mode: u8,
    pub metadata: &'a [u8],
    pub body: &'a [u8],
}

pub fn open_envelope(payload: &[u8]) -> io::Result<Envelope<'_>> {
    if payload.len() < 16 {
        return Err(bad("envelope shorter than device hash"));
    }
    let mut cursor = &payload[16..];
    let version = take_varint(&mut cursor)?;
    let protocol = take_varint(&mut cursor)?;
    if version != 1 || protocol != 101 {
        return Err(bad("unknown envelope version"));
    }
    let mode = u8::try_from(take_varint(&mut cursor)?).map_err(|_| bad("invalid envelope mode"))?;
    let metadata = take_blob(&mut cursor)?;
    let body = take_blob(&mut cursor)?;
    if !cursor.is_empty() {
        return Err(bad("trailing bytes after envelope"));
    }
    Ok(Envelope {
        mode,
        metadata,
        body,
    })
}

pub type Key = [u8; 32];

fn encrypt_gcm<C>(key: &[u8], nonce: &[u8], aad: &[u8], plain: &[u8]) -> Vec<u8>
where
    C: KeyInit + AeadInPlace,
{
    let mut buffer = plain.to_vec();
    let cipher = C::new_from_slice(key).expect("GCM key length");
    cipher
        .encrypt_in_place(nonce.into(), aad, &mut buffer)
        .expect("GCM encryption");
    buffer
}

fn decrypt_gcm<C>(key: &[u8], nonce: &[u8], aad: &[u8], sealed: &[u8]) -> io::Result<Vec<u8>>
where
    C: KeyInit + aes_gcm::aead::Aead,
{
    let cipher = C::new_from_slice(key).expect("GCM key length");
    cipher
        .decrypt(nonce.into(), Payload { msg: sealed, aad })
        .map_err(|_| bad("GCM authentication failure"))
}

/// Application messages carry a 16-byte nonce.
pub fn seal16(key: &Key, nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    encrypt_gcm::<Tag16Gcm>(key, nonce, b"", data)
}

pub fn open16(key: &Key, nonce: &[u8; 16], data: &[u8]) -> io::Result<Vec<u8>> {
    decrypt_gcm::<Tag16Gcm>(key, nonce, b"", data)
}

/// Channel messages: the 12-byte nonce comes first.
pub fn seal12(key: &Key, nonce: [u8; 12], data: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(12 + data.len() + 16);
    packet.extend_from_slice(&nonce);
    packet.extend_from_slice(&encrypt_gcm::<Aes256Gcm>(key, &nonce, b"", data));
    packet
}

pub fn open12(key: &Key, data: &[u8]) -> io::Result<Vec<u8>> {
    if data.len() < 12 {
        return Err(bad("channel frame missing nonce"));
    }
    let (nonce, sealed) = data.split_at(12);
    decrypt_gcm::<Aes256Gcm>(key, nonce, b"", sealed)
}

/// DFile uses the first half of its key and puts the nonce last.
pub fn seal_dfile(key: &Key, data: &[u8]) -> Vec<u8> {
    let nonce = random::<12>();
    let aad = [b'A'; 64];
    let mut packet = encrypt_gcm::<Aes128Gcm>(&key[..16], &nonce, &aad, data);
    packet.extend_from_slice(&nonce);
    packet
}

pub fn open_dfile(key: &Key, data: &[u8]) -> io::Result<Vec<u8>> {
    if data.len() < 12 {
        return Err(bad("DFile frame missing nonce"));
    }
    let (sealed, nonce) = data.split_at(data.len() - 12);
    let aad = [b'A'; 64];
    decrypt_gcm::<Aes128Gcm>(&key[..16], nonce, &aad, sealed)
}

#[derive(Clone)]
pub struct Session {
    pub device_hash: [u8; 16],
    pub key: Key,
}

impl Session {
    pub fn message(&self, body: &[u8]) -> Vec<u8> {
        let nonce = random::<16>();
        let sealed = seal16(&self.key, &nonce, body);
        envelope(&self.device_hash, AES, &tlv(1, &nonce), &sealed)
    }

    pub fn open_message(&self, payload: &[u8]) -> io::Result<Vec<u8>> {
        let outer = open_envelope(payload)?;
        if outer.mode != AES {
            return Err(bad("message envelope is not AES protected"));
        }
        let nonce = unwrap(outer.metadata, 1)?;
        if nonce.len() == 16 {
            let mut fixed = [0u8; 16];
            fixed.copy_from_slice(nonce);
            return open16(&self.key, &fixed, outer.body);
        }
        if nonce.len() == 12 {
            let mut joined = Vec::with_capacity(12 + outer.body.len());
            joined.extend_from_slice(nonce);
            joined.extend_from_slice(outer.body);
            return open12(&self.key, &joined);
        }
        Err(bad("message nonce has unsupported length"))
    }

    pub fn app(&self, body: &[u8], sequence: u64) -> Vec<u8> {
        Header::new(9, sequence).pack(&self.message(body))
    }

    pub fn inner(&self, header: Header, plain: &[u8]) -> Vec<u8> {
        header.pack(&seal12(&self.key, random(), plain))
    }

    pub fn channel(&self, header: Header, plain: &[u8], sequence: u64) -> Vec<u8> {
        Header::new(21, sequence).pack(&self.inner(header, plain))
    }

    pub fn open_inner(&self, data: &[u8]) -> io::Result<(Header, Vec<u8>)> {
        if data.len() < HEADER {
            return Err(bad("channel frame shorter than header"));
        }
        let mut raw = [0u8; HEADER];
        raw.copy_from_slice(&data[..HEADER]);
        let (header, declared) = Header::decode(raw)?;
        if declared as usize != data.len() - HEADER {
            return Err(bad("channel frame length mismatch"));
        }
        let plain = open12(&self.key, &data[HEADER..])?;
        Ok((header, plain))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_uses_marked_final_byte() {
        for (value, expected) in [
            (0usize, vec![0x80]),
            (101, vec![0xe5]),
            (127, vec![0xff]),
            (300, vec![0x2c, 0x82]),
        ] {
            assert_eq!(varint(value), expected, "value {value}");
            let mut slice: &[u8] = &expected;
            assert_eq!(take_varint(&mut slice).unwrap(), value);
            assert!(slice.is_empty());
        }
        assert!(take_varint(&mut &[1, 2, 3, 4, 0x85][..]).is_err());
        assert!(tlvs(&[0x81, 0x85, 1]).is_err());
    }

    #[test]
    fn encrypted_messages_detect_tampering() {
        let session = Session {
            device_hash: *b"0123456789ABCDEF",
            key: [7; 32],
        };
        let mut packet = session.message(b"hello");
        assert_eq!(session.open_message(&packet).unwrap(), b"hello");
        *packet.last_mut().unwrap() ^= 0x40;
        assert!(session.open_message(&packet).is_err());
        let inner = session.inner(Header::new(6, 9), b"x");
        let (header, plain) = session.open_inner(&inner).unwrap();
        assert_eq!((header, plain.as_slice()), (Header::new(6, 9), &b"x"[..]));
    }

    #[test]
    fn json_encodes_non_ascii_as_utf16_escapes() {
        let value = serde_json::json!({"a":"中😀"});
        assert_eq!(json(&value), br#"{"a":"\u4e2d\ud83d\ude00"}"#);
        assert_eq!(parse_json(b"{\"a\":1}\0").unwrap()["a"], 1);
        assert!(parse_json(b"[]").is_err());
    }
}