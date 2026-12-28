// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// CoAP discovery advertisement format reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) probe scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! CoAP advertisements on UDP 5684: discovering Huawei peers on the LAN.

use crate::wire::{bad, json, random};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io, net::Ipv4Addr};

pub const PORT: u16 = 5684;
pub const MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 1);
const CAP_SHARE: u64 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net {
    pub address: Ipv4Addr,
    pub prefix: u8,
}

impl Net {
    fn mask_bits(&self) -> u32 {
        match self.prefix {
            0 => 0,
            bits => u32::MAX << (32 - u32::from(bits)),
        }
    }

    pub fn admits(&self, candidate: Ipv4Addr) -> bool {
        if !candidate.is_private() || candidate == self.address {
            return false;
        }
        let mask = self.mask_bits();
        u32::from(candidate) & mask == u32::from(self.address) & mask
    }

    pub fn broadcast(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.address) | !self.mask_bits())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub id: String,
    pub host: Ipv4Addr,
    pub port: u16,
    pub name: String,
    pub brand: &'static str,
    pub kind: &'static str,
}

pub struct Advert {
    pub peer: Peer,
    pub confirm: Option<[u8; 2]>,
}

/// Incremental CoAP option-length decoder.
fn option_number(nibble: u8, rest: &mut &[u8]) -> io::Result<usize> {
    match nibble {
        0..=12 => Ok(usize::from(nibble)),
        13 => {
            let (raw, tail) = rest.split_first_chunk::<1>().ok_or_else(|| bad("CoAP option cut short"))?;
            *rest = tail;
            Ok(usize::from(raw[0]) + 13)
        }
        14 => {
            let (raw, tail) = rest.split_first_chunk::<2>().ok_or_else(|| bad("CoAP option cut short"))?;
            *rest = tail;
            Ok(usize::from(u16::from_be_bytes(*raw)) + 269)
        }
        _ => Err(bad("reserved CoAP option nibble")),
    }
}

struct Request<'a> {
    confirm: Option<[u8; 2]>,
    options: Vec<(usize, &'a [u8])>,
    body: &'a [u8],
}

fn decode_coap(datagram: &[u8]) -> io::Result<Request<'_>> {
    if datagram.len() > 8192 {
        return Err(bad("datagram too large"));
    }
    let (fixed, tail) = datagram.split_first_chunk::<4>().ok_or_else(|| bad("short CoAP header"))?;
    let version = fixed[0] >> 6;
    let message_type = (fixed[0] >> 4) & 0x03;
    let token_len = usize::from(fixed[0] & 0x0f);
    if version != 1 || token_len > 8 || message_type > 1 || fixed[1] != 2 {
        return Err(bad("not a CoAP non-confirmable/confirmable request"));
    }
    let body_start = tail
        .get(token_len..)
        .ok_or_else(|| bad("CoAP token cut short"))?;
    let mut cursor = body_start;
    let mut current_option = 0usize;
    let mut options: Vec<(usize, &[u8])> = Vec::new();
    while cursor.first().is_some_and(|byte| *byte != 0xff) {
        let header = cursor[0];
        cursor = &cursor[1..];
        current_option = current_option
            .checked_add(option_number(header >> 4, &mut cursor)?)
            .ok_or_else(|| bad("CoAP option number overflow"))?;
        let length = option_number(header & 0x0f, &mut cursor)?;
        let (value, rest) = cursor
            .split_at_checked(length)
            .ok_or_else(|| bad("CoAP option value cut short"))?;
        cursor = rest;
        if options.iter().any(|(existing, _)| *existing == current_option) {
            return Err(bad("duplicate CoAP option"));
        }
        options.push((current_option, value));
    }
    if cursor.len() < 2 {
        return Err(bad("missing CoAP payload marker"));
    }
    let mut payload = &cursor[1..];
    if payload.last() == Some(&0) {
        payload = &payload[..payload.len() - 1];
    }
    let confirm = if message_type == 0 {
        Some([fixed[2], fixed[3]])
    } else {
        None
    };
    Ok(Request {
        confirm,
        options,
        body: payload,
    })
}

