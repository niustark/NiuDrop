// SPDX-License-Identifier: Apache-2.0
//! 应用内反馈：本地记录、云端提交与回复同步。
//! 本地数据存放在程序安装目录的 data/feedback.json（不写 C 盘 AppData）。

use crate::win_util::wide;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::mpsc::Sender;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::data_dir;
use crate::net;

pub(crate) const FEEDBACK_HOST: &str = "fb-niudrop.9niu.top";
pub(crate) const CATEGORIES: [(&str, &str); 6] = [
    crate::protocol::PROTOCOLS[0],
    crate::protocol::PROTOCOLS[1],
    crate::protocol::PROTOCOLS[2],
    crate::protocol::PROTOCOLS[3],
    ("ui", "界面"),
    ("other", "其他"),
];

#[derive(Clone, Serialize, Deserialize, Default)]
pub(crate) struct FeedbackStore {
    #[serde(default)]
    pub items: Vec<FeedbackLocal>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FeedbackLocal {
    pub id: Option<i64>,
    pub request_id: String,
    pub reply_key: String,
    pub category: String,
    pub description: String,
    #[serde(default)]
    pub contact: String,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub replies: Vec<FeedbackReply>,
    #[serde(default)]
    pub images: Vec<FeedbackImage>,
    #[serde(default)]
    pub image_count: usize,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub created_at: i64,
    /// 状态时间轴各阶段完成时间（Unix 秒，0 表示尚未到达）
    #[serde(default)]
    pub viewed_at: i64,
    #[serde(default)]
    pub processing_at: i64,
    #[serde(default)]
    pub resolved_at: i64,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FeedbackImage {
    #[serde(default)]
    pub name: String,
    pub mime: String,
    /// 已压缩图片的 base64 内容（不含 data URL 前缀）
    pub data: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FeedbackReply {
    #[serde(default)]
    pub id: i64,
    pub author: String,
    pub body: String,
    #[serde(default)]
    pub created_at: i64,
}

pub(crate) fn category_label(v: &str) -> &'static str {
    if let Some(label) = crate::protocol::label(v) {
        return label;
    }
    match v {
        "ui" => "界面",
        "other" => "其他",
        _ => "其他",
    }
}

pub(crate) fn status_label(v: &str) -> &'static str {
    match v {
        "resolved" => "处理完成",
        "processing" => "正在处理",
        "viewed" | "replied" => "开发者已查看",
        "open" => "反馈已提交",
        _ => "待发送",
    }
}

/// 状态时间轴的短时间格式（本地时区按中国标准时间 UTC+8 展示）：`MM-DD HH:mm`
pub(crate) fn fmt_short_ts(ts: i64) -> String {
    if ts <= 0 {
        return "—".into();
    }
    let total = ts + 8 * 3600;
    let days = total.div_euclid(86400);
    let secs = total.rem_euclid(86400);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    // Howard Hinnant civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let _year = y + if month <= 2 { 1 } else { 0 };
    format!("{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn store_path() -> std::path::PathBuf {
    data_dir().join("feedback.json")
}

pub(crate) fn load_store() -> FeedbackStore {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub(crate) fn save_store(store: &FeedbackStore) {
    let path = store_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(store) {
        let _ = std::fs::write(path, text);
    }
}

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn new_request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn new_reply_key() -> String {
    // 两枚 UUIDv4 拼成 64 位十六进制，够 244 位随机性
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string();
    format!("{a}{b}")
}

pub(crate) fn new_record(
    category: &str,
    description: &str,
    contact: &str,
    images: Vec<FeedbackImage>,
) -> FeedbackLocal {
    let image_count = images.len();
    FeedbackLocal {
        id: None,
        request_id: new_request_id(),
        reply_key: new_reply_key(),
        category: category.to_string(),
        description: description.to_string(),
        contact: contact.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        status: "sending".into(),
        replies: Vec::new(),
        images,
        image_count,
        error: String::new(),
        created_at: now_sec(),
        viewed_at: 0,
        processing_at: 0,
        resolved_at: 0,
    }
}

/// 诊断信息：只带版本与系统环境，不含设备名、IP、路径
pub(crate) fn diagnostics_text() -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let mut s = format!(
        "NiuDrop {}\nOS: {} ({})\n",
        env!("CARGO_PKG_VERSION"),
        os,
        arch
    );
    #[cfg(windows)]
    {
        if let Ok(v) = std::env::var("PROCESSOR_ARCHITECTURE") {
            s.push_str(&format!("Arch: {v}\n"));
        }
    }
    s.push_str("提交方式: 用户主动提交");
    s
}

/// 反馈提交内容预览所需的运行环境信息（与实际上传字段一致）。
#[derive(Clone, Default)]
pub(crate) struct SubmitPreviewContext {
    pub diagnostics: String,
    pub debug_log_name: Option<String>,
    pub debug_log_text: String,
    pub device_id: Option<String>,
}

/// 收集预览所需数据。实际提交时会用同样的函数生成 diagnostics / debugLog / deviceId。
pub(crate) fn load_preview_context(category: &str, include_diag: bool) -> SubmitPreviewContext {
    let diagnostics = if include_diag {
        diagnostics_text()
    } else {
        String::new()
    };
    let debug_log = load_redacted_debug_log_pair(category);
    SubmitPreviewContext {
        diagnostics,
        debug_log_name: debug_log.as_ref().map(|(name, _)| name.clone()),
        debug_log_text: debug_log.map(|(_, text)| text).unwrap_or_default(),
        device_id: cached_device_id(),
    }
}

/// 生成“查看要发送的内容”里的可读预览，涵盖所有会随反馈上传的字段。
pub(crate) fn render_submit_preview(
    category_label: &str,
    description: &str,
    contact: &str,
    ctx: &SubmitPreviewContext,
    images: &[FeedbackImage],
) -> String {
    use std::fmt::Write as _;
    const DEBUG_PREVIEW_CHARS: usize = 8000;

    fn image_kb(im: &FeedbackImage) -> f64 {
        let len = im.data.len();
        let padding = im.data.bytes().rev().take_while(|b| *b == b'=').count();
        (len * 3 / 4).saturating_sub(padding) as f64 / 1024.0
    }

    let desc = description.trim();
    let contact = contact.trim();
    let mut out = String::new();
    let _ = writeln!(out, "应用: NiuDrop {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "分类: {category_label}");
    let _ = writeln!(out, "问题描述: {}", if desc.is_empty() { "（未填写）" } else { desc });
    let _ = writeln!(out, "联系方式: {}", if contact.is_empty() { "（未填写）" } else { contact });
    let _ = writeln!(
        out,
        "诊断信息: {}",
        if ctx.diagnostics.is_empty() { "未附带" } else { "已附带" }
    );
    let _ = writeln!(out, "设备指纹: {}", match &ctx.device_id {
        Some(id) => format!("{id}（SHA-256 哈希，不含原始 MAC）"),
        None => "（无法获取，未附带）".into(),
    });
    if images.is_empty() {
        let _ = writeln!(out, "截图: 无");
    } else {
        let list = images
            .iter()
            .enumerate()
            .map(|(i, im)| {
                let name = if im.name.is_empty() {
                    format!("截图 {}", i + 1)
                } else {
                    im.name.clone()
                };
                format!("{name}（{:.1} KB）", image_kb(im))
            })
            .collect::<Vec<_>>()
            .join("、");
        let _ = writeln!(out, "截图: {} 张：{list}", images.len());
    }
    match (&ctx.debug_log_name, ctx.debug_log_text.is_empty()) {
        (Some(name), false) => {
            let _ = writeln!(
                out,
                "调试日志: {name}（已脱敏，完整提交 {:.1} KB）",
                ctx.debug_log_text.len() as f64 / 1024.0
            );
        }
        _ => {
            let _ = writeln!(out, "调试日志: 无");
        }
    }
    if !ctx.diagnostics.is_empty() {
        out.push_str("\n--- 诊断信息 ---\n");
        out.push_str(&ctx.diagnostics);
        out.push('\n');
    }
    if let Some(name) = &ctx.debug_log_name
        && !ctx.debug_log_text.is_empty()
    {
        let total_chars = ctx.debug_log_text.chars().count();
        let _ = write!(out, "\n--- 调试日志 {name}（已脱敏）---\n");
        if total_chars > DEBUG_PREVIEW_CHARS {
            let preview: String = ctx.debug_log_text.chars().take(DEBUG_PREVIEW_CHARS).collect();
            out.push_str(&preview);
            let _ = write!(
                out,
                "\n…（预览仅显示前 {DEBUG_PREVIEW_CHARS} 字，实际提交完整脱敏日志）"
            );
        } else {
            out.push_str(&ctx.debug_log_text);
        }
    }
    out
}

/// 读取本机物理网卡 MAC 列表并哈希成设备标识，仅用于反馈服务端的重复提交限制。
/// 不上传原始 MAC，服务端保存的也只是这个哈希值。
fn device_fingerprint() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_INFO, GAA_FLAG_SKIP_DNS_SERVER,
            GAA_FLAG_SKIP_FRIENDLY_NAME, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST,
            GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
        };
        const ERROR_BUFFER_OVERFLOW: u32 = 111;
        const NO_ERROR: u32 = 0;
        let flags = GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER
            | GAA_FLAG_SKIP_DNS_INFO
            | GAA_FLAG_SKIP_UNICAST
            | GAA_FLAG_SKIP_FRIENDLY_NAME;
        let mut size: u32 = 0;
        let mut buf: Vec<u64> = Vec::new();
        let mut ok = false;
        for _ in 0..3 {
            let ptr = if buf.is_empty() {
                std::ptr::null_mut()
            } else {
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH
            };
            let ret = unsafe {
                GetAdaptersAddresses(0, flags, std::ptr::null(), ptr, &mut size)
            };
            if ret == NO_ERROR {
                ok = true;
                break;
            }
            if ret != ERROR_BUFFER_OVERFLOW || size == 0 {
                break;
            }
            buf.resize((size as usize).div_ceil(8), 0);
        }
        if !ok {
            return None;
        }
        let mut physical = Vec::new();
        let mut fallback = Vec::new();
        unsafe {
            let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !cur.is_null() {
                let a = &*cur;
                let len = a.PhysicalAddressLength as usize;
                if len == 6 {
                    let mac = &a.PhysicalAddress[..6];
                    if mac.iter().any(|b| *b != 0) && (mac[0] & 0x01) == 0 {
                        let s = format!(
                            "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                            mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
                        );
                        // 6 = Ethernet, 71 = IEEE 802.11；其它非回环网卡仅作为兜底。
                        if a.IfType == 6 || a.IfType == 71 {
                            physical.push(s);
                        } else if a.IfType != 24 {
                            fallback.push(s);
                        }
                    }
                }
                cur = a.Next;
            }
        }
        let mut list = if physical.is_empty() { fallback } else { physical };
        if list.is_empty() {
            return None;
        }
        list.sort();
        list.dedup();
        let material = format!("niudrop-feedback-device|{}", list.join(","));
        let digest = Sha256::digest(material.as_bytes());
        let mut out = String::with_capacity(64);
        use std::fmt::Write;
        for b in digest {
            let _ = write!(&mut out, "{:02x}", b);
        }
        Some(out)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn cached_device_id() -> Option<String> {
    static ID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ID.get_or_init(device_fingerprint).clone()
}

/// 各分类对应的引擎调试日志
fn debug_log_name(category: &str) -> Option<&'static str> {
    if category == crate::protocol::XIAOMI {
        Some("xiaomi-debug.log")
    } else if category == crate::protocol::HUAWEI {
        Some("hw-debug.log")
    } else if category == crate::protocol::OPPO {
        Some("op-debug.log")
    } else {
        None
    }
}

/// 读取分类对应的调试日志，截取最近内容并脱敏后供上传。
/// 不含时间戳绝对值、设备名、主机名、IP、MAC/UDID、端口、文件路径与设备封装字段。
fn load_redacted_debug_log_pair(category: &str) -> Option<(String, String)> {
    const CAP: usize = 400 * 1024;
    let name = debug_log_name(category)?;
    let path = data_dir().join(name);
    let bytes = std::fs::read(&path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let raw = if bytes.len() > CAP {
        let mut start = bytes.len() - CAP;
        if let Some(pos) = bytes[start..].iter().position(|b| *b == b'\n') {
            start += pos + 1;
        }
        String::from_utf8_lossy(&bytes[start..]).into_owned()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let text = redact_debug_log(&raw);
    if text.trim().is_empty() {
        return None;
    }
    Some((name.to_string(), text))
}

fn load_redacted_debug_log(category: &str) -> Option<serde_json::Value> {
    load_redacted_debug_log_pair(category)
        .map(|(name, text)| json!({ "name": name, "text": text }))
}

fn redact_debug_log(raw: &str) -> String {
    // 1) 13 位毫秒时间戳转为相对首条日志的偏移，保留时序但不暴露绝对时间。
    let ts_re = match regex::Regex::new(r"(?m)^(\[?)(\d{13})(\]?)") {
        Ok(r) => r,
        Err(_) => return String::new(),
    };
    let mut base: Option<i64> = None;
    let mut text = ts_re
        .replace_all(raw, |caps: &regex::Captures| {
            let ts = caps[2].parse::<i64>().unwrap_or(0);
            let b = *base.get_or_insert(ts);
            let rel = ts - b;
            format!("{}{:+}ms{}", &caps[1], rel, &caps[3])
        })
        .into_owned();

    // 2) 结构化字段与常见隐私信息。
    let rules: &[(&str, &str)] = &[
        (r"DebugInfo=\{[^}]*\}", "DebugInfo=<redacted>"),
        (r"AppData=[A-Za-z0-9+/=]+", "AppData=<redacted>"),
        (r"fullname=[^\s\]]+", "fullname=<redacted>"),
        (r"\bhost=[^\s,\]]+", "host=<redacted>"),
        (r"\binstance=[^\s,\]]+", "instance=<redacted>"),
        (r"(?m)\bname=[^\r\n]*$", "name=<redacted>"),
        (r"sender=[^\r\n]*", "sender=<redacted>"),
        (r"(?i)\bpath=[^\r\n]*", "path=<redacted>"),
        (
            r#""deviceId"\s*:\s*"(?:\\.|[^"\\])*""#,
            r#""deviceId":"<redacted>""#,
        ),
        (
            r#""devicename"\s*:\s*"[^"]*""#,
            r#""devicename":"<redacted>""#,
        ),
        (
            r#""deviceHash"\s*:\s*"[^"]*""#,
            r#""deviceHash":"<redacted>""#,
        ),
        (r#""wlanIp"\s*:\s*"[^"]*""#, r#""wlanIp":"<ip>""#),
        (r#"电脑名\s*"[^"]*""#, r#"电脑名 "<redacted>""#),
        (r"(?i)\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b", "<mac>"),
        (
            r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
            "<uuid>",
        ),
        (r"(?i)\b[0-9a-f]{12}\b", "<id>"),
        (r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "<ip>"),
        (
            r"(?i)\b(?:[0-9a-f]{1,4}:){3,7}[0-9a-f]{1,4}\b",
            "<ip>",
        ),
        (r"(?i)\bport\s*=\s*\d+", "port=<port>"),
        (r"(?i)\bport\s*:\s*\d+", "port:<port>"),
        (r"<ip>:\d+", "<ip>:<port>"),
        (r#"(?i)[A-Za-z]:\\Users\\[^\\\s"']+"#, "<path>"),
    ];
    for (pat, rep) in rules {
        if let Ok(re) = regex::Regex::new(pat) {
            text = re.replace_all(&text, *rep).into_owned();
        }
    }
    text
}

/// 在独立线程中打开系统图片选择框并压缩图片，选完通过事件队列回传
#[cfg(windows)]
pub(crate) fn spawn_pick_images(tx: Sender<(u8, Value)>, owner: isize, remain: usize) {
    std::thread::spawn(move || {
        let _com = crate::win_util::ComSta::init();
        let paths = pick_image_paths(owner);
        if paths.is_empty() {
            let _ = tx.send((0, json!({"event": "fb_images_picked", "cancel": true})));
            return;
        }
        let mut images = Vec::new();
        let mut errors = Vec::new();
        for p in paths.iter().take(remain) {
            match load_image(p) {
                Ok(im) => images.push(im),
                Err(e) => errors.push(e),
            }
        }
        let truncated = paths.len() > remain;
        let _ = tx.send((
            0,
            json!({
                "event": "fb_images_picked",
                "images": images,
                "errors": errors,
                "truncated": truncated,
            }),
        ));
    });
}

#[cfg(not(windows))]
pub(crate) fn spawn_pick_images(_tx: Sender<(u8, Value)>, _owner: isize, _remain: usize) {}

#[cfg(windows)]
fn pick_image_paths(owner: isize) -> Vec<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
        OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let filter: Vec<u16> = "图片 (*.png;*.jpg;*.jpeg;*.webp;*.bmp)\0*.png;*.jpg;*.jpeg;*.webp;*.bmp\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide("选择截图（最多 3 张）");
    let mut buf = vec![0u16; 32768];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner as windows_sys::Win32::Foundation::HWND;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_ALLOWMULTISELECT
        | OFN_EXPLORER
        | OFN_FILEMUSTEXIST
        | OFN_PATHMUSTEXIST
        | OFN_NOCHANGEDIR
        | OFN_HIDEREADONLY;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    for i in 0..buf.len() {
        if buf[i] == 0 {
            if i == start {
                break;
            }
            parts.push(String::from_utf16_lossy(&buf[start..i]));
            start = i + 1;
        }
    }
    if parts.len() <= 1 {
        return parts;
    }
    let dir = std::path::PathBuf::from(&parts[0]);
    parts[1..]
        .iter()
        .map(|p| dir.join(p).to_string_lossy().to_string())
        .collect()
}

/// 读取并压缩一张截图：最长边不超过 1280，编码为 JPEG，控制体积后转 base64
pub(crate) fn load_image(path: &str) -> Result<FeedbackImage, String> {
    use base64::Engine as _;
    let name = std::path::Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    let meta = std::fs::metadata(path).map_err(|e| format!("无法读取 {name}：{e}"))?;
    if meta.len() > 25 * 1024 * 1024 {
        return Err(format!("{name} 超过 25MB"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("无法读取 {name}：{e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|_| format!("{name} 不是支持的图片格式"))?;
    let mut best: Option<Vec<u8>> = None;
    for (max_dim, quality) in [(1280u32, 82u8), (1280, 68), (1024, 74), (960, 65)] {
        let mut cur = img.clone();
        if cur.width() > max_dim || cur.height() > max_dim {
            cur = cur.resize(max_dim, max_dim, image::imageops::FilterType::Triangle);
        }
        let rgb = cur.to_rgb8();
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            if enc
                .encode(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
                .is_err()
            {
                continue;
            }
        }
        let too_big = out.len() > 700 * 1024;
        best = Some(out);
        if !too_big {
            break;
        }
    }
    let out = best.ok_or_else(|| format!("{name} 图片处理失败"))?;
    if out.len() > 700 * 1024 {
        return Err(format!("{name} 压缩后仍超过 700KB"));
    }
    Ok(FeedbackImage {
        name,
        mime: "image/jpeg".into(),
        data: base64::engine::general_purpose::STANDARD.encode(out),
    })
}

/// 使用统一的 WinHTTP 封装发送 HTTPS 请求，返回 (HTTP 状态码, 响应正文)
fn https_request(
    method: &str,
    host: &str,
    path: &str,
    headers: &str,
    body: Option<&[u8]>,
) -> Result<(u32, String), String> {
    let url = format!("https://{host}{path}");
    let parts = net::parse_http_url(&url).ok_or_else(|| "反馈服务器地址无效".to_string())?;
    let (status, resp) = net::request(
        &parts,
        method,
        headers,
        body,
        net::Timeouts::API,
        2 * 1024 * 1024,
    )?;
    Ok((status, String::from_utf8_lossy(&resp).into_owned()))
}

fn send_event(tx: &Sender<(u8, Value)>, v: Value) {
    let _ = tx.send((200, v));
}

fn error_message(body: &Value, status: u32) -> String {
    body.get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("服务器返回 {status}"))
}

/// 一条待提交的反馈请求
pub(crate) struct SubmitRequest {
    pub request_id: String,
    pub reply_key: String,
    pub category: String,
    pub description: String,
    pub contact: String,
    pub images: Vec<FeedbackImage>,
    pub include_diag: bool,
}

/// 后台上传一条反馈
pub(crate) fn spawn_submit(tx: Sender<(u8, Value)>, req: SubmitRequest) {
    let SubmitRequest {
        request_id,
        reply_key,
        category,
        description,
        contact,
        images,
        include_diag,
    } = req;
    std::thread::spawn(move || {
        let diag = if include_diag { diagnostics_text() } else { String::new() };
        let debug_log = load_redacted_debug_log(&category);
        let device_id = cached_device_id();
        let payload = json!({
            "schema": 1,
            "requestId": request_id,
            "replyKey": reply_key,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "category": category,
            "description": description,
            "contact": contact,
            "diagnostics": diag,
            "debugLog": debug_log,
            "deviceId": device_id,
            "images": images,
        });
        let body = payload.to_string();
        let headers = "User-Agent: NiuDrop\r\nContent-Type: application/json\r\nAccept: application/json\r\n";
        let res = https_request("POST", FEEDBACK_HOST, "/api/feedback", headers, Some(body.as_bytes()));
        match res {
            Ok((status, text)) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if (200..300).contains(&status) && v.get("id").and_then(Value::as_i64).is_some() {
                    send_event(
                        &tx,
                        json!({
                            "event": "fb_submitted",
                            "request_id": request_id,
                            "ok": true,
                            "id": v["id"],
                            "status": v.get("status").and_then(Value::as_str).unwrap_or("open"),
                        }),
                    );
                } else {
                    send_event(
                        &tx,
                        json!({
                            "event": "fb_submitted",
                            "request_id": request_id,
                            "ok": false,
                            "msg": error_message(&v, status),
                        }),
                    );
                }
            }
            Err(e) => {
                send_event(
                    &tx,
                    json!({
                        "event": "fb_submitted",
                        "request_id": request_id,
                        "ok": false,
                        "msg": e,
                    }),
                );
            }
        }
        let _ = tx;
    });
}

/// 后台刷新所有已提交反馈的状态与回复
pub(crate) fn spawn_sync(tx: Sender<(u8, Value)>, items: Vec<(String, String, i64)>, poll: bool) {
    if items.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let mut results = Vec::new();
        for (request_id, reply_key, id) in items {
            let path = format!("/api/feedback/{id}");
            let headers = format!(
                "User-Agent: NiuDrop\r\nAuthorization: Bearer {reply_key}\r\nAccept: application/json\r\n"
            );
            match https_request("GET", FEEDBACK_HOST, &path, &headers, None) {
                Ok((status, text)) => {
                    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                    if status == 200 {
                        results.push(json!({
                            "request_id": request_id,
                            "ok": true,
                            "status": v.get("status").and_then(Value::as_str).unwrap_or("open"),
                            "viewed_at": v.get("viewed_at").and_then(Value::as_i64).unwrap_or(0),
                            "processing_at": v.get("processing_at").and_then(Value::as_i64).unwrap_or(0),
                            "resolved_at": v.get("resolved_at").and_then(Value::as_i64).unwrap_or(0),
                            "replies": v.get("replies").cloned().unwrap_or_else(|| json!([])),
                        }));
                    } else {
                        let deleted = status == 404
                            && v.pointer("/error/code").and_then(Value::as_str) == Some("not_found");
                        results.push(json!({
                            "request_id": request_id,
                            "ok": false,
                            "deleted": deleted,
                            "msg": error_message(&v, status),
                        }));
                    }
                }
                Err(e) => {
                    results.push(json!({ "request_id": request_id, "ok": false, "msg": e }));
                }
            }
        }
        send_event(&tx, json!({ "event": "fb_synced", "poll": poll, "results": results }));
    });
}

/// 用户打开反馈详情后，向服务端回报已看到的管理员回复
pub(crate) fn spawn_mark_read(
    tx: Sender<(u8, Value)>,
    request_id: String,
    reply_key: String,
    id: i64,
    last_reply_id: i64,
) {
    std::thread::spawn(move || {
        let payload = json!({ "schema": 1, "lastReplyId": last_reply_id });
        let body = payload.to_string();
        let headers = format!(
            "User-Agent: NiuDrop\r\nContent-Type: application/json\r\nAuthorization: Bearer {reply_key}\r\nAccept: application/json\r\n"
        );
        let path = format!("/api/feedback/{id}/read");
        let ok = matches!(
            https_request("POST", FEEDBACK_HOST, &path, &headers, Some(body.as_bytes())),
            Ok((status, _)) if (200..300).contains(&status)
        );
        send_event(
            &tx,
            json!({
                "event": "fb_read_result",
                "request_id": request_id,
                "id": id,
                "last_reply_id": last_reply_id,
                "ok": ok,
            }),
        );
    });
}

/// 用户补充回复
pub(crate) fn spawn_user_reply(
    tx: Sender<(u8, Value)>,
    request_id: String,
    reply_key: String,
    id: i64,
    body_text: String,
) {
    std::thread::spawn(move || {
        let rid = new_request_id();
        let payload = json!({ "schema": 1, "requestId": rid, "body": body_text });
        let body = payload.to_string();
        let headers = format!(
            "User-Agent: NiuDrop\r\nContent-Type: application/json\r\nAuthorization: Bearer {reply_key}\r\nAccept: application/json\r\n"
        );
        let path = format!("/api/feedback/{id}/replies");
        let res = https_request("POST", FEEDBACK_HOST, &path, &headers, Some(body.as_bytes()));
        match res {
            Ok((status, text)) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if (200..300).contains(&status) {
                    send_event(
                        &tx,
                        json!({ "event": "fb_reply_result", "request_id": request_id, "ok": true }),
                    );
                } else {
                    let deleted = status == 404
                        && v.pointer("/error/code").and_then(Value::as_str) == Some("not_found");
                    send_event(
                        &tx,
                        json!({
                            "event": "fb_reply_result",
                            "request_id": request_id,
                            "ok": false,
                            "deleted": deleted,
                            "msg": error_message(&v, status),
                        }),
                    );
                }
            }
            Err(e) => {
                send_event(
                    &tx,
                    json!({
                        "event": "fb_reply_result",
                        "request_id": request_id,
                        "ok": false,
                        "msg": e,
                    }),
                );
            }
        }
    });
}

