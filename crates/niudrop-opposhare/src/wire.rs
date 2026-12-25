// SPDX-License-Identifier: GPL-3.0-only
//! 控制通道文本协议：`action:<n>:<name>?<json>` / `ack:<n>:<name>?<json>`。
use serde_json::{json, Value};

pub fn wire(kind: &str, index: u64, name: &str, payload: Option<Value>) -> String {
    match payload {
        Some(v) => format!("{kind}:{index}:{name}?{}", compact(&v)),
        None => format!("{kind}:{index}:{name}"),
    }
}

pub fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "{}".into())
}

#[derive(Debug, Clone)]
pub struct WireMessage {
    pub kind: String,
    pub index: u64,
    pub name: String,
    pub payload: Value,
}

pub fn parse(raw: &str) -> Result<WireMessage, String> {
    if raw.len() > 131_072 {
        return Err("控制消息过长".into());
    }
    let (head, body) = match raw.split_once('?') {
        Some((h, b)) => (h, Some(b)),
        None => (raw, None),
    };
    let mut parts = head.splitn(3, ':');
    let kind = parts.next().unwrap_or_default();
    let index = parts.next().unwrap_or_default();
    let name = parts.next().ok_or("控制消息缺少字段")?;
    if !matches!(kind, "action" | "ack") {
        return Err("未知控制消息类型".into());
    }
    let index: u64 = index.parse().map_err(|_| "非法消息序号".to_string())?;
    if name.is_empty() || name.len() > 128 {
        return Err("非法消息名".into());
    }
    let payload = if let Some(b) = body.filter(|b| !b.is_empty()) {
        let v: Value = serde_json::from_str(b).map_err(|_| "控制消息 JSON 无效".to_string())?;
        if !v.is_object() {
            return Err("控制消息载荷不是对象".into());
        }
        v
    } else {
        json!({})
    };
    Ok(WireMessage {
        kind: kind.to_string(),
        index,
        name: name.to_string(),
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_roundtrip() {
        let s = wire("action", 2, "sendRequest", Some(json!({"id":"a","totalSize":3})));
        assert_eq!(s, "action:2:sendRequest?{\"id\":\"a\",\"totalSize\":3}");
        let m = parse(&s).unwrap();
        assert_eq!(m.kind, "action");
        assert_eq!(m.index, 2);
        assert_eq!(m.name, "sendRequest");
        assert_eq!(m.payload["totalSize"], 3);
        assert!(parse("action:x:bad").is_err());
    }
}