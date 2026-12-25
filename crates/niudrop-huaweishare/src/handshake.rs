// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Session handshake and file-offer records reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) auth/transfer probe scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! Establishing the shared session key and building file-share control messages.

use crate::{
    files::Outgoing,
    identity::{encrypt, peer_key, Identity},
    wire::{
        bad, envelope, field, json, open12, open16, open_envelope, parse_json, random, read_frame,
        seal12, seal16, tlv, tlvs, unwrap, write, Frame, Header, Session, MAGIC, PLAIN, RSA,
    },
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io, net::Ipv4Addr, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    net::TcpStream,
};

const WAIT: Duration = Duration::from_secs(8);
pub const PACKAGE: &str = "ohos.InterConnection.iShare";
const SESSION_BUS: &str = "IShareEcologyAuthSession";
const MODULE_SESSION: u32 = 8;
const MODULE_APP: u32 = 9;

fn nul_terminated(document: Value) -> Vec<u8> {
    let mut bytes = json(&document);
    bytes.push(0);
    bytes
}

/// An object as SoftBus sends it: a C string.
pub fn object(value: Value) -> Vec<u8> {
    nul_terminated(value)
}

fn open_request(device_id: &str) -> Vec<u8> {
    object(json!({
        "CODE": 4,
        "DEVICE_ID": device_id,
        "PEER_NETWORK_ID": device_id,
        "PKG_NAME": PACKAGE,
        "SRC_BUS_NAME": SESSION_BUS,
        "DST_BUS_NAME": SESSION_BUS,
        "REQ_ID": "0",
        "API_VERSION": 2,
        "MTU_SIZE": 39968,
        "ROUTE_TYPE": 2,
    }))
}

struct AppFrame<'a> {
    device_hash: &'a [u8; 16],
}

impl AppFrame<'_> {
    fn packet(&self, mode: u8, metadata: &[u8], body: &[u8], sequence: u64) -> Vec<u8> {
        let payload = envelope(self.device_hash, mode, metadata, body);
        Header::new(MODULE_APP, sequence).pack(&payload)
    }

    fn check<'a>(&self, frame: &'a Frame, expected_mode: u8) -> io::Result<&'a [u8]> {
        if frame.header.module != MODULE_APP {
            return Err(bad("handshake frame arrived on unexpected module"));
        }
        let opened = open_envelope(&frame.payload)?;
        if opened.mode != expected_mode {
            return Err(bad("handshake frame used unexpected protection"));
        }
        Ok(opened.body)
    }
}

fn is_busy_reply(fields: &[(usize, &[u8])]) -> bool {
    fields.iter().any(|(_, value)| {
        value
            .to_ascii_lowercase()
            .windows(4)
            .any(|window| window == b"busy")
    })
}

