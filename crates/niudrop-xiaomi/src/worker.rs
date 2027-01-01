// SPDX-License-Identifier: MIT
//! 小米互传 worker：基于 MIT 许可的 `mi-core` 实现 Lyra 发现、会话与 MiShare 文件传输，
//! 对外保持 NiuDrop 原有的标准输入/输出 JSON 协议。

use crate::ble;
use crate::launch::LaunchOptions;
use anyhow::{Context, Result, anyhow, ensure};
use mi_core::discovery::{DeviceEndpoint, MdnsEvent, MdnsWatcher};
use mi_core::mishare::{FileInfo, MiShare, OfferConfirmFn, TransferEvent, TransferTask};
use mi_core::{Account, ConnectOptions, Session};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PEERS: usize = 64;

fn emit(value: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 判断程序目录是否可写；与主程序一致，优先使用安装目录下 `data`。
fn writable_dir(dir: &Path) -> bool {
    std::fs::create_dir_all(dir).is_ok()
        && std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(".mi-write-test"))
            .map(|_| {
                let _ = std::fs::remove_file(dir.join(".mi-write-test"));
            })
            .is_ok()
}

fn data_dir() -> Result<PathBuf> {
    if let Some(parent) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        let data = parent.join("data");
        if writable_dir(&data) {
            return Ok(data);
        }
    }
    let base = std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow!("LOCALAPPDATA missing"))?;
    Ok(PathBuf::from(base).join("NiuDrop"))
}

struct Job {
    task: TransferTask,
}

type Jobs = Arc<Mutex<HashMap<String, Job>>>;
type Confirms = Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>;

struct Peer {
    id: String,
    ep: DeviceEndpoint,
    session: Option<Session>,
    connecting: bool,
    attempts: u32,
    retry_at: Instant,
    recv_task: Option<JoinHandle<()>>,
    pending_sends: VecDeque<(String, Vec<PathBuf>)>,
}

impl Peer {
    fn new(id: String, ep: DeviceEndpoint) -> Self {
        Self {
            id,
            ep,
            session: None,
            connecting: false,
            attempts: 0,
            retry_at: Instant::now(),
            recv_task: None,
            pending_sends: VecDeque::new(),
        }
    }

    fn live(&self) -> bool {
        self.session.as_ref().is_some_and(|s| !s.is_closed())
    }

    fn id_for(ep: &DeviceEndpoint) -> String {
        format!("mlx:{}", ep.instance)
    }

    fn display_name(&self) -> String {
        if self.ep.name.trim().is_empty() {
            self.ep.ip.to_string()
        } else {
            self.ep.name.clone()
        }
    }
}

