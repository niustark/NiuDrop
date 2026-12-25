// SPDX-License-Identifier: GPL-3.0-only
//! OPPOshare.exe：互传联盟（OPPO / 一加 / 真我）Windows 后台引擎。
mod ble;
mod crypto;
mod net;
mod wire;
mod zip;

use crypto::Keys;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket as StdUdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;

const PROTOCOL: &str = "oppo";
const VERSION: &str = "10014";
const MAX_COUNT: usize = 10_000;

#[derive(Clone, Copy)]
#[repr(u8)]
enum RxStage {
    Setup,
    Connect,
    Handshake,
    Negotiation,
    Offer,
    Consent,
    Download,
    Unpack,
}

impl RxStage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Connect => "connect",
            Self::Handshake => "handshake",
            Self::Negotiation => "negotiation",
            Self::Offer => "offer",
            Self::Consent => "consent",
            Self::Download => "download",
            Self::Unpack => "unpack",
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Connect,
            2 => Self::Handshake,
            3 => Self::Negotiation,
            4 => Self::Offer,
            5 => Self::Consent,
            6 => Self::Download,
            7 => Self::Unpack,
            _ => Self::Setup,
        }
    }
}

fn emit(event: &str, mut data: Value) {
    if let Some(obj) = data.as_object_mut() {
        obj.insert("event".into(), event.into());
        obj.insert("protocol".into(), PROTOCOL.into());
    }
    println!("{}", wire::compact(&data));
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
}

fn local_ipv4_for(peer: Ipv4Addr) -> Option<Ipv4Addr> {
    let sock = StdUdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect((peer, 9)).ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) if is_private_v4(v4) => Some(v4),
        _ => None,
    }
}

fn mime_for(paths: &[PathBuf]) -> String {
    let mut kinds = std::collections::HashSet::new();
    for p in paths {
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let kind = match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "heif" | "avif" | "tif" | "tiff" => "image",
            "mp4" | "mov" | "mkv" | "avi" | "3gp" | "webm" | "m4v" | "ts" => "video",
            "mp3" | "flac" | "wav" | "aac" | "m4a" | "ogg" | "ape" => "audio",
            "txt" | "md" | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "zip" | "7z" | "rar" => "doc",
            _ => "file",
        };
        kinds.insert(kind);
    }
    if kinds.len() == 1 {
        let k = *kinds.iter().next().unwrap();
        if k == "file" {
            "file/*".into()
        } else if k == "doc" {
            "application/*".into()
        } else {
            format!("{k}/*")
        }
    } else {
        "*/*".into()
    }
}

fn json_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string())
}

fn parse_identity(ad: &ble::BleAdvertisement) -> Option<(String, String, String)> {
    let fields: Vec<&str> = ad.identity.trim_matches('\0').split('-').collect();
    if fields.len() < 2 || !matches!(fields[1], "r" | "sr") {
        return None;
    }
    let name = if ad.name.trim().is_empty() {
        "Android 设备".to_string()
    } else {
        ad.name.chars().take(64).collect()
    };
    let mut brand = "";
    let mut kind = "phone";
    let mut id = format!("ble:{:012x}", ad.address);
    if fields.len() == 6 && fields[4] == "11" {
        let first = fields[0].to_ascii_lowercase();
        let nonzero = first.len() == 12
            && first.chars().all(|c| c.is_ascii_hexdigit())
            && first.chars().any(|c| c != '0');
        if nonzero {
            id = format!("mta11:{first}");
        }
        if let Ok(flags) = fields[5].parse::<u32>() {
            brand = match flags & 0x18 {
                0x08 => "OPPO",
                0x10 => "realme",
                _ => "",
            };
            if flags & 0x02 != 0 {
                kind = "tablet";
            }
        }
    }
    let model = if brand.is_empty() {
        format!("Android {kind}")
    } else {
        format!("{brand} {kind}")
    };
    Some((id, name, model))
}

// ---------------- 接收会话 ----------------

struct RecvPending {
    keys: Keys,
    count: usize,
    peer_name: String,
    model: String,
    since: Instant,
}

struct RecvCtx {
    id: String,
    folder: PathBuf,
    host: Ipv4Addr,
    port: u16,
    local_ip: Ipv4Addr,
    count: usize,
    peer_name: String,
    model: String,
    server: Arc<ble::BleServerHandle>,
}