/// The sender's half.
pub async fn connect(stream: &mut TcpStream, me: &Identity) -> io::Result<Session> {
    let device_hash = me.device_hash();
    let app = AppFrame {
        device_hash: &device_hash,
    };

    let hello = Header::new(MODULE_SESSION, 1).pack(&open_request(&me.sender_id()));
    write(stream, &hello).await?;
    let answer = read_frame(stream, WAIT).await?;
    if answer.header.module != MODULE_SESSION
        || answer.header.flags != 1
        || parse_json(&answer.payload)?["CODE"] != 4
    {
        return Err(bad("session open was not accepted by peer"));
    }

    let client_tags: [(usize, &[u8]); 4] = [(1, b"1"), (2, b"1.0.0"), (3, b"15.0"), (4, b"AMD64")];
    let mut client_info = Vec::new();
    for (tag, value) in client_tags {
        client_info.extend_from_slice(&tlv(tag, value));
    }
    write(stream, &app.packet(PLAIN, b"", &tlv(2, &client_info), 2)).await?;

    let reply = read_frame(stream, WAIT).await?;
    let reply_fields = tlvs(app.check(&reply, PLAIN)?)?;
    let Some(version_blob) = field(&reply_fields, 3) else {
        return Err(bad(if is_busy_reply(&reply_fields) {
            "peer reported busy"
        } else {
            "peer omitted capability version"
        }));
    };
    let version_text = field(&tlvs(version_blob)?, 1).unwrap_or_default();
    let sha1_padding = match std::str::from_utf8(version_text) {
        Ok("") => false,
        Ok(number) => number
            .parse::<u32>()
            .map_err(|_| bad("unreadable capability version"))?
            & 1
            == 1,
        Err(_) => return Err(bad("capability version is not UTF-8")),
    };

    write(stream, &app.packet(PLAIN, b"", &tlv(6, &tlv(1, &me.public)), 3)).await?;
    let reply = read_frame(stream, Duration::from_secs(15)).await?;
    let peer_public = unwrap(unwrap(app.check(&reply, PLAIN)?, 6)?, 2)?;
    let peer = peer_key(peer_public)?;

    let nonce = random::<16>();
    let challenge_key = random::<32>();
    let mut challenge_bytes = Vec::with_capacity(48);
    challenge_bytes.extend_from_slice(&nonce);
    challenge_bytes.extend_from_slice(&challenge_key);
    let sealed = encrypt(&peer, &tlv(6, &tlv(3, &challenge_bytes)), sha1_padding)?;
    write(
        stream,
        &app.packet(RSA, &tlv(1, &random::<8>()), &sealed, 4),
    )
    .await?;

    let reply = read_frame(stream, WAIT).await?;
    let plain = me.decrypt(app.check(&reply, RSA)?, sha1_padding)?;
    let wrapped_key = unwrap(unwrap(&plain, 6)?, 4)?;
    let session_key = open16(&challenge_key, &nonce, wrapped_key)?;
    let key = session_key
        .try_into()
        .map_err(|_| bad("peer returned a session key of wrong length"))?;
    Ok(Session { device_hash, key })
}

#[derive(Debug)]
pub struct Offer {
    pub desktop_sender: bool,
    pub count: usize,
    pub total: u64,
}

fn desktop_platform(tag_two: &[u8], tag_four: &[u8]) -> bool {
    let version_ok = tag_two == b"1.0.0";
    let arch_ok = matches!(
        tag_four,
        b"AMD64" | b"x86_64" | b"arm64" | b"ARM64"
    );
    version_ok && arch_ok
}

/// The receiver's half, up to and including the file offer.
pub async fn accept(stream: &mut TcpStream, me: &Identity) -> io::Result<(Session, Offer)> {
    let device_hash = me.device_hash();
    let app = AppFrame {
        device_hash: &device_hash,
    };

    let first = read_frame(stream, Duration::from_secs(4)).await?;
    let opening = parse_json(&first.payload)?;
    if first.header.module != MODULE_SESSION
        || opening["CODE"] != 4
        || opening["DST_BUS_NAME"] != SESSION_BUS
    {
        return Err(bad("incoming session is not a Huawei Share open request"));
    }
    let mut accepted_header = Header::new(MODULE_SESSION, 0);
    accepted_header.flags = 1;
    let accepted = accepted_header.pack(&open_request(&me.udid().to_lowercase()));
    write(stream, &accepted).await?;

    let caps_frame = read_frame(stream, WAIT).await?;
    let caps_blob = unwrap(app.check(&caps_frame, PLAIN)?, 2)?;
    // Hint used only to decide whether the peer waits for our MetaNode first.
    let desktop_sender = tlvs(caps_blob).is_ok_and(|caps| {
        desktop_platform(
            field(&caps, 2).unwrap_or_default(),
            field(&caps, 4).unwrap_or_default(),
        )
    });
    write(stream, &app.packet(PLAIN, b"", &tlv(3, &tlv(1, b"")), 0)).await?;

    let key_frame = read_frame(stream, WAIT).await?;
    let peer_public = unwrap(unwrap(app.check(&key_frame, PLAIN)?, 6)?, 1)?;
    let peer = peer_key(peer_public)?;
    write(
        stream,
        &app.packet(PLAIN, b"", &tlv(6, &tlv(2, &me.public)), 0),
    )
    .await?;

    let challenge_frame = read_frame(stream, WAIT).await?;
    let challenge_plain = me.decrypt(app.check(&challenge_frame, RSA)?, false)?;
    let challenge = unwrap(unwrap(&challenge_plain, 6)?, 3)?;
    if challenge.len() != 48 {
        return Err(bad("challenge must contain 16-byte nonce and 32-byte key"));
    }
    let (nonce_slice, transport_key) = challenge.split_at(16);
    let mut nonce = [0u8; 16];
    nonce.copy_from_slice(nonce_slice);
    let mut peer_key_bytes = [0u8; 32];
    peer_key_bytes.copy_from_slice(transport_key);

    let session = Session {
        device_hash,
        key: random(),
    };
    let sealed_for_peer = seal16(&peer_key_bytes, &nonce, &session.key);
    let reply_body = tlv(6, &tlv(4, &sealed_for_peer));
    let sealed = encrypt(&peer, &reply_body, false)?;
    write(
        stream,
        &app.packet(RSA, &tlv(1, &random::<8>()), &sealed, 0),
    )
    .await?;

    let offer_frame = read_frame(stream, WAIT).await?;
    let plain_offer = session.open_message(&offer_frame.payload)?;
    let inner = unwrap(&plain_offer, 7)?;
    let fields = tlvs(inner)?;
    let numeric = |tag: usize| -> Option<u64> {
        std::str::from_utf8(field(&fields, tag)?).ok()?.parse().ok()
    };
    let (count, total) = match (numeric(3), numeric(4)) {
        (Some(c), Some(t)) => (c, t),
        _ => return Err(bad("file offer omitted count or total size")),
    };
    let count = usize::try_from(count).unwrap_or(0);
    if count == 0 || count > crate::dfile::MAX_FILES {
        return Err(bad("file offer count out of range"));
    }
    Ok((
        session,
        Offer {
            desktop_sender,
            count,
            total,
        },
    ))
}

