// SPDX-License-Identifier: GPL-3.0-only
//! NiuDrop 的 Quick Share 协议 worker 进程。
//! 与主程序通过 stdin/stdout 的 JSON 行通信，事件格式与 OPPO/华为/小米 worker 一致。

mod ble_adv;

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use quickshare_core::channel::{
    ChannelAction, ChannelDirection, ChannelMessage, TransferType,
};
use quickshare_core::{
    DeviceType, EndpointInfo, OutboundPayload, RQS, SendInfo, State, Visibility,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};

fn emit(event: &str, mut payload: Value) {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("event".into(), Value::String(event.to_string()));
    }
    println!("{payload}");
    let _ = std::io::stdout().flush();
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == key)
        .map(|w| w[1].clone())
}

fn device_model(kind: Option<&DeviceType>) -> &'static str {
    match kind {
        Some(DeviceType::Phone) => "Android 手机",
        Some(DeviceType::Tablet) => "Android 平板",
        Some(DeviceType::Laptop) => "电脑",
        _ => "Quick Share 设备",
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let device_name = arg_value(&args, "--name")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "NiuDrop".to_string());
    let folder = arg_value(&args, "--folder").unwrap_or_else(|| {
        std::env::var("USERPROFILE")
            .map(|p| format!("{p}\\Downloads"))
            .unwrap_or_else(|_| ".".to_string())
    });

    let mut download_folder = folder.clone();
    let mut rqs = RQS::new(
        Visibility::Visible,
        None,
        Some(PathBuf::from(&download_folder)),
    );
    let mut msg_rx = rqs.message_sender.subscribe();
    let (disc_tx, mut disc_rx) = broadcast::channel::<EndpointInfo>(64);
    let (send_tx, _) = match rqs.run().await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("Quick Share 启动失败: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = rqs.discovery(disc_tx) {
        eprintln!("Quick Share 发现服务启动失败: {e}");
    }
    ble_adv::start(device_name.clone());

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Value>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let quit = v.get("do").and_then(|x| x.as_str()) == Some("quit");
            if cmd_tx.send(v).is_err() || quit {
                break;
            }
        }
    });

    let mut peers: HashMap<String, (String, String, String)> = HashMap::new();
    let mut looking = true;
    // 已收到入站请求但尚未结束的连接（按 ChannelMessage.id，即远端 ip:port）
    let mut active_inbound: HashSet<String> = HashSet::new();
    // 当前正在发送的任务 ID（与 OutboundRequest 的 state.id 一致）
    let mut active_out: Option<String> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = tick.tick() => {}
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                let action = cmd.get("do").and_then(|x| x.as_str()).unwrap_or("");
                match action {
                    "quit" => break,
                    "config" => {
                        if let Some(v) = cmd.get("values") {
                            if let Some(f) = v.get("folder").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                                download_folder = f.to_string();
                                rqs.set_download_path(Some(PathBuf::from(f)));
                            }
                        }
                    }
                    "look" => {
                        looking = cmd.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                        if looking {
                            for (id, (name, model, _)) in peers.iter() {
                                emit("peer", json!({"id": id, "name": name, "model": model}));
                            }
                        }
                    }
                    "answer" => {
                        let id = cmd.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        let accept = cmd.get("accept").and_then(|x| x.as_bool()).unwrap_or(false);
                        if !id.is_empty() {
                            let _ = rqs.message_sender.send(ChannelMessage {
                                id: id.to_string(),
                                direction: ChannelDirection::FrontToLib,
                                action: Some(if accept { ChannelAction::AcceptTransfer } else { ChannelAction::RejectTransfer }),
                                ..Default::default()
                            });
                        }
                    }
                    "cancel" => {
                        let id = cmd.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        if !id.is_empty() {
                            let _ = rqs.message_sender.send(ChannelMessage {
                                id: id.clone(),
                                direction: ChannelDirection::FrontToLib,
                                action: Some(ChannelAction::CancelTransfer),
                                ..Default::default()
                            });
                            if active_out.as_deref() == Some(id.as_str()) {
                                active_out = None;
                            }
                        }
                    }
                    "send" => {
                        let job_id = cmd.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        let peer_id = cmd.get("peer").and_then(|x| x.as_str()).unwrap_or("");
                        let files: Vec<String> = cmd
                            .get("files")
                            .and_then(|x| x.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                            .unwrap_or_default();
                        if job_id.is_empty() {
                            continue;
                        }
                        if active_out.is_some() {
                            emit("send", json!({"id": job_id, "state": "failed", "reason": "已有发送任务进行中"}));
                            continue;
                        }
                        let Some((_, _, peer_addr)) = peers.get(peer_id).cloned() else {
                            emit("send", json!({"id": job_id, "state": "failed", "reason": "设备已离线"}));
                            continue;
                        };
                        let existing: Vec<String> = files
                            .into_iter()
                            .filter(|f| std::path::Path::new(f).is_file())
                            .collect();
                        if existing.is_empty() {
                            emit("send", json!({"id": job_id, "state": "failed", "reason": "没有可发送的文件"}));
                            continue;
                        }
                        let total: u64 = existing
                            .iter()
                            .filter_map(|f| std::fs::metadata(f).ok())
                            .map(|m| m.len())
                            .sum();
                        emit("send", json!({"id": job_id, "state": "asking", "total": total}));
                        let send_info = SendInfo {
                            id: job_id.clone(),
                            name: device_name.clone(),
                            addr: peer_addr,
                            ob: OutboundPayload::Files(existing),
                        };
                        match send_tx.try_send(send_info) {
                            Ok(()) => { active_out = Some(job_id); }
                            Err(e) => {
                                emit("send", json!({"id": job_id, "state": "failed", "reason": format!("发送通道繁忙: {e}")}));
                            }
                        }
                    }
                    _ => {}
                }
            }
            ev = disc_rx.recv() => {
                let Ok(ei) = ev else { continue };
                if ei.present == Some(true) {
                    let id = format!("qs:{}", ei.id);
                    let name = ei.name.clone().unwrap_or_else(|| "Android 设备".into());
                    let model = device_model(ei.rtype.as_ref()).to_string();
                    let addr = ei.id.clone();
                    let changed = peers.get(&id).is_none_or(|p| p.0 != name || p.1 != model);
                    peers.insert(id.clone(), (name.clone(), model.clone(), addr));
                    if looking && changed {
                        emit("peer", json!({"id": id, "name": name, "model": model}));
                    }
                } else if !ei.id.is_empty() {
                    let id = format!("qs:{}", ei.id);
                    if peers.remove(&id).is_some() {
                        emit("peer_gone", json!({"id": id}));
                    }
                }
            }
            m = msg_rx.recv() => {
                let Ok(msg) = m else { continue };
                if msg.direction != ChannelDirection::LibToFront {
                    continue;
                }
                let id = msg.id.clone();
                let state = msg.state.clone();
                let is_outbound = matches!(msg.rtype, Some(TransferType::Outbound))
                    || (msg.rtype.is_none() && active_out.as_deref() == Some(id.as_str()));
                if is_outbound {
                    match state {
                        Some(State::SendingFiles) => {
                            let meta = msg.meta.clone().unwrap_or_default();
                            emit("send", json!({
                                "id": id,
                                "state": "sending",
                                "done": meta.ack_bytes,
                                "total": meta.total_bytes,
                            }));
                        }
                        Some(State::Finished) => {
                            emit("send", json!({"id": id, "state": "sent"}));
                            if active_out.as_deref() == Some(id.as_str()) { active_out = None; }
                        }
                        Some(State::Rejected) => {
                            emit("send", json!({"id": id, "state": "declined"}));
                            if active_out.as_deref() == Some(id.as_str()) { active_out = None; }
                        }
                        Some(State::Cancelled) => {
                            emit("send", json!({"id": id, "state": "cancelled"}));
                            if active_out.as_deref() == Some(id.as_str()) { active_out = None; }
                        }
                        Some(State::Disconnected) => {
                            emit("send", json!({"id": id, "state": "failed", "reason": "连接中断或对方不在线"}));
                            if active_out.as_deref() == Some(id.as_str()) { active_out = None; }
                        }
                        _ => {}
                    }
                    continue;
                }
                // 入站连接事件
                match state {
                    Some(State::WaitingForUserConsent) => {
                        if active_inbound.insert(id.clone()) {
                            let meta = msg.meta.clone().unwrap_or_default();
                            let sender = meta.source.as_ref()
                                .map(|s| s.name.clone())
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| "Android 设备".into());
                            let files = meta.files.clone().unwrap_or_default();
                            emit("asked", json!({
                                "id": id,
                                "sender": sender,
                                "total": meta.total_bytes,
                                "files": files,
                            }));
                        }
                    }
                    Some(State::ReceivingFiles) => {
                        let meta = msg.meta.clone().unwrap_or_default();
                        emit("incoming", json!({
                            "id": id,
                            "done": meta.ack_bytes,
                            "total": meta.total_bytes,
                        }));
                    }
                    Some(State::Finished) => {
                        let meta = msg.meta.clone().unwrap_or_default();
                        let names = meta.files.clone().unwrap_or_default();
                        let folder = meta.destination.clone().unwrap_or_else(|| download_folder.clone());
                        emit("stored", json!({
                            "id": id,
                            "names": names,
                            "folder": folder,
                        }));
                        active_inbound.remove(&id);
                    }
                    Some(State::Cancelled) | Some(State::Rejected) | Some(State::Disconnected) => {
                        if active_inbound.remove(&id) {
                            let reason = match state {
                                Some(State::Cancelled) => "已取消",
                                Some(State::Rejected) => "已拒绝",
                                _ => "连接已断开",
                            };
                            emit("lost", json!({"id": id, "reason": reason}));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    rqs.stop().await;
}