async fn sample_udp(sock: Option<UdpSocket>, host: Ipv4Addr) -> f64 {
    let start = Instant::now();
    let mut bytes = 0usize;
    let mut buf = vec![0u8; 65536];
    if let Some(sock) = sock {
        loop {
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_millis(300) || bytes >= 262_144 {
                break;
            }
            let remain = Duration::from_millis(300).saturating_sub(elapsed);
            match timeout(remain, sock.recv_from(&mut buf)).await {
                Ok(Ok((n, addr))) if addr.ip() == std::net::IpAddr::V4(host) => {
                    bytes += n;
                }
                _ => break,
            }
        }
    } else {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let secs = start.elapsed().as_secs_f64().max(0.001);
    bytes as f64 / 1_048_576.0 / secs
}

fn frame_text(f: net::WsFrame) -> Option<String> {
    match f {
        net::WsFrame::Text(s) => Some(s),
        net::WsFrame::Binary(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        net::WsFrame::Close => None,
    }
}

async fn recv_session(ctx: RecvCtx, mut ans_rx: oneshot::Receiver<bool>, mut stop_rx: oneshot::Receiver<()>) {
    let id = ctx.id.clone();
    let stage = Arc::new(AtomicU8::new(RxStage::Setup as u8));
    let stage_w = stage.clone();
    let result: Result<Vec<(String, PathBuf, u64)>, String> = async {
        let set_stage = |s: RxStage| {
            stage_w.store(s as u8, Ordering::Relaxed);
            ble::olog(format!("接收阶段 -> {}", s.as_str()));
        };
        set_stage(RxStage::Connect);
        let cfg = net::make_client_config()?;
        let mut stream = net::tls_connect(&ctx.host.to_string(), ctx.port, cfg.clone()).await?;
        set_stage(RxStage::Handshake);
        net::ws_connect_client(&mut stream, &ctx.host.to_string(), ctx.port).await?;
        set_stage(RxStage::Negotiation);

        // 局域网测速端口（port + 1）
        let udp_sock = if ctx.port < 65535 {
            UdpSocket::bind((ctx.local_ip, ctx.port + 1)).await.ok()
        } else {
            None
        };
        let sample_fut = sample_udp(udp_sock, ctx.host);

        let mut pending: Option<wire::WireMessage> = None;
        let mut speed: Option<f64> = None;
        match timeout(Duration::from_millis(320), net::read_ws_message(&mut stream, false, 131_072)).await {
            Ok(Ok(Some(frame))) => {
                if let Some(text) = frame_text(frame) {
                    if let Ok(msg) = wire::parse(&text) {
                        if msg.kind == "action" && msg.name == "sendRequest" {
                            pending = Some(msg);
                        } else if msg.kind == "action" {
                            match msg.name.as_str() {
                                "wlanBandwidth" => {
                                    let sp = sample_fut.await;
                                    net::write_ws_text(
                                        &mut stream,
                                        &wire::wire("ack", msg.index, "wlanBandwidth", Some(json!({"speed": format!("{sp:.3}")}))),
                                        false,
                                    )
                                    .await?;
                                    speed = Some(sp);
                                }
                                "versionNegotiation" => {
                                    net::write_ws_text(
                                        &mut stream,
                                        &wire::wire("ack", msg.index, "versionNegotiation", Some(json!({"version":1,"threadLimit":1}))),
                                        false,
                                    )
                                    .await?;
                                    speed = Some(sample_fut.await);
                                }
                                _ => {
                                    net::write_ws_text(&mut stream, &wire::wire("ack", msg.index, &msg.name, None), false).await?;
                                    speed = Some(sample_fut.await);
                                }
                            }
                        } else {
                            speed = Some(sample_fut.await);
                        }
                    } else {
                        speed = Some(sample_fut.await);
                    }
                } else {
                    speed = Some(sample_fut.await);
                }
            }
            _ => {
                let sp = sample_fut.await;
                net::write_ws_text(
                    &mut stream,
                    &wire::wire("ack", 0, "wlanBandwidth", Some(json!({"speed": format!("{sp:.3}")}))),
                    false,
                )
                .await?;
                speed = Some(sp);
            }
        }
        let _ = speed;
        if pending.is_none() {
            let deadline = Instant::now() + Duration::from_secs(45);
            loop {
                if Instant::now() >= deadline {
                    return Err("等待发送请求超时".into());
                }
                let frame = net::read_ws_message(&mut stream, false, 131_072)
                    .await
                    .map_err(|e| e.to_string())?;
                let Some(frame) = frame else { return Err("对方已断开".into()) };
                let Some(text) = frame_text(frame) else { return Err("对方已断开".into()) };
                let msg = wire::parse(&text)?;
                if msg.kind != "action" {
                    continue;
                }
                match msg.name.as_str() {
                    "wlanBandwidth" => {
                        net::write_ws_text(
                            &mut stream,
                            &wire::wire("ack", msg.index, "wlanBandwidth", Some(json!({"speed":"0.000"}))),
                            false,
                        )
                        .await?;
                    }
                    "versionNegotiation" => {
                        net::write_ws_text(
                            &mut stream,
                            &wire::wire("ack", msg.index, "versionNegotiation", Some(json!({"version":1,"threadLimit":1}))),
                            false,
                        )
                        .await?;
                    }
                    "sendRequest" => {
                        pending = Some(msg);
                        break;
                    }
                    _ => {
                        net::write_ws_text(&mut stream, &wire::wire("ack", msg.index, &msg.name, None), false).await?;
                    }
                }
            }
        }
        let req = pending.ok_or("未收到 sendRequest")?;
        set_stage(RxStage::Offer);
        let payload = &req.payload;
        let task_id = json_str(payload, "id").ok_or("sendRequest 缺少任务 ID")?;
        if task_id.is_empty() || task_id.len() > 256 {
            return Err("任务 ID 无效".into());
        }
        let expected_count = payload
            .get("fileCount")
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .ok_or("sendRequest 缺少文件数量")? as usize;
        let expected_total = payload.get("totalSize").and_then(|v| v.as_u64()).ok_or("sendRequest 缺少总大小")?;
        if expected_count != ctx.count || expected_count == 0 || expected_count > MAX_COUNT {
            return Err("文件数量不一致".into());
        }
        if expected_total > 2 * 1024u64 * 1024 * 1024 * 1024 {
            return Err("文件过大".into());
        }

        let files_ui: Vec<Value> = (0..expected_count)
            .map(|_| json!({"name":"", "type":"file/*"}))
            .collect();
        emit(
            "asked",
            json!({
                "id": id,
                "sender": ctx.peer_name,
                "model": ctx.model,
                "waits": true,
                "contact": false,
                "total": expected_total,
                "files": files_ui,
            }),
        );
        set_stage(RxStage::Consent);
        let accepted = tokio::select! {
            r = &mut ans_rx => matches!(r, Ok(true)),
            _ = &mut stop_rx => false,
            _ = tokio::time::sleep(Duration::from_secs(45)) => false,
        };
        if !accepted {
            net::write_ws_text(
                &mut stream,
                &wire::wire(
                    "action",
                    101,
                    "status",
                    Some(json!({"taskId": task_id, "type": 3, "reason": "declined"})),
                ),
                false,
            )
            .await
            .ok();
            ctx.server.notify(b"3");
            return Err("__declined__".into());
        }
        net::write_ws_text(&mut stream, &wire::wire("ack", req.index, "sendRequest", None), false).await?;

        // 下载 ZIP
        set_stage(RxStage::Download);
        let cfg2 = net::make_client_config()?;
        let mut dl = net::tls_connect(&ctx.host.to_string(), ctx.port, cfg2).await?;
        let req_text = format!(
            "GET /download?taskId={} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n",
            task_id, ctx.host, ctx.port
        );
        dl.write_all(req_text.as_bytes()).await.map_err(|e| stringify_io(e))?;
        dl.flush().await.map_err(|e| stringify_io(e))?;
        let head = net::read_http_head(&mut dl, 16 * 1024).await?;
        let head_str = String::from_utf8_lossy(&head);
        let first = head_str.lines().next().unwrap_or("");
        if !first.contains(" 200 ") {
            return Err(format!("下载文件失败: {first}"));
        }
        let content_len = head_str
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<u64>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(expected_total);

        let tmp = tempfile::Builder::new()
            .prefix("niudrop-op-recv-")
            .tempfile_in(std::env::temp_dir())
            .map_err(|e| format!("创建临时文件失败: {e}"))?;
        {
            let mut out = std::fs::File::create(tmp.path()).map_err(|e| stringify_io(e))?;
            let mut got = 0u64;
            let mut last_emit = Instant::now() - Duration::from_millis(120);
            let mut buf = vec![0u8; 1024 * 1024];
            while got < content_len {
                let want = ((content_len - got) as usize).min(buf.len());
                let n = tokio::select! {
                    r = dl.read(&mut buf[..want]) => r.map_err(stringify_io)?,
                    _ = &mut stop_rx => return Err("已取消".into()),
                };
                if n == 0 {
                    return Err("文件下载不完整".into());
                }
                use std::io::Write as _;
                out.write_all(&buf[..n]).map_err(stringify_io)?;
                got += n as u64;
                if last_emit.elapsed() >= Duration::from_millis(100) || got == content_len {
                    last_emit = Instant::now();
                    emit("incoming", json!({"id": id, "done": got, "total": content_len}));
                }
            }
            out.sync_all().ok();
        }

        // 解压并落盘（CRC 校验）
        set_stage(RxStage::Unpack);
        let folder_for_extract = ctx.folder.clone();
        let id_prog = id.clone();
        let tmp_path = tmp.path().to_path_buf();
        let extracted = tokio::task::spawn_blocking(move || {
            zip::extract_archive(
                &tmp_path,
                &folder_for_extract,
                expected_count,
                expected_total,
                |done, total| {
                    emit("incoming", json!({"id": id_prog, "done": done, "total": total}));
                },
            )
        })
        .await
        .map_err(|e| format!("解压任务失败: {e}"))??;
        drop(tmp);

        net::write_ws_text(
            &mut stream,
            &wire::wire(
                "action",
                100,
                "status",
                Some(json!({"taskId": task_id, "id": task_id, "type": 1, "reason": "ok"})),
            ),
            false,
        )
        .await
        .ok();
        // 给手机 2 秒回 ack/关闭控制通道，再断开连接
        let _ = timeout(
            Duration::from_secs(2),
            net::read_ws_message(&mut stream, false, 131_072),
        )
        .await;
        Ok(extracted)
    }
    .await;

    match result {
        Ok(files) => {
            let names: Vec<String> = files.iter().map(|(n, _, _)| n.clone()).collect();
            emit("stored", json!({"id": id, "folder": ctx.folder.to_string_lossy(), "names": names}));
        }
        Err(reason) => {
            ctx.server.notify(b"3");
            let st = RxStage::from_u8(stage.load(Ordering::Relaxed));
            let stage_name = st.as_str();
            let shown = if reason == "__declined__" { "已拒绝或超时" } else { reason.as_str() };
            ble::olog(format!("接收失败 stage={stage_name} reason={shown}"));
            emit("lost", json!({"id": id, "reason": shown, "rxStage": stage_name}));
        }
    }
}

fn stringify_io(e: std::io::Error) -> String {
    e.to_string()
}

// ---------------- 发送会话 ----------------

struct OutShared {
    id: String,
    zip_path: PathBuf,
    archive_size: u64,
    offered: AtomicBool,
    downloaded: AtomicBool,
    acknowledged: AtomicBool,
    confirmed_ip: Mutex<Option<Ipv4Addr>>,
    ws_remote: Mutex<Option<Ipv4Addr>>,
    progress: Mutex<u64>,
    notify: Notify,
    error: Mutex<Option<String>>,
}

impl OutShared {
    fn fail(&self, reason: impl Into<String>) {
        let mut e = self.error.lock().unwrap();
        if e.is_none() {
            *e = Some(reason.into());
        }
        self.notify.notify_waiters();
    }
    fn set_progress(&self, done: u64, total: u64) {
        let mut p = self.progress.lock().unwrap();
        if done == *p && done != total {
            return;
        }
        *p = done;
        emit(
            "send",
            json!({"id": self.id, "state":"sending", "done": done, "total": total}),
        );
        self.notify.notify_waiters();
    }
}

async fn wait_flag<F: Fn() -> bool>(shared: &OutShared, flag: F, dur: Duration) -> bool {
    let start = Instant::now();
    loop {
        if flag() {
            return true;
        }
        if shared.error.lock().unwrap().is_some() {
            return false;
        }
        let elapsed = start.elapsed();
        if elapsed >= dur {
            return false;
        }
        let _ = timeout(dur - elapsed, shared.notify.notified()).await;
    }
}

async fn handle_out_conn(
    tcp: tokio::net::TcpStream,
    acceptor: TlsAcceptor,
    shared: Arc<OutShared>,
    total_files: usize,
    first_name: String,
    mime: String,
) {
    let Ok(remote) = tcp.peer_addr() else { return };
    let std::net::IpAddr::V4(remote_ip) = remote.ip() else {
        return;
    };
    let Ok(mut stream) = acceptor.accept(tcp).await else { return };
    let Ok(head) = net::read_http_head(&mut stream, 16 * 1024).await else { return };
    let Ok(req) = net::parse_http_head(&head) else { return };
    if req.path == "/websocket" {
        let Some(key) = req.header("sec-websocket-key") else { return };
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            net::ws_accept(key)
        );
        if stream.write_all(resp.as_bytes()).await.is_err() {
            return;
        }
        *shared.ws_remote.lock().unwrap() = Some(remote_ip);
        shared.notify.notify_waiters();
        if net::write_ws_text(&mut stream, &wire::wire("action", 0, "wlanBandwidth", None), false)
            .await
            .is_err()
        {
            return;
        }
        loop {
            let frame = match net::read_ws_message(&mut stream, true, 131_072).await {
                Ok(Some(f)) => f,
                _ => {
                    shared.notify.notify_waiters();
                    return;
                }
            };
            let Some(text) = frame_text(frame) else { return };
            let Ok(msg) = wire::parse(&text) else { continue };
            if msg.kind == "ack" {
                match msg.name.as_str() {
                    "wlanBandwidth" => {
                        let _ = net::write_ws_text(
                            &mut stream,
                            &wire::wire(
                                "action",
                                1,
                                "versionNegotiation",
                                Some(json!({"versions":[1], "version":1})),
                            ),
                            false,
                        )
                        .await;
                    }
                    "versionNegotiation" => {
                        if !wait_flag(&shared, || shared.confirmed_ip.lock().unwrap().is_some(), Duration::from_secs(10)).await {
                            shared.fail("等待局域网确认超时");
                            return;
                        }
                        let expected = *shared.confirmed_ip.lock().unwrap();
                        let actual = *shared.ws_remote.lock().unwrap();
                        if expected.is_some() && actual != expected {
                            shared.fail("局域网连接来源与手机确认的地址不一致");
                            return;
                        }
                        if !shared.offered.swap(true, Ordering::SeqCst) {
                            let payload = json!({
                                "id": shared.id,
                                "senderId": shared.id.chars().take(12).collect::<String>(),
                                "senderName": host_name(),
                                "fileName": first_name,
                                "fileCount": total_files,
                                "number": total_files.to_string(),
                                "totalSize": shared.archive_size,
                                "mimeType": mime,
                                "wlan": true,
                            });
                            let _ = net::write_ws_text(
                                &mut stream,
                                &wire::wire("action", 2, "sendRequest", Some(payload)),
                                false,
                            )
                            .await;
                        }
                    }
                    _ => {}
                }
            } else if msg.kind == "action" {
                let _ = net::write_ws_text(&mut stream, &wire::wire("ack", msg.index, &msg.name, None), false).await;
                if msg.name == "status" {
                    let tid = msg.payload.get("taskId").and_then(|v| v.as_str()).unwrap_or("");
                    if tid == shared.id || tid.is_empty() {
                        let ty = msg.payload.get("type").and_then(|v| v.as_u64()).unwrap_or(0);
                        match ty {
                            1 => {
                                shared.acknowledged.store(true, Ordering::SeqCst);
                                shared.notify.notify_waiters();
                            }
                            2 | 3 => {
                                let reason = msg
                                    .payload
                                    .get("reason")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("对方取消或拒绝");
                                shared.fail(format!("对方取消或拒绝: {reason}"));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    } else if req.path == "/download" {
        if !shared.offered.load(Ordering::SeqCst) {
            let _ = stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return;
        }
        let confirmed = *shared.confirmed_ip.lock().unwrap();
        if confirmed != Some(remote_ip) {
            let _ = stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return;
        }
        if req.query_value("taskId") != Some(shared.id.as_str()) {
            let _ = stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return;
        }
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            shared.archive_size
        );
        if stream.write_all(head.as_bytes()).await.is_err() {
            shared.fail("发送文件失败");
            return;
        }
        let Ok(mut file) = tokio::fs::File::open(&shared.zip_path).await else {
            shared.fail("读取临时压缩包失败");
            return;
        };
        let mut sent = 0u64;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            match file.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = stream.write_all(&buf[..n]).await {
                        shared.fail(format!("发送连接中断: {e}"));
                        return;
                    }
                    sent += n as u64;
                    shared.set_progress(sent, shared.archive_size);
                }
                Err(e) => {
                    shared.fail(format!("读取压缩包失败: {e}"));
                    return;
                }
            }
        }
        let _ = stream.flush().await;
        if sent != shared.archive_size {
            shared.fail("文件发送不完整");
            return;
        }
        shared.downloaded.store(true, Ordering::SeqCst);
        shared.notify.notify_waiters();
    } else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    }
}

fn host_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "NiuDrop PC".into())
}