const PHOTO_SUFFIXES: [&str; 12] = [
    ".jpg", ".jpeg", ".jpe", ".png", ".heic", ".heif", ".avif", ".webp", ".gif", ".bmp", ".tif",
    ".tiff",
];

fn lowercase_suffix(filename: &str) -> String {
    match filename.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < filename.len() => filename[dot..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Builds the offer record (type 1 for photos, 3 for files) with extension counts.
pub fn offer(files: &[Outgoing], name: &str) -> Vec<u8> {
    let mut extension_counts: BTreeMap<String, usize> = BTreeMap::new();
    for file in files {
        *extension_counts
            .entry(lowercase_suffix(&file.name))
            .or_insert(0) += 1;
    }
    let all_photos = extension_counts
        .keys()
        .all(|suffix| PHOTO_SUFFIXES.contains(&suffix.as_str()));
    let total_bytes: u64 = files.iter().map(|file| file.size).sum();
    let count_text = files.len().to_string();
    let mut body = Vec::new();
    for (tag, value) in [
        (1usize, if all_photos { "1" } else { "3" }.to_string()),
        (2, name.to_owned()),
        (3, count_text.clone()),
        (4, total_bytes.to_string()),
        (5, "0".to_string()),
        (6, count_text),
        (7, String::from_utf8_lossy(&json(&json!(extension_counts))).into_owned()),
        (16, "0".to_string()),
    ] {
        body.extend_from_slice(&tlv(tag, value.as_bytes()));
    }
    tlv(7, &body)
}

pub fn preview(files: &[Outgoing]) -> Vec<u8> {
    let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    let missing = vec![-1i64; names.len()];
    let empty_times = vec![""; names.len()];
    let details = json!({
        "date_added": missing,
        "date_taken": missing,
        "detail_time": empty_times,
    });
    let mut body = tlv(11, names.join("|").as_bytes());
    body.extend_from_slice(&tlv(13, &json(&details)));
    tlv(8, &body)
}

pub fn word(tag: usize, text: &str) -> Vec<u8> {
    tlv(1, &tlv(tag, text.as_bytes()))
}

pub fn refused(body: &[u8]) -> bool {
    let stopping: [&[u8]; 3] = [b"user_reject", b"receiverCancel", b"senderCancel"];
    let Ok(commands) = tlvs(body) else {
        return false;
    };
    for (tag, payload) in commands {
        if tag != 1 {
            continue;
        }
        let Ok(words) = tlvs(payload) else {
            continue;
        };
        if words
            .iter()
            .any(|(_, value)| stopping.contains(value))
        {
            return true;
        }
    }
    false
}

pub fn logical(address: Ipv4Addr) -> Vec<u8> {
    tlv(10, &tlv(1, address.to_string().as_bytes()))
}

pub const META_INFO: u32 = 0xFFFF_0002;
pub const META_ACK: u32 = 0xFFFF_0008;
pub const META_ACK_TEXT: &[u8] = b"META_DEVICE_INFO_ACK\0";
pub const CHANNEL: u32 = 0xFFFF_0004;

pub fn meta(name: &str, node_id: &str) -> Value {
    json!({
        "DEVICE_NAME": name,
        "DEVICE_TYPE_ID": 12,
        "META_NODE_ID": node_id,
        "FLAG": 100,
    })
}

pub fn verify_lan(address: Ipv4Addr, port: u16) -> Vec<u8> {
    object(json!({
        "CODE": 3,
        "P2P_IP": address.to_string(),
        "P2P_PORT": port,
        "PROTOCOL_TYPE": 4,
    }))
}

pub fn port(value: &Value) -> io::Result<u16> {
    value["P2P_PORT"]
        .as_u64()
        .and_then(|raw| u16::try_from(raw).ok())
        .filter(|parsed| *parsed > 0)
        .ok_or_else(|| bad("channel response has no usable port"))
}

pub fn channel_key(value: &Value) -> io::Result<[u8; 32]> {
    let encoded = value["SESSION_KEY"]
        .as_str()
        .ok_or_else(|| bad("channel response lacks SESSION_KEY"))?;
    let decoded = STANDARD
        .decode(encoded)
        .map_err(|_| bad("SESSION_KEY is not Base64"))?;
    decoded
        .try_into()
        .map_err(|_| bad("SESSION_KEY has wrong size"))
}

pub fn bytes_frame(key: &[u8; 32], plain: &[u8]) -> Vec<u8> {
    let mut nonce = random::<12>();
    nonce[..4].fill(0);
    let sealed = seal12(key, nonce, plain);
    let mut frame = Vec::with_capacity(16 + sealed.len());
    frame.extend_from_slice(&MAGIC.to_le_bytes());
    frame.extend_from_slice(&[0u8; 8]);
    frame.extend_from_slice(&(sealed.len() as u32).to_le_bytes());
    frame.extend_from_slice(&sealed);
    frame
}

pub const PREVIEW_MTU: u64 = 64 << 20;

pub async fn read_bytes<R>(stream: &mut R, key: &[u8; 32]) -> io::Result<Vec<u8>>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; 16];
    stream.read_exact(&mut header).await?;
    let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let reserved = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let length = u64::from(u32::from_le_bytes([
        header[12], header[13], header[14], header[15],
    ]));
    if magic != MAGIC || reserved != 0 || length > PREVIEW_MTU + 28 {
        return Err(bad("preview frame header rejected"));
    }
    let mut sealed = Vec::with_capacity(length as usize);
    let copied = stream.take(length).read_to_end(&mut sealed).await?;
    if copied as u64 != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    open12(key, &sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(names: &[&str]) -> Vec<Outgoing> {
        names
            .iter()
            .map(|name| Outgoing {
                path: Default::default(),
                name: (*name).to_owned(),
                size: 5,
            })
            .collect()
    }

    fn offer_fields(names: &[&str]) -> Vec<String> {
        let body = offer(&sample(names), "PC");
        let fields = tlvs(unwrap(&body, 7).unwrap()).unwrap();
        [1usize, 3, 4, 7]
            .iter()
            .map(|tag| String::from_utf8_lossy(field(&fields, *tag).unwrap()).into_owned())
            .collect()
    }

    #[test]
    fn photo_only_offers_use_type_one() {
        assert_eq!(
            offer_fields(&["a.JPG", "b.png"]),
            ["1", "2", "10", r#"{".jpg":1,".png":1}"#]
        );
    }

    #[test]
    fn mixed_offers_use_type_three_and_empty_suffix() {
        assert_eq!(
            offer_fields(&["a.jpg", "Makefile", "b.mp4"]),
            ["3", "3", "15", r#"{"":1,".jpg":1,".mp4":1}"#]
        );
        assert!(refused(&word(1, "user_reject")));
        assert!(!refused(&word(1, "user_confirm")));
    }
}