pub fn parse(data: &[u8], host: Ipv4Addr, net: &Net) -> io::Result<Advert> {
    if !net.admits(host) {
        return Err(bad("source address outside the selected subnet"));
    }
    let coap = decode_coap(data)?;
    let lookup = |number: usize| {
        coap.options
            .iter()
            .find_map(|(n, value)| (*n == number).then_some(*value))
    };
    let path_ok = lookup(11) == Some(&b"device_discover"[..]);
    let only_known = coap
        .options
        .iter()
        .all(|(number, _)| matches!(number, 3 | 11 | 12));
    let destinations = [
        net.address.to_string(),
        host.to_string(),
        net.broadcast().to_string(),
        MULTICAST.to_string(),
    ];
    let addressed_to_us = lookup(3).is_none_or(|uri_host| {
        destinations.iter().any(|candidate| candidate.as_bytes() == uri_host)
    });
    let content_format_ok = lookup(12).is_none_or(|format| format == b"2");
    if !(path_ok && only_known && addressed_to_us && content_format_ok) {
        return Err(bad(format!(
            "CoAP request not addressed as discovery (path={path_ok}, known={only_known}, host={addressed_to_us})"
        )));
    }
    let document: Value = serde_json::from_slice(coap.body)?;
    let peer = extract_peer(&document, host)
        .ok_or_else(|| bad(rejection_summary(&document, host)))?;
    Ok(Advert {
        peer,
        confirm: coap.confirm,
    })
}

fn kind_label(raw: Option<u64>) -> &'static str {
    match raw {
        Some(12) => "computer",
        Some(14) => "phone",
        Some(17) => "tablet",
        _ => "",
    }
}

fn extract_peer(doc: &Value, host: Ipv4Addr) -> Option<Peer> {
    if doc["wlanIp"].as_str()? != host.to_string() {
        return None;
    }
    // 华为电脑管家侧固定带 bType=5；荣耀 MagicOS 10（Magic7 Pro 实测）和其它
    // 部分 HarmonyOS 版本完全省略该字段，却仍是同一套 CoAP 发现报文。
    // 缺省按同类局域网广播处理，出现其它取值仍丢弃，避免把无关 CoAP 当设备。
    if doc.get("bType").is_some_and(|value| value.as_u64() != Some(5)) {
        return None;
    }
    let kind = kind_label(doc["type"].as_u64());
    if kind.is_empty() {
        return None;
    }
    let caps = doc["capabilityBitmap"].as_array()?;
    let bitmap = caps.first()?.as_u64()?;
    // HarmonyOS phones in idle state omit the share bit yet still accept files.
    if bitmap & CAP_SHARE == 0 && !matches!(kind, "phone" | "tablet") {
        return None;
    }
    if !matches!(doc["mode"].as_u64()?, 0 | 1 | 2 | 10) {
        return None;
    }
    let service = doc["serviceData"].as_str()?;
    let port_fields: Vec<&str> = service
        .split(',')
        .filter_map(|entry| entry.strip_prefix("port:"))
        .collect();
    if port_fields.len() != 1 {
        return None;
    }
    let port: u16 = port_fields[0].parse().ok().filter(|p| *p != 0)?;
    let identity = doc["deviceId"].as_str()?;
    let display = doc["devicename"].as_str().unwrap_or("Huawei");
    let id_chars = identity.len();
    let name_chars = display.chars().count();
    if !(1..=512).contains(&id_chars)
        || !(1..=100).contains(&name_chars)
        || display.chars().any(char::is_control)
    {
        return None;
    }
    let extras = doc["extendServiceData"].as_str().unwrap_or("");
    let apple_marker = kind == "computer" && extras.split(',').any(|part| part == "osType:2");
    let mut hasher = Sha256::new();
    hasher.update(format!("{host}\0{identity}"));
    let digest = hasher.finalize();
    Some(Peer {
        id: format!("huawei:{}", hex::encode(digest)),
        host,
        port,
        name: display.to_owned(),
        brand: if apple_marker { "Apple" } else { "Huawei" },
        kind,
    })
}