async fn send_session(
    ctx: SendCtx,
    shared_server: Arc<OutShared>,
    mut stop_rx: oneshot::Receiver<()>,
    server_handle: std::sync::Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
) {
    let id = ctx.id.clone();
    let result: Result<(), String> = async {
        let conn = tokio::task::spawn_blocking(move || ble::connect(ctx.address))
            .await
            .map_err(|e| format!("BLE 连接任务失败: {e}"))??;
        let state_raw = conn.read_state()?;
        let state_v: Value = serde_json::from_str(&state_raw).map_err(|_| "对方状态数据无效".to_string())?;
        if state_v.get("state").and_then(|v| v.as_u64()).unwrap_or(0) != 0 {
            return Err("对方正忙".into());
        }
        let peer_pub = state_v
            .get("key")
            .and_then(|v| v.as_str())
            .ok_or("对方状态缺少公钥")?;
        let mut keys = Keys::new();
        keys.derive(peer_pub)?;
        conn.subscribe()?;
        let initial = json!({
            "key": keys.public_b64(),
            "version": keys.encrypt(VERSION)?,
            "pv": 4,
            "isFast": 0,
            "number": keys.encrypt(&ctx.count.to_string())?,
            "type": keys.encrypt(&ctx.mime)?,
            "device_name": keys.encrypt(&ctx.device_name)?,
            "random_code": keys.encrypt("")?,
        });
        conn.write(wire::compact(&initial).as_bytes())?;

        // 等待手机发来“使用 WLAN”的加密提示
        let mut hint: Option<Ipv4Addr> = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            let Some(bytes) = conn.recv_timeout(Duration::from_millis(500)) else {
                continue;
            };
            match bytes.as_slice() {
                b"3" => return Err("declined".into()),
                b"cancel" => return Err("已取消".into()),
                _ => {}
            }
            let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { continue };
            if v.get("wlan").is_some() && v.get("wlan_accept").is_none() {
                if let Some(ip_enc) = v.get("ip").and_then(|x| x.as_str()) {
                    if let Ok(ip_s) = keys.decrypt(ip_enc) {
                        if let Ok(ip) = ip_s.parse::<Ipv4Addr>() {
                            if is_private_v4(ip) {
                                hint = Some(ip);
                            }
                        }
                    }
                }
                break;
            }
        }
        if !ctx.known_ip {
            let _ = hint;
        }
        let hint_ip = hint.unwrap_or(Ipv4Addr::new(192, 168, 1, 1));
        let mut candidates: Vec<Ipv4Addr> = Vec::new();
        for ip in [ctx.preferred_ip, local_ipv4_for(hint_ip)] {
            if let Some(ip) = ip {
                if is_private_v4(ip) && !candidates.contains(&ip) {
                    candidates.push(ip);
                }
            }
        }
        if candidates.is_empty() {
            return Err("找不到可用的局域网地址".into());
        }

        let mut confirmed = false;
        for local_ip in candidates {
            if !ctx.known_ip {
                let _ = local_ip;
            }
            let cfg = net::make_server_config()?;
            let acceptor = TlsAcceptor::from(cfg);
            let listener = match TcpListener::bind((local_ip, 0)).await {
                Ok(l) => l,
                Err(_) => continue,
            };
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            if port == 0 || port == 65535 {
                continue;
            }
            let shared = shared_server.clone();
            let total_files = ctx.count;
            let first_name = ctx.first_name.clone();
            let mime = ctx.mime.clone();
            let task = tokio::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((tcp, _)) => {
                            let acc = acceptor.clone();
                            let sh = shared.clone();
                            let fnm = first_name.clone();
                            let mm = mime.clone();
                            tokio::spawn(async move {
                                handle_out_conn(tcp, acc, sh, total_files, fnm, mm).await;
                            });
                        }
                        Err(_) => break,
                    }
                }
            });
            *server_handle.lock().unwrap() = Some(task);

            // UDP 测速包
            let peer_ip = hint.unwrap_or(Ipv4Addr::new(192, 168, 1, 1));
            if port < 65535 {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await {
                        let payload = vec![0u8; 4096];
                        for _ in 0..256 {
                            let _ = sock
                                .send_to(&payload, SocketAddrV4::new(peer_ip, port + 1))
                                .await;
                            tokio::time::sleep(Duration::from_millis(1)).await;
                        }
                    }
                });
            }

            let offer = json!({
                "wlan": "wlan",
                "ip": keys.encrypt(&local_ip.to_string())?,
                "port": keys.encrypt(&port.to_string())?,
            });
            conn.write(wire::compact(&offer).as_bytes())?;

            let deadline = Instant::now() + Duration::from_secs(25);
            while Instant::now() < deadline {
                if let Some(bytes) = conn.recv_timeout(Duration::from_millis(400)) {
                    match bytes.as_slice() {
                        b"3" => return Err("declined".into()),
                        b"cancel" => return Err("已取消".into()),
                        _ => {}
                    }
                    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { continue };
                    let accept = v.get("wlan_accept").and_then(|x| x.as_bool());
                    match accept {
                        Some(true) => {
                            let ip_s = v
                                .get("ip")
                                .and_then(|x| x.as_str())
                                .and_then(|s| keys.decrypt(s).ok())
                                .and_then(|s| s.parse::<Ipv4Addr>().ok())
                                .ok_or("对方确认地址无效")?;
                            if !is_private_v4(ip_s) {
                                return Err("对方确认地址不是局域网地址".into());
                            }
                            *shared_server.confirmed_ip.lock().unwrap() = Some(ip_s);
                            shared_server.notify.notify_waiters();
                            confirmed = true;
                            break;
                        }
                        Some(false) => break,
                        None => continue,
                    }
                }
            }
            if confirmed {
                break;
            }
            if let Some(h) = server_handle.lock().unwrap().take() {
                h.abort();
            }
            *shared_server.confirmed_ip.lock().unwrap() = None;
            *shared_server.ws_remote.lock().unwrap() = None;
        }
        if !confirmed {
            return Err("对方未确认局域网连接".into());
        }

        emit(
            "send",
            json!({"id": id, "state":"sending", "done": 0, "total": ctx.total}),
        );
        let overall = Duration::from_secs(600 + (ctx.total / (32 * 1024)).min(1800));
        let start = Instant::now();
        loop {
            if let Some(e) = shared_server.error.lock().unwrap().clone() {
                return Err(e);
            }
            if shared_server.downloaded.load(Ordering::SeqCst) && shared_server.acknowledged.load(Ordering::SeqCst) {
                return Ok(());
            }
            if start.elapsed() >= overall {
                return Err("等待手机接收完成超时".into());
            }
            tokio::select! {
                _ = &mut stop_rx => {
                    conn.send_cancel();
                    return Err("已取消".into());
                }
                _ = tokio::time::sleep(Duration::from_millis(120)) => {}
            }
        }
    }
    .await;

    if let Some(h) = server_handle.lock().unwrap().take() {
        h.abort();
    }
    match result {
        Ok(()) => emit("send", json!({"id": id, "state":"sent"})),
        Err(reason) if reason == "declined" => emit("send", json!({"id": id, "state":"declined"})),
        Err(reason) => emit("send", json!({"id": id, "state":"failed", "reason": reason})),
    }
}