fn connect_options(device_name: &str) -> ConnectOptions {
    ConnectOptions {
        device_name: device_name.to_string(),
        timeout: CONNECT_TIMEOUT,
        // NiuDrop 不处理跨设备剪贴板；继续对外通告会导致 HyperOS 2 自动发起
        // clipboard 通道，10 秒无响应后把整条物理连接一起拆掉，打断大文件传输。
        publish_clipboard: false,
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
async fn receive_loop(
    id: String,
    session: Session,
    peer_name: String,
    peer_ip: Ipv4Addr,
    folder: PathBuf,
    device_name: String,
    jobs: Jobs,
    confirms: Confirms,
) {
    while !session.is_closed() {
        let job_id = format!("xlyra:{}", uuid::Uuid::new_v4());
        let mishare = MiShare::new(session.clone(), device_name.clone());
        let announced = Arc::new(AtomicBool::new(false));
        let announced_for_cb = announced.clone();
        let confirms_for_cb = confirms.clone();
        let id_for_cb = job_id.clone();
        let name_for_cb = peer_name.clone();
        let addr_for_cb = peer_ip.to_string();
        let sender_for_cb = id.clone();
        let confirm: OfferConfirmFn = Arc::new(move |files: &[FileInfo]| {
            let (tx, rx) = oneshot::channel();
            let list: Vec<Value> = files
                .iter()
                .map(|f| json!({"name": f.name, "size": f.size}))
                .collect();
            let total: u64 = files.iter().map(|f| f.size).sum();
            lock(&confirms_for_cb).insert(id_for_cb.clone(), tx);
            announced_for_cb.store(true, Ordering::Release);
            emit(json!({
                "event": "asked",
                "id": id_for_cb,
                "sender": name_for_cb,
                "model": "Xiaomi HyperOS",
                "address": addr_for_cb,
                "peer": sender_for_cb,
                "files": list,
                "total": total,
                "waits": true,
                "trusted": true
            }));
            rx
        });

        let task = mishare.receive_files_with_confirm(folder.clone(), true, Some(confirm));
        lock(&jobs).insert(
            job_id.clone(),
            Job {
                task: task.clone(),
            },
        );
        let mut events = task.subscribe();
        let mut failed_fast = false;
        let mut session_ended = false;
        let started = Instant::now();
        loop {
            match events.recv().await {
                Ok(TransferEvent::Progress {
                    transferred, total, ..
                }) => {
                    announced.store(true, Ordering::Release);
                    emit(json!({
                        "event": "incoming",
                        "id": job_id,
                        "done": transferred,
                        "total": total
                    }));
                }
                Ok(TransferEvent::Complete(summary)) => {
                    let names: Vec<String> = summary
                        .files
                        .iter()
                        .filter_map(|f| {
                            f.path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                        })
                        .collect();
                    emit(json!({
                        "event": "stored",
                        "id": job_id,
                        "folder": folder.to_string_lossy(),
                        "names": names
                    }));
                    break;
                }
                Ok(TransferEvent::Cancelled) => {
                    emit(json!({"event": "lost", "id": job_id, "reason": "cancelled"}));
                    failed_fast = true;
                    break;
                }
                Ok(TransferEvent::Failed(reason)) => {
                    // 上一笔传输完成后手机正常断开连接时，重新挂起的空闲接收会报
                    // inbound channel wait interrupted: channel closed；此时还没向界面
                    // 宣告过任何接收任务，静默结束即可，不能当成传输失败提示用户。
                    if !announced.load(Ordering::Acquire)
                        && (session.is_closed()
                            || reason.contains("inbound channel wait interrupted")
                            || reason.contains("connection is closed"))
                    {
                        session_ended = true;
                        break;
                    }
                    emit(json!({"event": "lost", "id": job_id, "reason": reason}));
                    failed_fast = started.elapsed() < Duration::from_secs(2);
                    break;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
        lock(&jobs).remove(&job_id);
        lock(&confirms).remove(&job_id);
        if session_ended || session.is_closed() {
            break;
        }
        if failed_fast {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }
}

fn spawn_send(
    id: String,
    session: Session,
    paths: Vec<PathBuf>,
    device_name: String,
    jobs: Jobs,
) {
    let task = MiShare::new(session, device_name).send_files(paths);
    lock(&jobs).insert(
        id.clone(),
        Job {
            task: task.clone(),
        },
    );
    tokio::spawn(async move {
        let mut events = task.subscribe();
        loop {
            match events.recv().await {
                Ok(TransferEvent::Progress {
                    transferred, total, ..
                }) => {
                    emit(json!({
                        "event": "send",
                        "id": id,
                        "state": "sending",
                        "done": transferred,
                        "total": total
                    }));
                }
                Ok(TransferEvent::Complete(_)) => {
                    emit(json!({"event": "send", "id": id, "state": "sent"}));
                    break;
                }
                Ok(TransferEvent::Cancelled) => {
                    emit(json!({"event": "send", "id": id, "state": "cancelled"}));
                    break;
                }
                Ok(TransferEvent::Failed(reason)) => {
                    let low = reason.to_ascii_lowercase();
                    if low.contains("cancel") {
                        emit(json!({"event": "send", "id": id, "state": "cancelled"}));
                    } else {
                        emit(json!({"event": "send", "id": id, "state": "failed", "reason": reason}));
                    }
                    break;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    emit(json!({
                        "event": "send",
                        "id": id,
                        "state": "failed",
                        "reason": "transfer task ended without result"
                    }));
                    break;
                }
            }
        }
        lock(&jobs).remove(&id);
    });
}

struct ConnectResult {
    id: String,
    result: std::result::Result<Session, String>,
}

pub async fn run(opts: LaunchOptions) -> Result<()> {
    // 诊断日志：写入 NiuDrop 自己的 data/logs（走 mi-core 的 rotating writer）。
    mi_core::common::logging::init_logging("info");
    let device_name = if opts.device_name.trim().is_empty() {
        "NiuDrop".to_string()
    } else {
        opts.device_name.clone()
    };
    let folder = PathBuf::from(&opts.save_folder);
    std::fs::create_dir_all(&folder).context("create receive folder")?;

    let account_dir = data_dir()?.join("xiaomi-account");
    let account = Account::load(&account_dir)
        .await
        .map_err(|e| anyhow!("加载小米账号失败: {e:#}"))?;
    ensure!(
        account.device_type == Account::PC_DEVICE_TYPE,
        "invalid PC identity (expected DeviceType=4)"
    );
    ble::advertise(account.short_id(), device_name.clone());

    let (mdns_watcher, mut mdns_events) = MdnsWatcher::start();
    let mut watcher = mdns_watcher;

    let (commands_tx, mut commands_rx) = mpsc::channel::<Value>(64);
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::stdin().lock().lines().map_while(std::result::Result::ok) {
            match serde_json::from_str::<Value>(&line) {
                Ok(v) => {
                    if commands_tx.blocking_send(v).is_err() {
                        break;
                    }
                }
                Err(_) => continue,
            }
        }
    });

    let (connect_tx, mut connect_rx) = mpsc::channel::<ConnectResult>(64);
    let jobs: Jobs = Arc::new(Mutex::new(HashMap::new()));
    let confirms: Confirms = Arc::new(Mutex::new(HashMap::new()));
    let mut peers: HashMap<String, Peer> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);


    loop {
        tokio::select! {
            Some(ev) = mdns_events.recv() => {
                match ev {
                    MdnsEvent::Upsert(ep) => {
                        if ep.ip.octets()[..3] == [192, 168, 49] {
                            continue;
                        }
                        let id = Peer::id_for(&ep);
                        if !peers.contains_key(&id) && peers.len() >= MAX_PEERS {
                            continue;
                        }
                        let entry = peers.entry(id.clone()).or_insert_with(|| Peer::new(id.clone(), ep.clone()));
                        entry.ep = ep.clone();
                        if entry.attempts > 0 && !entry.live() {
                            // 设备重新出现后尽快重连
                            entry.retry_at = Instant::now();
                        }
                        emit(json!({
                            "event": "peer",
                            "protocol": "xiaomi-lyra",
                            "id": id,
                            "name": entry.display_name(),
                            "model": "Xiaomi HyperOS",
                            "address": ep.ip
                        }));
                    }
                    MdnsEvent::Removed { instance } => {
                        let id = format!("mlx:{instance}");
                        let keep = peers.get(&id).is_some_and(Peer::live);
                        if keep {
                            // 活跃会话期间的短暂 goodbye 不丢弃设备
                            continue;
                        }
                        if let Some(mut p) = peers.remove(&id) {
                            // 不强行中止：等 receive_loop 把最后的 Complete/Failed 事件发完自行退出
                            let _ = p.recv_task.take();
                            emit(json!({"event": "peer_gone", "id": id}));
                        }
                    }
                    MdnsEvent::NetworkChanged(_) => {
                        watcher.refresh();
                    }
                }
            }
            Some(res) = connect_rx.recv() => {
                let ConnectResult { id, result } = res;
                let Some(peer) = peers.get_mut(&id) else {
                    if let Ok(s) = result { tokio::spawn(async move { let _ = s.close().await; }); }
                    continue;
                };
                peer.connecting = false;
                match result {
                    Ok(session) => {
                        peer.session = Some(session.clone());
                        peer.attempts = 0;
                        peer.retry_at = Instant::now();
                        // 旧会话的 receive_loop 需自行收尾并发完 stored/lost 事件，不能立即 abort
                        let _ = peer.recv_task.take();
                        let peer_name = peer.display_name();
                        let peer_ip = peer.ep.ip;
                        let recv = tokio::spawn(receive_loop(
                            id.clone(),
                            session.clone(),
                            peer_name,
                            peer_ip,
                            folder.clone(),
                            device_name.clone(),
                            jobs.clone(),
                            confirms.clone(),
                        ));
                        peer.recv_task = Some(recv);
                        let pending: Vec<(String, Vec<PathBuf>)> = peer.pending_sends.drain(..).collect();
                        for (sid, paths) in pending {
                            spawn_send(sid, session.clone(), paths, device_name.clone(), jobs.clone());
                        }
                    }
                    Err(err) => {
                        peer.attempts = peer.attempts.saturating_add(1);
                        // 退避 2/4/8/15 秒，避免对暂不支持连接的设备反复重试
                        let secs = (1u64 << peer.attempts.min(4)).min(15);
                        peer.retry_at = Instant::now() + Duration::from_secs(secs);
                        let pending: Vec<(String, Vec<PathBuf>)> = peer.pending_sends.drain(..).collect();
                        for (sid, _) in pending {
                            emit(json!({
                                "event": "send",
                                "id": sid,
                                "state": "failed",
                                "reason": format!("连接小米设备失败: {err}")
                            }));
                        }
                    }
                }
            }
            command = commands_rx.recv() => {
                let Some(v) = command else { break };
                let id = v["id"].as_str().unwrap_or_default().to_string();
                match v["do"].as_str().unwrap_or_default() {
                    "quit" => break,
                    "answer" => {
                        let accept = v["accept"].as_bool().unwrap_or(false);
                        let tx = lock(&confirms).remove(&id);
                        if let Some(tx) = tx {
                            let _ = tx.send(accept);
                        }
                    }
                    "cancel" => {
                        if let Some(job) = lock(&jobs).get(&id) {
                            job.task.cancel();
                        }
                    }
                    "send" => {
                        let peer_id = v["peer"].as_str().unwrap_or_default().to_string();
                        let paths: Vec<PathBuf> = v["files"]
                            .as_array()
                            .map(|a| a.iter().filter_map(|x| x.as_str()).map(PathBuf::from).collect())
                            .unwrap_or_default();
                        if paths.is_empty() {
                            emit(json!({"event":"send","id":id,"state":"failed","reason":"only files"}));
                            continue;
                        }
                        let Some(peer) = peers.get_mut(&peer_id) else {
                            emit(json!({"event":"send","id":id,"state":"failed","reason":"peer_gone"}));
                            continue;
                        };
                        emit(json!({"event":"send","id":id,"state":"asking"}));
                        if let Some(session) = peer.session.as_ref().filter(|s| !s.is_closed()).cloned() {
                            spawn_send(id, session, paths, device_name.clone(), jobs.clone());
                        } else {
                            peer.pending_sends.push_back((id.clone(), paths));
                            peer.retry_at = Instant::now();
                            if !peer.connecting {
                                peer.connecting = true;
                                let ep = peer.ep.clone();
                                let acc = account.clone();
                                let dev = device_name.clone();
                                let tx = connect_tx.clone();
                                let pid = peer_id.clone();
                                tokio::spawn(async move {
                                    let result = match tokio::time::timeout(CONNECT_TIMEOUT, Session::connect(&acc, &ep, connect_options(&dev))).await {
                                        Ok(Ok(s)) => Ok(s),
                                        Ok(Err(e)) => Err(format!("{e:#}")),
                                        Err(_) => Err("连接超时".to_string()),
                                    };
                                    let _ = tx.send(ConnectResult { id: pid, result }).await;
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ = tick.tick() => {
                let now = Instant::now();
                // 断开的会话清理并允许重连
                for peer in peers.values_mut() {
                    if peer.session.is_some() && !peer.live() {
                        peer.session = None;
                        // 旧 receive_loop 需把完成/失败事件发完再退出，不能在这里 abort
                        let _ = peer.recv_task.take();
                        peer.retry_at = now;
                    }
                    if peer.session.is_none() && !peer.connecting && !peer.pending_sends.is_empty() {
                        // 有待发送任务时无视退避，立刻重连
                        peer.retry_at = now;
                    }
                    if peer.session.is_none() && !peer.connecting && now >= peer.retry_at && !peer.ep.instance.is_empty() {
                        peer.connecting = true;
                        let ep = peer.ep.clone();
                        let acc = account.clone();
                        let dev = device_name.clone();
                        let tx = connect_tx.clone();
                        let pid = peer.id.clone();
                        tokio::spawn(async move {
                            let result = match tokio::time::timeout(CONNECT_TIMEOUT, Session::connect(&acc, &ep, connect_options(&dev))).await {
                                Ok(Ok(s)) => Ok(s),
                                Ok(Err(e)) => Err(format!("{e:#}")),
                                Err(_) => Err("连接超时".to_string()),
                            };
                            let _ = tx.send(ConnectResult { id: pid, result }).await;
                        });
                    }
                }
            }
        }
    }

    for peer in peers.values_mut() {
        if let Some(t) = peer.recv_task.take() { t.abort(); }
        if let Some(s) = peer.session.take() { let _ = s.close().await; }
    }
    Ok(())
}