fn rejection_summary(doc: &Value, host: Ipv4Addr) -> String {
    let numeric = |key: &str| {
        doc.get(key)
            .and_then(Value::as_i64)
            .map_or_else(|| "?".to_string(), |n| n.to_string())
    };
    let safe_keys: Vec<&str> = doc
        .as_object()
        .into_iter()
        .flat_map(|map| map.keys())
        .filter(|key| key.len() <= 32 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .take(40)
        .map(String::as_str)
        .collect();
    format!(
        "unusable advertisement bType={} type={} mode={} local={} keys=[{}]",
        numeric("bType"),
        numeric("type"),
        numeric("mode"),
        doc["wlanIp"] == host.to_string(),
        safe_keys.join(" ")
    )
}

/// Builds this computer's discovery record. Searchers use mode 1, responders mode 10.
pub fn advertise(address: Ipv4Addr, port: u16, udid: &str, name: &str, looking: bool) -> Vec<u8> {
    let display_name: String = name.chars().take(60).collect();
    let mut record = json!({
        "deviceId": json!({"UDID": udid}).to_string(),
        "devicename": display_name,
        "type": 12,
        "hicomversion": "",
        "mode": if looking { 1 } else { 10 },
        "deviceHash": "",
        "serviceData": format!("port:{port},"),
        "extendServiceData": "osType:2,nbVer:9,rssi:-58,abl:8",
        "wlanIp": address.to_string(),
        "capabilityBitmap": [CAP_SHARE],
        "bType": 5,
        "seqNo": rand::random::<u16>(),
    });
    if looking {
        record["coapUri"] = format!("coap://{address}:{PORT}/device_discover").into();
    }
    // Confirmable-like POST, token length 2, Uri-Path "device_discover", content-format 50.
    let mut datagram = vec![0x42, 0x02];
    datagram.extend_from_slice(&random::<4>());
    datagram.extend_from_slice(b"\xbd\x02device_discover\x11\x32\xff");
    datagram.extend_from_slice(&json(&record));
    datagram
}

pub fn acknowledge(message_id: [u8; 2]) -> [u8; 4] {
    [0x60, 0x00, message_id[0], message_id[1]]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NET: Net = Net {
        address: Ipv4Addr::new(192, 168, 50, 10),
        prefix: 24,
    };
    const PHONE: Ipv4Addr = Ipv4Addr::new(192, 168, 50, 20);

    #[test]
    fn valid_advertisement_is_parsed_and_bound_to_sender() {
        let mut packet = advertise(PHONE, 38790, "0123456789AB", "华为手机", true);
        let parsed = parse(&packet, PHONE, &NET).unwrap();
        assert_eq!(parsed.peer.port, 38790);
        assert_eq!(parsed.peer.name, "华为手机");
        assert_eq!(parsed.peer.brand, "Apple");
        assert_eq!(parsed.confirm, Some([packet[2], packet[3]]));
        packet.push(0);
        assert!(parse(&packet, PHONE, &NET).is_ok());
        assert!(parse(&packet, Ipv4Addr::new(192, 168, 50, 21), &NET).is_err());
        assert!(parse(&packet, Ipv4Addr::new(192, 168, 51, 20), &NET).is_err());
    }

    fn packet_with(body: &[u8]) -> Vec<u8> {
        let mut datagram = vec![0x42, 0x02, 0x00, 0x00, 0x00, 0x00];
        datagram.extend_from_slice(b"\xbd\x02device_discover\x11\x32\xff");
        datagram.extend_from_slice(body);
        datagram
    }

    /// 从荣耀 Magic7 Pro（MagicOS 10.0.0.150）抓到的真实发现报文：没有 bType 字段。
    fn honor_record() -> Value {
        json!({
            "deviceId": "{\"UDID\":\"A1B2C3D4E5F6\"}",
            "devicename": "荣耀 Magic7 Pro",
            "type": 14,
            "hicomversion": "192.168.50.20",
            "mode": 1,
            "deviceHash": "",
            "serviceData": "appActive:false,ENSC:0,bcIpList:192.168.50.20,cScore:3,sleepModeInterval:9,EID:0,gId:8F,nId:8F3F1901639A4B5C,coapRandom:36398,deviceVersion:18,ipHash:341B0D1B,nScore:3,port:38790,coapType:1,isCloudConn:false,unLock:false,nType:0E,account:FA38B7",
            "wlanIp": "192.168.50.20",
            "capabilityBitmap": [58523716u64],
            "coapUri": "coap://192.168.50.20/device_discover",
        })
    }

    #[test]
    fn honor_advertisement_without_btype_is_accepted() {
        let packet = packet_with(&json(&honor_record()));
        let parsed = parse(&packet, PHONE, &NET).expect("MagicOS 10 advert should parse");
        assert_eq!(parsed.peer.kind, "phone");
        assert_eq!(parsed.peer.port, 38790);
        assert_eq!(parsed.peer.name, "荣耀 Magic7 Pro");
    }

    #[test]
    fn foreign_btype_is_still_rejected() {
        let mut record = honor_record();
        record["bType"] = json!(7);
        let packet = packet_with(&json(&record));
        assert!(parse(&packet, PHONE, &NET).is_err());
    }

    #[test]
    fn truncated_and_broadcast_helpers_behave() {
        let packet = advertise(PHONE, 38790, "0123456789AB", "PC", false);
        assert!(parse(&packet[..40], PHONE, &NET).is_err());
        assert_eq!(NET.broadcast(), Ipv4Addr::new(192, 168, 50, 255));
        assert_eq!(acknowledge([1, 2]), [0x60, 0, 1, 2]);
    }
}