struct SendCtx {
    id: String,
    address: u64,
    preferred_ip: Option<Ipv4Addr>,
    known_ip: bool,
    count: usize,
    total: u64,
    first_name: String,
    mime: String,
    device_name: String,
}

// ---------------- 主循环 ----------------

#[derive(Clone)]
struct PeerEntry {
    address: u64,
    name: String,
    model: String,
    last_seen: Instant,
}

enum ActiveKind {
    Send,
    Receive,
}

struct Active {
    id: String,
    kind: ActiveKind,
    answer: Option<oneshot::Sender<bool>>,
    stop: Option<oneshot::Sender<()>>,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut folder = dirs_fallback_downloads();
    let mut preferred_ip: Option<Ipv4Addr> = None;
    let mut device_name: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--folder" if i + 1 < args.len() => {
                folder = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--address" if i + 1 < args.len() => {
                preferred_ip = args[i + 1].parse().ok();
                i += 2;
            }
            "--name" if i + 1 < args.len() => {
                let name = args[i + 1].trim();
                if !name.is_empty() {
                    device_name = Some(name.to_string());
                }
                i += 2;
            }
            _ => i += 1,
        }
    }
    let host = device_name.unwrap_or_else(host_name);
    let short_name: String = if host.chars().count() > 8 {
        host.chars().take(8).collect()
    } else {
        host.clone()
    };
    let rnd: u32 = rand::random::<u32>() & 0x00ff_ffff;
    let advertised = format!("{rnd:06x}B{}", short_name);
    let mut recv_keys = Keys::new();
    let (ble_tx, mut ble_rx) = mpsc::unbounded_channel::<ble::BleServerEvent>();
    let server = match ble::start_server(&advertised, &make_state(&recv_keys, false), ble_tx) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            ble::olog(format!("BLE 接收服务不可用: {e}"));
            return;
        }
    };

    let (scan_tx, mut scan_rx) = mpsc::unbounded_channel::<ble::BleAdvertisement>();
    if let Err(e) = ble::start_scan(scan_tx) {
        ble::olog(format!("BLE 扫描启动失败: {e}"));
    }

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Value>();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let quit = v.get("do").and_then(|x| x.as_str()) == Some("quit");
            if cmd_tx.send(v).is_err() || quit {
                break;
            }
        }
    });

    let mut peers: HashMap<String, PeerEntry> = HashMap::new();
    let mut looking = false;
    let mut discoverable = true;
    let mut recv_pending: Option<RecvPending> = None;
    let mut active: Option<Active> = None;
    let mut tasks: JoinSet<()> = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let busy = active.is_some() || recv_pending.is_some();
        server.set_busy(busy);
        server.set_state_json(make_state(&recv_keys, busy));
        tokio::select! {
            _ = tick.tick() => {
                let now = Instant::now();
                if recv_pending.as_ref().is_some_and(|p| now.duration_since(p.since) > Duration::from_secs(15)) {
                    recv_pending = None;
                    server.notify(b"cancel");
                }
                let expired: Vec<String> = peers.iter().filter(|(_, p)| now.duration_since(p.last_seen) > Duration::from_secs(10)).map(|(k, _)| k.clone()).collect();
                for id in expired {
                    peers.remove(&id);
                    emit("peer_gone", json!({"id": id}));
                }
            }
            Some(ad) = scan_rx.recv() => {
                if let Some((id, name, model)) = parse_identity(&ad) {
                    let entry = PeerEntry { address: ad.address, name: name.clone(), model: model.clone(), last_seen: Instant::now() };
                    let changed = peers.get(&id).is_none_or(|p| p.name != entry.name || p.model != entry.model || p.address != entry.address);
                    peers.insert(id.clone(), entry);
                    if looking && changed {
                        emit("peer", json!({"id": id, "name": name, "model": model}));
                    }
                }
            }
            Some(ev) = ble_rx.recv() => {
                if !discoverable {
                    continue;
                }
                match ev {
                    ble::BleServerEvent::Subscribed => {
                        server.notify(b"ready");
                    }
                    ble::BleServerEvent::Write(bytes) => {
                        if active.is_some() {
                            server.notify(b"3");
                            continue;
                        }
                        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
                            server.notify(b"3");
                            continue;
                        };
                        if let Some(pub_b64) = v.get("key").and_then(|x| x.as_str()) {
                            if recv_pending.is_some() {
                                server.notify(b"3");
                                continue;
                            }
                            // 9898 读出的公钥就是 recv_keys；握手后立即换一套新密钥供下一次连接。
                            let mut keys = std::mem::replace(&mut recv_keys, Keys::new());
                            server.set_state_json(make_state(&recv_keys, true));
                            let number_raw = if keys.derive(pub_b64).is_ok() {
                                v.get("number").and_then(|x| x.as_str()).and_then(|s| keys.decrypt(s).ok())
                            } else {
                                None
                            };
                            let Some(count) = number_raw.and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0 && *n <= MAX_COUNT) else {
                                recv_keys = Keys::new();
                                server.notify(b"3");
                                continue;
                            };
                            let peer_name = v
                                .get("device_name")
                                .and_then(|x| x.as_str())
                                .and_then(|s| keys.decrypt(s).ok())
                                .map(|s| s.chars().take(64).collect::<String>())
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| "Android 设备".into());
                            let brand = v.get("vender").and_then(|x| x.as_str()).and_then(|s| keys.decrypt(s).ok()).unwrap_or_default();
                            let kind_num = v.get("device_type").and_then(|x| x.as_str()).and_then(|s| keys.decrypt(s).ok()).unwrap_or_default();
                            let brand_l = brand.to_ascii_lowercase();
                            let brand_label = if brand_l.contains("oppo") {
                                "OPPO"
                            } else if brand_l.contains("oneplus") || brand_l.contains("一加") {
                                "一加"
                            } else if brand_l.contains("realme") || brand_l.contains("真我") {
                                "真我"
                            } else {
                                ""
                            };
                            let kind = if kind_num == "1" { "tablet" } else { "phone" };
                            let model = if brand_label.is_empty() {
                                format!("Android {kind}")
                            } else {
                                format!("{brand_label} {kind}")
                            };
                            recv_pending = Some(RecvPending { keys, count, peer_name, model, since: Instant::now() });
                            server.notify(b"6");
                            continue;
                        }
                        // 第二条写：局域网地址与端口
                        let Some(pending) = recv_pending.take() else {
                            server.notify(b"3");
                            continue;
                        };
                        if v.get("ssid").is_some() && v.get("ip").is_none() {
                            server.notify(b"3");
                            continue;
                        }
                        let Some(ip_enc) = v.get("ip").and_then(|x| x.as_str()) else {
                            server.notify(b"3");
                            continue;
                        };
                        let Some(port_enc) = v.get("port").and_then(|x| x.as_str()) else {
                            server.notify(b"3");
                            continue;
                        };
                        let host_ip = pending.keys.decrypt(ip_enc).ok().and_then(|s| s.parse::<Ipv4Addr>().ok());
                        let port = pending.keys.decrypt(port_enc).ok().and_then(|s| s.parse::<u16>().ok());
                        let (Some(host_ip), Some(port)) = (host_ip, port) else {
                            server.notify(b"3");
                            continue;
                        };
                        if !is_private_v4(host_ip) || port == 0 {
                            server.notify(b"3");
                            continue;
                        }
                        let local_ip = local_ipv4_for(host_ip).or(preferred_ip).unwrap_or(Ipv4Addr::new(127, 0, 0, 1));
                        if v.get("wlan").is_some() {
                            if let Ok(ip_enc) = pending.keys.encrypt(&local_ip.to_string()) {
                                server.notify(wire::compact(&json!({"wlan":"wlan","wlan_accept":true,"ip":ip_enc})).as_bytes());
                            }
                        }
                        let id = format!("op:{}", uuid::Uuid::new_v4().simple());
                        let (stop_tx, stop_rx) = oneshot::channel();
                        let (ans_tx, ans_rx) = oneshot::channel();
                        let ctx = RecvCtx {
                            id: id.clone(),
                            folder: folder.clone(),
                            host: host_ip,
                            port,
                            local_ip,
                            count: pending.count,
                            peer_name: pending.peer_name,
                            model: pending.model,
                            server: server.clone(),
                        };
                        active = Some(Active { id, kind: ActiveKind::Receive, answer: Some(ans_tx), stop: Some(stop_tx) });
                        tasks.spawn(recv_session(ctx, ans_rx, stop_rx));
                    }
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd.get("do").and_then(|x| x.as_str()).unwrap_or("") {
                    "config" => {
                        if let Some(v) = cmd.get("values") {
                            if let Some(d) = v.get("discoverable").and_then(|x| x.as_bool()) {
                                discoverable = d;
                            }
                        }
                    }
                    "look" => {
                        looking = cmd.get("on").and_then(|x| x.as_bool()).unwrap_or(false);
                        if !looking {
                            for id in peers.keys().cloned().collect::<Vec<_>>() {
                                emit("peer_gone", json!({"id": id}));
                            }
                            peers.clear();
                        } else {
                            for (id, p) in &peers {
                                emit("peer", json!({"id": id, "name": p.name, "model": p.model}));
                            }
                        }
                    }
                    "answer" => {
                        let id = cmd.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        let accept = cmd.get("accept").and_then(|x| x.as_bool()).unwrap_or(false);
                        if let Some(a) = active.as_mut() {
                            if a.id == id && matches!(a.kind, ActiveKind::Receive) {
                                if let Some(tx) = a.answer.take() {
                                    let _ = tx.send(accept);
                                }
                            }
                        }
                    }
                    "cancel" => {
                        let id = cmd.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        let match_all = id.is_empty();
                        let matched = active.as_ref().is_some_and(|a| match_all || a.id == id);
                        if matched {
                            let mut a = active.take().unwrap();
                            let active_id = a.id.clone();
                            match a.kind {
                                ActiveKind::Receive => {
                                    if let Some(tx) = a.answer.take() {
                                        let _ = tx.send(false);
                                    }
                                    tasks.abort_all();
                                    server.notify(b"cancel");
                                    emit("lost", json!({"id": active_id, "reason": "已取消"}));
                                }
                                ActiveKind::Send => {
                                    if let Some(tx) = a.stop.take() {
                                        let _ = tx.send(());
                                    }
                                    tasks.abort_all();
                                    emit("send", json!({"id": active_id, "state":"failed", "reason":"cancelled"}));
                                }
                            }
                            recv_pending = None;
                        } else {
                            recv_pending = None;
                        }
                    }
                    "send" => {
                        if active.is_some() || recv_pending.is_some() {
                            emit("send", json!({"id": cmd.get("id").cloned().unwrap_or(Value::Null), "state":"failed", "reason":"busy"}));
                            continue;
                        }
                        let id = cmd.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        let peer_id = cmd.get("peer").and_then(|x| x.as_str()).unwrap_or("");
                        let files: Vec<PathBuf> = cmd
                            .get("files")
                            .and_then(|x| x.as_array())
                            .map(|a| a.iter().filter_map(|v| v.as_str()).map(PathBuf::from).collect())
                            .unwrap_or_default();
                        let Some(peer) = peers.get(peer_id).cloned() else {
                            emit("send", json!({"id": id, "state":"failed", "reason":"设备已离线"}));
                            continue;
                        };
                        if files.is_empty() {
                            emit("send", json!({"id": id, "state":"failed", "reason":"没有选择文件"}));
                            continue;
                        }
                        emit("send", json!({"id": id, "state":"asking"}));
                        let zip_tmp = match tempfile::Builder::new().prefix("niudrop-op-send-").tempfile_in(std::env::temp_dir()) {
                            Ok(t) => t.into_temp_path(),
                            Err(e) => {
                                emit("send", json!({"id": id, "state":"failed", "reason": format!("创建临时文件失败: {e}")}));
                                continue;
                            }
                        };
                        let mime = mime_for(&files);
                        let first_name = files[0].file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        let total = match zip::create_archive(&files, &zip_tmp) {
                            Ok(t) => t,
                            Err(e) => {
                                emit("send", json!({"id": id, "state":"failed", "reason": e}));
                                continue;
                            }
                        };
                        let archive_size = std::fs::metadata(&zip_tmp).map(|m| m.len()).unwrap_or(total);
                        let shared = Arc::new(OutShared {
                            id: id.clone(),
                            zip_path: zip_tmp.to_path_buf(),
                            archive_size,
                            offered: AtomicBool::new(false),
                            downloaded: AtomicBool::new(false),
                            acknowledged: AtomicBool::new(false),
                            confirmed_ip: Mutex::new(None),
                            ws_remote: Mutex::new(None),
                            progress: Mutex::new(0),
                            notify: Notify::new(),
                            error: Mutex::new(None),
                        });
                        let (stop_tx, stop_rx) = oneshot::channel();
                        let server_handle = Arc::new(Mutex::new(None));
                        let ctx = SendCtx {
                            id: id.clone(),
                            address: peer.address,
                            preferred_ip,
                            known_ip: preferred_ip.is_some(),
                            count: files.len(),
                            total,
                            first_name,
                            mime,
                            device_name: host.clone(),
                        };
                        active = Some(Active { id, kind: ActiveKind::Send, answer: None, stop: Some(stop_tx) });
                        tasks.spawn(async move {
                            send_session(ctx, shared, stop_rx, server_handle).await;
                            drop(zip_tmp);
                        });
                    }
                    "quit" => break,
                    _ => {}
                }
            }
            Some(res) = tasks.join_next() => {
                let _ = res;
                if let Some(a) = active.as_ref() {
                    let _ = a;
                }
                active = None;
                server.set_busy(false);
            }
        }
    }
}

fn make_state(keys: &Keys, busy: bool) -> String {
    wire::compact(&json!({
        "state": if busy { 1 } else { 0 },
        "key": keys.public_b64(),
        "version": VERSION,
        "isFast": 0,
        "pv": 4,
    }))
}

fn dirs_fallback_downloads() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile).join("Downloads").join("NiuDrop");
        let _ = std::fs::create_dir_all(&p);
        return p;
    }
    std::env::temp_dir().join("NiuDrop")
}