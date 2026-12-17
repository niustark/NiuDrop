#![windows_subsystem = "windows"]
mod input;
use input::Edit;

use gpui::prelude::*;
use gpui::{
    div, px, rgb, size, svg, App, Bounds, Context, ExternalPaths, FontWeight, Render,
    SharedString, Window, WindowBounds, WindowKind, WindowOptions,
};
use gpui_platform::application;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

const WHITE: u32 = 0xffffff;
const FG: u32 = 0x1b1b1f;
const MUTED: u32 = 0x8b8b93;
const LINE: u32 = 0xececef;
const SOFT: u32 = 0xf4f4f6;
/// 仿 NekoDrop：开关/主按钮用深炭灰，不再用亮绿色
const CHARCOAL: u32 = 0x3f3f44;
const PRIMARY: u32 = 0x2c2c33;

/// NekoDrop 16×16 设备图标（icons.ts 1:1 复刻），渲染时用 text_color 着色
const SVG_PHONE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="4.3" y="1.4" width="7.4" height="13.2" rx="1.6"/><path d="M7 12.4h2"/></g></svg>"##;
const SVG_TABLET: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="1.4" y="3" width="13.2" height="10" rx="1.6"/><path d="M6.8 11.3h2.4"/></g></svg>"##;
const SVG_LAPTOP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="10" height="7.4" rx="1"/><path d="M1.3 12.8h13.4"/></g></svg>"##;
const SVG_DESKTOP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="1.6" y="2.2" width="12.8" height="8.8" rx="1.1"/><path d="M8 11v2.6M5.2 13.8h5.6"/></g></svg>"##;

// ---- NekoDrop 导航/通用图标（16×16，1:1 复刻）----
const SVG_MENU: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round"><path d="M2.6 4.2h10.8M2.6 8h10.8M2.6 11.8h10.8"/></g></svg>"##;
const SVG_HOME: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M2.2 7.4L8 2.5l5.8 4.9v5.4c0 .6-.5 1-1 1H3.2c-.6 0-1-.4-1-1z"/><path d="M6.3 13.8V9.2h3.4v4.6"/></g></svg>"##;
const SVG_SETTINGS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M6.9 1.6h2.2l.4 1.8 1.2.7 1.8-.6 1.1 1.9-1.4 1.3v1.4l1.4 1.3-1.1 1.9-1.8-.6-1.2.7-.4 1.8H6.9l-.4-1.8-1.2-.7-1.8.6-1.1-1.9 1.4-1.3V7.3L1.4 6l1.1-1.9 1.8.6 1.2-.7z"/><circle cx="8" cy="8" r="2"/></g></svg>"##;
const SVG_TRANSFER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M2 5.4h11.6M10.8 2.6l2.8 2.8-2.8 2.8"/><path d="M14 10.6H2.4M5.2 7.8L2.4 10.6l2.8 2.8"/></g></svg>"##;
const SVG_INFO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"><circle cx="8" cy="8" r="6.3"/><path d="M8 7.2v4.1"/></g><circle cx="8" cy="4.9" r=".9" fill="#000"/></svg>"##;
const SVG_CLOSE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></g></svg>"##;
const SVG_RECEIVED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M8 1.5v10m-4-4 4 4 4-4M3 14h10" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
const SVG_SENT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M8 12V2m-4 4 4-4 4 4M3 14h10" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
const SVG_COPY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="5.2" y="5.2" width="8.6" height="8.6" rx="1.4"/><path d="M10.8 5.2V3.6c0-.8-.6-1.4-1.4-1.4H3.6c-.8 0-1.4.6-1.4 1.4v5.8c0 .8.6 1.4 1.4 1.4h1.6"/></g></svg>"##;
const SVG_ADD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"><path d="M8 2.6v10.8M2.6 8h10.8"/></g></svg>"##;
const SVG_PASTE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="2.6" width="10" height="11.8" rx="1.4"/><path d="M6 2.6V1.8h4v.8M6 2.6h4v1.4H6z"/></g></svg>"##;

fn nav_svg(data: &'static str, size_px: f32, color: u32) -> impl IntoElement {
    svg()
        .data(data.as_bytes())
        .size(px(size_px))
        .text_color(rgb(color))
}

/// "auto" 在 NekoDrop 里按笔记本处理
fn host_kind(choice: &str) -> &'static str {
    match choice {
        "desktop" => "desktop",
        _ => "laptop",
    }
}

/// 设备图标（NekoDrop 的 deviceKindIcon）：laptop / desktop / tablet / phone
fn device_svg(kind: &str, size_px: f32, color: u32) -> impl IntoElement {
    let data: &'static str = match kind {
        "desktop" => SVG_DESKTOP,
        "laptop" => SVG_LAPTOP,
        "tablet" => SVG_TABLET,
        _ => SVG_PHONE,
    };
    svg()
        .data(data.as_bytes())
        .size(px(size_px))
        .text_color(rgb(color))
}

/// 判断对端是平板还是手机（用于 1:1 复刻的 tablet / phone 图标）
fn peer_kind(p: &PeerInfo) -> &'static str {
    let m = p.model.to_ascii_lowercase();
    let n = p.name.to_ascii_lowercase();
    if m.contains("tablet") || m.contains("pad") || n.contains("pad") || n.contains("tablet") {
        "tablet"
    } else {
        "phone"
    }
}

const TAG_HW: u8 = 1;
const TAG_MI: u8 = 2;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Transfer,
    General,
    About,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    device_name: String,
    folder: String,
    huawei: bool,
    xiaomi: bool,
    /// 本机图标：auto | desktop | laptop
    device_icon: String,
    /// 进度旁显示每秒传输量
    show_speed: bool,
    /// 拖动文件时显示悬浮窗
    drag_float: bool,
    /// 默认停靠位置：right | left | top | bottom
    dock_edge: String,
    /// 默认发送设备（peer id 列表）
    default_devices: Vec<String>,
    /// 自动接收：off | contacts | all
    auto_accept: String,
    /// 始终允许的设备（peer id 列表）
    always_allow: Vec<String>,
    /// 收到文件后：自动复制收到的文本
    copy_received_text: bool,
    /// 收到文件后：保留文件时间
    keep_file_time: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: "NIU".into(),
            folder: r"D:\Backup\Downloads\Niudrop".into(),
            huawei: true,
            xiaomi: true,
            device_icon: "auto".into(),
            show_speed: true,
            drag_float: true,
            dock_edge: "right".into(),
            default_devices: Vec::new(),
            auto_accept: "off".into(),
            always_allow: Vec::new(),
            copy_received_text: false,
            keep_file_time: false,
        }
    }
}

#[derive(Clone)]
struct PeerInfo {
    id: String,
    name: String,
    model: String,
    proto: &'static str, // "huawei" | "xiaomi"
}

#[derive(Clone)]
struct HistItem {
    name: String,
    folder: String,
    peer: String,
    path: String,
    /// 0 = 收到, 1 = 发出
    dir: u8,
}

struct Incoming {
    id: String,
    sender: String,
    total: u64,
    done: u64,
    count: usize,
    state: u8, // 0 = 等待确认, 1 = 已接受/传输中
    proto: &'static str, // "huawei" | "xiaomi"，来自发起 asked 事件的 worker
    speed: f64,
    sample: Option<(u64, std::time::Instant)>,
}

fn config_dir() -> PathBuf {
    // 配置放程序所在目录，不写 C 盘用户目录
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn load_settings() -> Settings {
    let p = config_dir().join("settings.json");
    let mut s = std::fs::read_to_string(p)
        .ok()
        .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
        .unwrap_or_default();
    if s.folder.eq_ignore_ascii_case(r"D:\Backup\Downloads\niudrop") {
        s.folder = r"D:\Backup\Downloads\Niudrop".into();
    }
    s
}

fn save_settings(s: &Settings) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(dir.join("settings.json"), text);
    }
}

fn local_ipv4() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    if s.connect("8.8.8.8:80").is_err() {
        let _ = s.connect("223.5.5.5:80");
    }
    match s.local_addr().ok()? {
        std::net::SocketAddr::V4(v4) => Some(*v4.ip()),
        _ => None,
    }
}

fn worker_exe(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(std::path::Path::new(".")).join(name)
}

fn spawn_worker(
    exe: &PathBuf,
    args: &[String],
    tag: u8,
    tx: Sender<(u8, Value)>,
) -> Result<(Child, ChildStdin), String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().ok_or("无法打开子进程 stdin")?;
    let stdout = child.stdout.take().ok_or("无法打开子进程 stdout")?;
    let stderr = child.stderr.take();
    let tx_out = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let _ = tx_out.send((tag, v));
            }
        }
    });
    if let Some(err) = stderr {
        let tx_err = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx_err.send((tag, json!({"event":"log","message":line})));
            }
        });
    }
    Ok((child, stdin))
}

struct NiuDrop {
    page: Page,
    settings: Settings,
    ip: Option<Ipv4Addr>,
    prefix: u8,
    peers: Vec<PeerInfo>,
    history: Vec<HistItem>,
    incoming: Option<Incoming>,
    notice: String,
    hw_status: String,
    mi_status: String,
    hw_child: Option<Child>,
    hw_in: Option<ChildStdin>,
    mi_child: Option<Child>,
    mi_in: Option<ChildStdin>,
    rx: Receiver<(u8, Value)>,
    tx: Sender<(u8, Value)>,
    name_edit: gpui::Entity<Edit>,
    folder_edit: gpui::Entity<Edit>,
    demo_peer: bool,
    send_speed: f64,
    send_sample: Option<(u64, std::time::Instant)>,
    selected_default: Option<String>,
    docked: bool,
    rail_open: bool,
    hist_tab: u8,
    show_all_history: bool,
    pending_send: Option<(String, Vec<String>)>,
    hw_last_try: Option<std::time::Instant>,
    mi_last_try: Option<std::time::Instant>,
}

impl NiuDrop {
    fn cmd_to(&mut self, proto: &str, v: Value) {
        let slot = if proto == "huawei" {
            self.hw_in.as_mut()
        } else {
            self.mi_in.as_mut()
        };
        if let Some(w) = slot {
            let _ = writeln!(w, "{v}");
            let _ = w.flush();
        }
    }

    fn stop_huawei(&mut self) {
        if let Some(mut w) = self.hw_in.take() {
            let _ = writeln!(w, "{}", json!({"do":"quit"}));
        }
        if let Some(mut c) = self.hw_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn stop_xiaomi(&mut self) {
        if let Some(mut w) = self.mi_in.take() {
            let _ = writeln!(w, "{}", json!({"do":"quit"}));
        }
        if let Some(mut c) = self.mi_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn start_huawei(&mut self, cx: &mut Context<Self>) {
        self.stop_huawei();
        self.hw_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.hw_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("nekodrop-huaweishare.exe");
        if !exe.exists() {
            self.hw_status = "缺少 nekodrop-huaweishare.exe".into();
            return;
        }
        let _ = std::fs::create_dir_all(&self.settings.folder);
        let args = vec![
            "--name".to_string(),
            self.settings.device_name.clone(),
            "--folder".to_string(),
            self.settings.folder.clone(),
            "--address".to_string(),
            ip.to_string(),
            "--prefix".to_string(),
            self.prefix.to_string(),
        ];
        match spawn_worker(&exe, &args, TAG_HW, self.tx.clone()) {
            Ok((c, w)) => {
                self.hw_child = Some(c);
                self.hw_in = Some(w);
                let cfg = json!({"do":"config","values":{"discoverable": true}});
                self.cmd_to("huawei", cfg);
                self.cmd_to("huawei", json!({"do":"look","on":true}));
                self.hw_status = format!("运行中 · {}（UDP 5684 / TCP 38791）", ip);
            }
            Err(e) => self.hw_status = format!("启动失败: {e}"),
        }
        cx.notify();
    }

    fn start_xiaomi(&mut self, cx: &mut Context<Self>) {
        self.stop_xiaomi();
        self.mi_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.mi_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("nekodrop-xiaomi.exe");
        if !exe.exists() {
            self.mi_status = "缺少 nekodrop-xiaomi.exe".into();
            return;
        }
        let account = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("nekodrop")
            .join("xiaomi-account");
        if !account.join("device.json").exists() && !account.exists() {
            self.mi_status = "未找到小米账号凭据（复用 NekoDrop 登录的 xiaomi-account）".into();
            return;
        }
        let _ = std::fs::create_dir_all(&self.settings.folder);
        let args = vec![
            "--address".to_string(),
            ip.to_string(),
            "--prefix".to_string(),
            self.prefix.to_string(),
            "--name".to_string(),
            self.settings.device_name.clone(),
            "--folder".to_string(),
            self.settings.folder.clone(),
            "--lyra".to_string(),
        ];
        match spawn_worker(&exe, &args, TAG_MI, self.tx.clone()) {
            Ok((c, w)) => {
                self.mi_child = Some(c);
                self.mi_in = Some(w);
                self.mi_status = format!("运行中 · {}（mDNS Lyra）", ip);
            }
            Err(e) => self.mi_status = format!("启动失败: {e}"),
        }
        cx.notify();
    }

    fn apply_transfer_switches(&mut self, cx: &mut Context<Self>) {
        save_settings(&self.settings);
        if self.settings.huawei && self.hw_child.is_none() {
            self.start_huawei(cx);
        } else if !self.settings.huawei {
            self.stop_huawei();
            self.hw_status = "已关闭".into();
        }
        if self.settings.xiaomi && self.mi_child.is_none() {
            self.start_xiaomi(cx);
        } else if !self.settings.xiaomi {
            self.stop_xiaomi();
            self.mi_status = "已关闭".into();
        }
        cx.notify();
    }

    fn send_dropped_files(&mut self, files: Vec<String>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        let defaults = self.settings.default_devices.clone();
        let mut targets: Vec<PeerInfo> = if defaults.is_empty() {
            Vec::new()
        } else {
            self.peers
                .iter()
                .filter(|p| defaults.contains(&p.id))
                .cloned()
                .collect()
        };
        if targets.is_empty() {
            targets = self.peers.first().cloned().into_iter().collect();
        }
        if targets.is_empty() {
            self.notice = "没有已发现的设备，先把手机/平板打开互传".into();
            cx.notify();
            return;
        }
        for peer in targets {
            self.send_files(peer.proto, peer.id.clone(), files.clone(), cx);
        }
    }

    fn send_files(&mut self, proto: &str, peer_id: String, files: Vec<String>, cx: &mut Context<Self>) {
        let id = format!(
            "send-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let peer_name = self
            .peers
            .iter()
            .find(|p| p.id == peer_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| peer_id.clone());
        self.pending_send = Some((peer_name, files.clone()));
        self.cmd_to(
            proto,
            json!({"do":"send","id":id,"peer":peer_id,"files":files}),
        );
        self.notice = format!("正在发送 {} 个文件…", files.len());
        cx.notify();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while let Ok((tag, v)) = self.rx.try_recv() {
            let event = v["event"].as_str().unwrap_or("");
            match event {
                "peer" => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    let name = v["name"].as_str().unwrap_or("设备").to_string();
                    let model = v["model"].as_str().unwrap_or("").to_string();
                    let proto: &'static str = if tag == TAG_HW { "huawei" } else { "xiaomi" };
                    if let Some(p) = self.peers.iter_mut().find(|p| p.id == id) {
                        p.name = name;
                        p.model = model;
                    } else {
                        self.peers.push(PeerInfo {
                            id,
                            name,
                            model,
                            proto,
                        });
                    }
                }
                "peer_gone" => {
                    let id = v["id"].as_str().unwrap_or_default();
                    self.peers.retain(|p| p.id != id);
                }
                "asked" => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    let sender = v["sender"].as_str().unwrap_or("设备").to_string();
                    let total = v["total"].as_u64().unwrap_or(0);
                    let count = v["files"].as_array().map(|a| a.len()).unwrap_or(0);
                    let proto: &'static str = if tag == TAG_HW { "huawei" } else { "xiaomi" };
                    // 上一张确认卡还没处理就被新请求覆盖时，先替它拒绝，避免对面干等
                    if let Some(old) = self.incoming.take() {
                        if old.state == 0 {
                            self.cmd_to(old.proto, json!({"do":"answer","id":old.id,"accept":false}));
                        }
                    }
                    self.incoming = Some(Incoming {
                        id,
                        sender,
                        total,
                        done: 0,
                        count,
                        state: 0,
                        proto,
                        speed: 0.0,
                        sample: None,
                    });
                    // 自动接收策略
                    let id2 = self.incoming.as_ref().map(|i| i.id.clone()).unwrap_or_default();
                    let peer_id = v["peer"].as_str().unwrap_or_default();
                    let sender_now = self.incoming.as_ref().map(|i| i.sender.clone()).unwrap_or_default();
                    let allowed = self.settings.always_allow.iter().any(|x| {
                        x == &sender_now || x == peer_id || Some(x.as_str()) == v["address"].as_str()
                    });
                    let auto = self.settings.auto_accept == "all"
                        || (self.settings.auto_accept == "contacts" && allowed)
                        || allowed;
                    if auto {
                        self.cmd_to(proto, json!({"do":"answer","id":id2,"accept":true}));
                        if let Some(inc) = self.incoming.as_mut() {
                            inc.state = 1;
                        }
                    }
                }
                "incoming" => {
                    if let Some(inc) = self.incoming.as_mut() {
                        if inc.id == v["id"].as_str().unwrap_or_default() {
                            let done = v["done"].as_u64().unwrap_or(0);
                            let now = std::time::Instant::now();
                            match inc.sample {
                                Some((prev_done, prev_t)) => {
                                    let dt = now.duration_since(prev_t).as_secs_f64();
                                    if dt >= 0.25 && done >= prev_done {
                                        inc.speed = (done - prev_done) as f64 / dt;
                                        inc.sample = Some((done, now));
                                    }
                                }
                                None => inc.sample = Some((done, now)),
                            }
                            inc.done = done;
                            inc.total = v["total"].as_u64().unwrap_or(inc.total);
                            inc.state = 1;
                        }
                    }
                }
                "stored" => {
                    let names: Vec<String> = v["names"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    let folder = v["folder"]
                        .as_str()
                        .unwrap_or(&self.settings.folder)
                        .to_string();
                    let sender = self
                        .incoming
                        .as_ref()
                        .map(|i| i.sender.clone())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "附近设备".into());
                    for n in names.iter().take(20) {
                        let full = std::path::Path::new(&folder)
                            .join(n)
                            .to_string_lossy()
                            .to_string();
                        // 自动复制收到的文本：收到纯文本文件时写入剪贴板
                        if self.settings.copy_received_text {
                            let ext = std::path::Path::new(n.as_str())
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|e| e.to_ascii_lowercase());
                            if matches!(ext.as_deref(), Some("txt" | "text" | "md" | "log")) {
                                if let Ok(meta) = std::fs::metadata(&full) {
                                    if meta.len() <= 512 * 1024 {
                                        if let Ok(text) = std::fs::read_to_string(&full) {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(text),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        self.history.insert(
                            0,
                            HistItem {
                                name: n.clone(),
                                folder: folder.clone(),
                                peer: sender.clone(),
                                path: full,
                                dir: 0,
                            },
                        );
                    }
                    if self.history.len() > 50 {
                        self.history.truncate(50);
                    }
                    if self.incoming.as_ref().is_some_and(|inc| Some(inc.id.as_str()) == v["id"].as_str() || v["id"].is_null()) {
                        self.incoming = None;
                    }
                    self.notice = format!("已收到 {} 个文件 → {}", names.len().max(1), folder);
                }
                "lost" => {
                    if self.incoming.as_ref().is_none_or(|inc| Some(inc.id.as_str()) == v["id"].as_str() || v["id"].is_null()) {
                        self.incoming = None;
                    }
                    self.notice = format!(
                        "传输取消或中断: {}",
                        v["reason"].as_str().unwrap_or("")
                    );
                }
                "busy" => {}
                "send" => {
                    let state = v["state"].as_str().unwrap_or("");
                    if state != "sending" {
                        self.send_sample = None;
                        self.send_speed = 0.0;
                    }
                    self.notice = match state {
                        "asking" => "等待对方确认…".into(),
                        "sending" => {
                            let d = v["done"].as_u64().unwrap_or(0);
                            let t = v["total"].as_u64().unwrap_or(0);
                            let now = std::time::Instant::now();
                            match self.send_sample {
                                Some((pd, pt)) => {
                                    let dt = now.duration_since(pt).as_secs_f64();
                                    if dt >= 0.25 && d >= pd {
                                        self.send_speed = (d - pd) as f64 / dt;
                                        self.send_sample = Some((d, now));
                                    }
                                }
                                None => self.send_sample = Some((d, now)),
                            }
                            if self.settings.show_speed {
                                format!(
                                    "发送中 {:.1} / {:.1} MB · {:.1} MB/s",
                                    d as f64 / 1048576.0,
                                    t as f64 / 1048576.0,
                                    self.send_speed / 1048576.0
                                )
                            } else {
                                format!("发送中 {:.1} / {:.1} MB", d as f64 / 1048576.0, t as f64 / 1048576.0)
                            }
                        }
                        "sent" => {
                            if let Some((peer, files)) = self.pending_send.take() {
                                for f in files.into_iter().rev().take(20) {
                                    let p = std::path::PathBuf::from(&f);
                                    let name = p
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| f.clone());
                                    let folder = p
                                        .parent()
                                        .map(|d| d.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    self.history.insert(
                                        0,
                                        HistItem {
                                            name,
                                            folder,
                                            peer: peer.clone(),
                                            path: f,
                                            dir: 1,
                                        },
                                    );
                                }
                                if self.history.len() > 50 {
                                    self.history.truncate(50);
                                }
                            }
                            "已发送".into()
                        }
                        "declined" => "对方拒绝了".into(),
                        "failed" => format!("发送失败: {}", v["reason"].as_str().unwrap_or("")),
                        other => format!("发送: {other}"),
                    };
                }
                "log" => {
                    let msg = v["message"].as_str().unwrap_or("").trim().to_string();
                    if !msg.is_empty() {
                        let is_err = msg.contains("10048")
                            || msg.to_ascii_lowercase().contains("addrinuse")
                            || msg.to_ascii_lowercase().contains("address already in use")
                            || msg.starts_with("Error");
                        let shown: String = msg.chars().take(90).collect();
                        if tag == TAG_HW {
                            if is_err {
                                self.hw_status = if msg.contains("10048") || msg.to_ascii_lowercase().contains("addrinuse") {
                                    "端口 5684 被占用（NekoDrop 的华为分享还在运行）· 退出 NekoDrop 后会自动重试".into()
                                } else {
                                    format!("启动失败 · {shown}")
                                };
                            } else {
                                self.hw_status = format!("运行中 · {shown}");
                            }
                        } else if is_err {
                            self.mi_status = format!("启动失败 · {shown}");
                        } else {
                            self.mi_status = format!("运行中 · {shown}");
                        }
                    }
                }
                _ => {}
            }
        }
        let mut dead = false;
        if let Some(c) = self.hw_child.as_mut() {
            if let Ok(Some(st)) = c.try_wait() {
                self.hw_child = None;
                self.hw_in = None;
                if self.settings.huawei && !self.hw_status.contains("端口 5684") && !self.hw_status.starts_with("启动失败") {
                    self.hw_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        }
        if let Some(c) = self.mi_child.as_mut() {
            if let Ok(Some(st)) = c.try_wait() {
                self.mi_child = None;
                self.mi_in = None;
                if self.settings.xiaomi && !self.mi_status.starts_with("启动失败") {
                    self.mi_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        }
        // 端口被占用 / 子进程意外退出时，每 5 秒自动重试一次（例如退出 NekoDrop 后自动恢复）
        let retry_due = |t: Option<std::time::Instant>| {
            t.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(5))
        };
        if self.settings.huawei
            && self.hw_child.is_none()
            && self.hw_in.is_none()
            && retry_due(self.hw_last_try)
        {
            self.start_huawei(cx);
            dead = true;
        }
        if self.settings.xiaomi
            && self.mi_child.is_none()
            && self.mi_in.is_none()
            && retry_due(self.mi_last_try)
        {
            self.start_xiaomi(cx);
            dead = true;
        }
        if dead {
            cx.notify();
        }
    }
}

impl Drop for NiuDrop {
    fn drop(&mut self) {
        self.stop_huawei();
        self.stop_xiaomi();
    }
}

// ---------- 小部件 ----------

fn icon(ch: &str, size: f32, color: u32) -> impl IntoElement {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(SharedString::from(ch.to_string()))
}

fn rail_item(id: (&'static str, usize), svg_data: &'static str, active: bool, cx: &mut Context<NiuDrop>, page: Page) -> impl IntoElement {
    let base = div()
        .id(("rail", id.1))
        .w(px(40.))
        .h(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .cursor_pointer()
        .when(active, |d| d.bg(rgb(0xf0f0f2)))
        .hover(|d| d.bg(rgb(0xf5f5f7)));
    let fg = if active { FG } else { 0x8a8a92 };
    base.child(nav_svg(svg_data, 18., fg))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.page = page;
            cx.notify();
        }))
}

fn chip_button_icon(id: (&'static str, usize), data: &'static str, text: &str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("chip", id.1))
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(0xdedee3))
        .bg(rgb(WHITE))
        .text_size(px(12.))
        .text_color(rgb(0x3a3a40))
        .cursor_pointer()
        .child(nav_svg(data, 13., 0x4a4a52))
        .child(SharedString::from(text.to_string()))
}

fn chip_button(id: (&'static str, usize), text: &str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("chip", id.1))
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(0xdedee3))
        .bg(rgb(WHITE))
        .text_size(px(12.5))
        .text_color(rgb(0x3a3a40))
        .cursor_pointer()
        .child(SharedString::from(text.to_string()))
}

fn ring(size_px: f32, color: u32, child: impl IntoElement) -> impl IntoElement {
    div()
        .w(px(size_px))
        .h(px(size_px))
        .rounded_full()
        .border_1()
        .border_color(rgb(color))
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}

fn toggle_switch(on: bool) -> impl IntoElement {
    div()
        .w(px(40.))
        .h(px(22.))
        .rounded_full()
        .bg(rgb(if on { CHARCOAL } else { 0xd0d0d6 }))
        .flex()
        .items_center()
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded_full()
                .bg(rgb(WHITE))
                .ml(px(if on { 20. } else { 3. })),
        )
}

/// 分段控件（NekoDrop .nd-segment-box / .nd-segment）：选中淡灰底 + 深色强调文字，可带图标
fn segment(id: (&'static str, usize), text: &str, active: bool, icon: Option<(&'static str, u32)>) -> gpui::Stateful<gpui::Div> {
    let fg = if active { PRIMARY } else { 0x6b6b73 };
    let mut d = div()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(px(6.))
        .when(active, |d| d.bg(rgb(0xececee)))
        .text_size(px(12.))
        .text_color(rgb(fg))
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .cursor_pointer();
    if let Some((kind, color)) = icon {
        d = d.child(device_svg(kind, 13., if active { PRIMARY } else { color }));
    }
    d.child(SharedString::from(text.to_string()))
}

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1048576.0)
}

fn open_url(url: &str) {
    let _ = Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

const LICENSE_TEXT: &str = include_str!("../LICENSE");
const THIRD_PARTY_TEXT: &str = include_str!("../THIRD-PARTY-NOTICES.txt");

/// 把许可文本写到配置目录（程序目录）并用记事本打开
fn show_license_file(name: &str, content: &str, notice: &mut String) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(name);
    match std::fs::write(&path, content) {
        Ok(()) => {
            let _ = Command::new("notepad.exe").arg(&path).spawn();
            *notice = format!("已打开 {name}：{}", path.display());
        }
        Err(e) => *notice = format!("写入 {name} 失败：{e}"),
    }
}

/// 读取 NekoDrop 共用的小米账号 ID（%LOCALAPPDATA%\nekodrop\xiaomi-account\credentials.json）
fn xiaomi_account_label() -> String {
    let p = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("nekodrop")
        .join("xiaomi-account")
        .join("credentials.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            let uid = &v["UserId"];
            if let Some(n) = uid.as_u64() {
                Some(n.to_string())
            } else {
                uid.as_str().filter(|s| !s.is_empty()).map(String::from)
            }
        })
        .unwrap_or_else(|| "未登录".into())
}

impl NiuDrop {
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(46.))
            .px(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(0xf3f3f5))
            .when(!self.rail_open, |d| {
                d.child(
                    div()
                        .id("rail-toggle")
                        .w(px(26.))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(0xf0f0f2)))
                        .child(nav_svg(SVG_MENU, 17., 0x6f6f77))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.rail_open = true;
                            cx.notify();
                        })),
                )
            })
            .child(device_svg(
                host_kind(&self.settings.device_icon),
                16.,
                0x3a3a40,
            ))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("NiuDrop"),
            )
            .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(CHARCOAL)))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.5))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "已就绪 · {} · {}",
                        self.settings.device_name,
                        self.ip.map(|i| i.to_string()).unwrap_or_else(|| "无网络".into())
                    )),
            )
            .child(div().flex_grow(1.).h(px(1.)))
            .child(nav_svg(SVG_CLOSE, 13., 0x6f6f77))
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(56.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(6.))
            .pb(px(10.))
            .gap(px(6.))
            .bg(rgb(WHITE))
            .border_r_1()
            .border_color(rgb(0xf3f3f5))
            .child(
                div()
                    .id("rail-toggle")
                    .w(px(40.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(0xf0f0f2)))
                    .child(nav_svg(SVG_MENU, 18., 0x6f6f77))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail_open = false;
                        cx.notify();
                    })),
            )
            .child(div().w(px(26.)).h(px(1.)).bg(rgb(0xe6e6ec)).my(px(2.)))
            .child(rail_item(("h", 0), SVG_HOME, self.page == Page::Home, cx, Page::Home))
            .child(rail_item(("t", 1), SVG_TRANSFER, self.page == Page::Transfer, cx, Page::Transfer))
            .child(rail_item(("g", 2), SVG_SETTINGS, self.page == Page::General, cx, Page::General))
            .child(div().flex_grow(1.).h(px(1.)))
            .child(div().w(px(26.)).h(px(1.)).bg(rgb(0xe6e6ec)).mb(px(2.)))
            .child(rail_item(("a", 3), SVG_INFO, self.page == Page::About, cx, Page::About))
    }

    fn home_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let peer_count = self.peers.len() + if self.demo_peer { 1 } else { 0 };
        let mut col = div()
            .id("home-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("附近的设备"),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .rounded(px(5.))
                            .bg(rgb(SOFT))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(format!("{peer_count}")),
                    ),
            );

        // 雷达：同心圆 + 中央本机圆盘 + 环上设备节点（图标/名称/协议）
        let peers_snapshot = self.peers.clone();
        let host = host_kind(&self.settings.device_icon);
        let cy = 165.0_f32;
        let cx_ = 188.0_f32;
        let radius = 100.0_f32;
        let mut radar = div()
            .relative()
            .w_full()
            .h(px(330.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(WHITE))
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(0.))
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ring(
                        240.,
                        0xeaeaee,
                        ring(
                            164.,
                            0xeaeaee,
                            div()
                                .w(px(76.))
                                .h(px(76.))
                                .rounded_full()
                                .bg(rgb(0xf2f2f4))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(58.))
                                        .h(px(58.))
                                        .rounded_full()
                                        .bg(rgb(0xf7f7f8))
                                        .border_1()
                                        .border_color(rgb(PRIMARY))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(device_svg(host, 24., FG)),
                                ),
                        ),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top(px(cy + 38.0))
                    .left(px(0.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0x4a4a52))
                            .child("本机"),
                    ),
            );
        let n = peers_snapshot.len().min(4);
        for (i, p) in peers_snapshot.iter().take(4).enumerate() {
            let angle = (-90.0_f32 + i as f32 * (360.0 / n.max(1) as f32)).to_radians();
            let px_c = cx_ + radius * angle.cos();
            let py_c = cy + radius * angle.sin();
            let kind = peer_kind(p);
            let proto_label = if p.proto == "huawei" { "华为分享" } else { "小米互传" };
            radar = radar
                .child(
                    div()
                        .absolute()
                        .left(px(px_c - 25.0))
                        .top(px(py_c - 25.0))
                        .w(px(50.))
                        .h(px(50.))
                        .rounded_full()
                        .bg(rgb(WHITE))
                        .border_1()
                        .border_color(rgb(0xdcdce2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(device_svg(kind, 24., FG)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(px_c - 58.0))
                        .top(px(py_c + 28.0))
                        .w(px(116.))
                        .flex()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(FG))
                                .whitespace_nowrap()
                                .truncate()
                                .child(p.name.clone()),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(px_c - 58.0))
                        .top(px(py_c + 45.0))
                        .w(px(116.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(MUTED))
                                .child(proto_label),
                        ),
                );
        }
        if peers_snapshot.is_empty() {
            radar = radar.child(
                div()
                    .absolute()
                    .top(px(10.))
                    .left(px(0.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("等待手机/平板出现… 打开系统分享即可"),
                    ),
            );
        }
        col = col.child(radar);

        // 接收确认 / 进度
        if let Some(inc) = self.incoming.as_ref() {
            let sender = inc.sender.clone();
            let id = inc.id.clone();
            let proto = inc.proto;
            let show_speed = self.settings.show_speed;
            let (state, count, total, done) = (inc.state, inc.count, inc.total, inc.done);
            let speed = inc.speed;
            let mut card = div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child(format!("{sender} 想要发送 {count} 个文件（{} MB）", mb(total))),
                );
            if state == 0 {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("accept")
                                .h(px(30.))
                                .px(px(14.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .bg(rgb(PRIMARY))
                                .text_color(rgb(WHITE))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .child("接受")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.cmd_to(proto, json!({"do":"answer","id":id,"accept":true}));
                                        if let Some(i) = this.incoming.as_mut() {
                                            i.state = 1;
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("decline")
                                .h(px(30.))
                                .px(px(14.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(0xdedee3))
                                .bg(rgb(WHITE))
                                .text_color(rgb(0x3a3a40))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .child("拒绝")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.cmd_to(proto, json!({"do":"answer","id":id,"accept":false}));
                                        this.incoming = None;
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            } else {
                let pct = if total > 0 { done * 100 / total } else { 0 };
                let text = if show_speed && speed > 0.0 {
                    format!(
                        "传输中：{} MB / {} MB ({}%) · {:.1} MB/s",
                        mb(done),
                        mb(total),
                        pct,
                        speed / 1048576.0
                    )
                } else {
                    format!("传输中：{} MB / {} MB ({}%)", mb(done), mb(total), pct)
                };
                card = card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(0x3a3a40))
                        .child(text),
                );
            }
            col = col.child(card);
        }

        // 拖放区：拖放文件到这里 / 或直接拖到上方设备 + 添加文件 + 粘贴
        let drop = div()
            .id("dropzone")
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_dashed()
            .border_color(rgb(0xd9d9df))
            .bg(rgb(WHITE))
            .px(px(10.))
            .py(px(9.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.))
            .child(
                div()
                    .w(px(34.))
                    .h(px(34.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(nav_svg(SVG_RECEIVED, 16., 0x4a4a52)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_grow(1.)
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child("拖放文件到这里"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(MUTED))
                            .child("或直接拖到上方设备"),
                    ),
            )
            .child(
                chip_button_icon(("addfiles", 1), SVG_ADD, "添加文件").on_click(cx.listener(
                    |this, _, _, cx| {
                        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: true,
                            prompt: None,
                        });
                        cx.spawn(async move |weak, cx| {
                            if let Ok(Ok(Some(paths))) = rx.await {
                                let files: Vec<String> = paths
                                    .iter()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .collect();
                                let _ = weak.update(cx, |app, cx| app.send_dropped_files(files, cx));
                            }
                        })
                        .detach();
                        let _ = this;
                    },
                )),
            )
            .child(
                chip_button_icon(("paste", 2), SVG_PASTE, "粘贴").on_click(cx.listener(|this, _, _, cx| {
                    let mut files: Vec<String> = Vec::new();
                    if let Some(item) = cx.read_from_clipboard() {
                        for e in item.entries {
                            match e {
                                gpui::ClipboardEntry::ExternalPaths(p) => {
                                    for path in p.paths() {
                                        files.push(path.to_string_lossy().to_string());
                                    }
                                }
                                gpui::ClipboardEntry::String(s) => {
                                    for line in s.text.lines() {
                                        let t = line.trim().trim_matches('"');
                                        if !t.is_empty() && std::path::Path::new(t).exists() {
                                            files.push(t.to_string());
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if files.is_empty() {
                        this.notice = "剪贴板里没有可发送的文件".into();
                        cx.notify();
                    } else {
                        this.send_dropped_files(files, cx);
                    }
                })),
            )
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                this.send_dropped_files(files, cx);
            }));
        col = col.child(drop);

        if !self.notice.is_empty() {
            col = col.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(0x3a3a40))
                    .child(self.notice.clone()),
            );
        }

        // 最近收到 / 最近发送 + 全部历史
        let tab = self.hist_tab;
        let show_all = self.show_all_history;
        let tabs_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(2.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0xdedee3))
                    .bg(rgb(WHITE))
                    .p(px(2.))
                    .child(
                        segment(("ht", 0), "最近收到", tab == 0, None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hist_tab = 0;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        segment(("ht", 1), "最近发送", tab == 1, None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hist_tab = 1;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(div().flex_grow(1.).h(px(1.)))
            .child(
                chip_button(("allhist", 1), if show_all { "收起历史" } else { "全部历史" }).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.show_all_history = !this.show_all_history;
                        cx.notify();
                    }),
                ),
            );
        col = col.child(tabs_row);

        let items: Vec<HistItem> = self
            .history
            .iter()
            .filter(|h| h.dir == tab)
            .cloned()
            .collect();
        if items.is_empty() {
            col = col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(0xa0a0a8))
                    .child(if tab == 0 { "还没有收到文件" } else { "还没有发送记录" }),
            );
        } else {
            let limit = if show_all { 50 } else { 3 };
            for (i, h) in items.iter().take(limit).enumerate() {
                let path = h.path.clone();
                let folder = h.folder.clone();
                let path_copy = path.clone();
                let is_recv = h.dir == 0;
                let mut row = div()
                    .id(("hist", i))
                    .w_full()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(nav_svg(if is_recv { SVG_RECEIVED } else { SVG_SENT }, 14., 0x5a5a62))
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(0x2c2c33))
                            .child(format!("{} · {}", h.peer, h.name)),
                    )
                    .child(
                        div()
                            .id(("histcopy", i))
                            .w(px(26.))
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(0xdedee3))
                            .bg(rgb(WHITE))
                            .cursor_pointer()
                            .child(nav_svg(SVG_COPY, 14., 0x4a4a52))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    path_copy.clone(),
                                ));
                                this.notice = "已复制文件路径".into();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(("histopen", i))
                            .h(px(26.))
                            .px(px(10.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(0xdedee3))
                            .bg(rgb(WHITE))
                            .text_size(px(11.5))
                            .text_color(rgb(0x3a3a40))
                            .cursor_pointer()
                            .child("打开")
                            .on_click(cx.listener(move |_, _, _, _| {
                                if std::path::Path::new(&path).exists() {
                                    let _ = Command::new("explorer.exe")
                                        .arg(format!("/select,{}", path))
                                        .spawn();
                                } else {
                                    let _ = Command::new("explorer.exe").arg(&folder).spawn();
                                }
                            })),
                    );
                if is_recv {
                    let _ = &mut row;
                }
                col = col.child(row);
            }
        }
        col
    }

    fn transfer_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let hw_on = self.settings.huawei;
        let mi_on = self.settings.xiaomi;
        let hw_status = self.hw_status.clone();
        let mi_status = self.mi_status.clone();
        let ip = self.ip.map(|i| i.to_string()).unwrap_or_else(|| "无".into());
        let mi_account = xiaomi_account_label();
        let auto_accept = self.settings.auto_accept.clone();
        let copy_received_text = self.settings.copy_received_text;
        let keep_file_time = self.settings.keep_file_time;
        let always_allow = self.settings.always_allow.clone();
        let mut col = div()
            .id("transfer-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("互传与中继"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .child(format!("本机局域网地址 {ip} · 移动端无需装 App，走系统原生分享")),
            )
            // 华为分享
            .child(
                div()
                    .w_full()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("华为分享（实验性）"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child("同一局域网；首次在华为分享里设为“所有人可见”"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("sw-huawei")
                                    .cursor_pointer()
                                    .child(toggle_switch(hw_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.huawei = !this.settings.huawei;
                                        this.apply_transfer_switches(cx);
                                    })),
                            ),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(0x6b6b73)).child(hw_status)),
            )
            // 小米澎湃OS互联
            .child(
                div()
                    .w_full()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("小米澎湃 OS 互联（实验性）"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child("文件管理 → 发送 → 我的笔记本（共用 NekoDrop 小米账号）"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("sw-xiaomi")
                                    .cursor_pointer()
                                    .child(toggle_switch(mi_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.xiaomi = !this.settings.xiaomi;
                                        this.apply_transfer_switches(cx);
                                    })),
                            ),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(0x6b6b73)).child(mi_status))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(0x3a3a40))
                            .child(format!("小米账号 {mi_account}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                chip_button(("mi-logout", 1), "退出登录").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.notice = "账号凭据与 NekoDrop 共用，请勿在此退出；如需切换请在 NekoDrop 里重新登录".into();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                chip_button(("mi-refresh", 2), "刷新状态").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.stop_xiaomi();
                                        if this.settings.xiaomi {
                                            this.start_xiaomi(cx);
                                        }
                                        this.notice = "已刷新小米互传状态".into();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                chip_button(("mi-scan", 3), "手机→电脑扫码接收…").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.notice = "手机打开小米互传 / 文件管理→发送→我的笔记本，直接选本机发送即可".into();
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            );

        // 自动接收
        let mut auto_seg = div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xdedee3))
            .bg(rgb(0xfafafb))
            .p(px(2.));
        for (i, (key, label)) in [("off", "关闭"), ("contacts", "仅限联系人"), ("all", "全部")]
            .into_iter()
            .enumerate()
        {
            let active = auto_accept == key;
            auto_seg = auto_seg.child(segment(("ca", i), label, active, None).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.settings.auto_accept = key.to_string();
                    save_settings(&this.settings);
                    cx.notify();
                },
            )));
        }
        col = col.child(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child("自动接收"),
                        )
                        .child(auto_seg),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.5))
                        .text_color(rgb(MUTED))
                        .child("关闭时逐次询问。“仅限联系人”包括自己的设备，需先登录或导入证书。“全部”会直接接收任何人发来的文件和链接。"),
                ),
        );

        // 始终允许的设备
        let mut allow_card = div()
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(WHITE))
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_grow(1.)
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child(format!("始终允许的设备 ({})", always_allow.len())),
                    )
                    .child(
                        chip_button(("allow-add", 1), "添加").on_click(cx.listener(
                            |this, _, _, cx| {
                                let allow = &this.settings.always_allow;
                                if let Some(p) = this.peers.iter().find(|p| {
                                    !allow.contains(&p.id) && !allow.contains(&p.name)
                                }).cloned() {
                                    this.settings.always_allow.push(p.id);
                                    save_settings(&this.settings);
                                    this.notice = format!("已添加始终允许的设备：{}", p.name);
                                } else {
                                    this.notice = "暂无可添加的设备（先在首页等手机/平板出现）".into();
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        if always_allow.is_empty() {
            allow_card = allow_card.child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .child("暂无设备"),
            );
        } else {
            let mut list = div().flex().flex_row().flex_wrap().gap(px(6.)).w_full();
            for (i, id) in always_allow.iter().enumerate() {
                let name = self
                    .peers
                    .iter()
                    .find(|p| &p.id == id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| id.clone());
                let rm = id.clone();
                list = list.child(
                    chip_button(("allowc", i), &format!("{name}  ✕")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.settings.always_allow.retain(|x| x != &rm);
                            save_settings(&this.settings);
                            cx.notify();
                        },
                    )),
                );
            }
            allow_card = allow_card.child(list);
        }
        col = col.child(allow_card);

        // 收到文件后
        fn after_row(
            id: &'static str,
            title: &'static str,
            desc: &'static str,
            on: bool,
        ) -> gpui::Stateful<gpui::Div> {
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .child(
                    div()
                        .flex_grow(1.)
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED))
                                .child(desc),
                        ),
                )
                .child(toggle_switch(on))
        }
        let copy_text_row = after_row(
            "after-copy-text",
            "自动复制收到的文本",
            "纯文本或备忘录会覆盖剪贴板中的内容。",
            copy_received_text,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.copy_received_text = !this.settings.copy_received_text;
            save_settings(&this.settings);
            cx.notify();
        }));
        let keep_time_row = after_row(
            "after-keep-time",
            "保留文件时间",
            "收发时保留创建、修改和访问时间。只有一个时间时，三项都用它。",
            keep_file_time,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.keep_file_time = !this.settings.keep_file_time;
            save_settings(&this.settings);
            cx.notify();
        }));
        col = col.child(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child("收到文件后"),
                )
                .child(copy_text_row)
                .child(keep_time_row),
        );
        col
    }

    fn general_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_choice = self.settings.device_icon.clone();
        let show_speed = self.settings.show_speed;
        let drag_float = self.settings.drag_float;
        let edge_now = self.settings.dock_edge.clone();
        let defaults = self.settings.default_devices.clone();

        // 可添加的默认发送设备：已发现且尚未加入默认列表的
        let available: Vec<(String, String)> = self
            .peers
            .iter()
            .filter(|p| !defaults.contains(&p.id))
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let avail_ids: Vec<String> = available.iter().map(|(id, _)| id.clone()).collect();
        let selected_id = self
            .selected_default
            .clone()
            .filter(|id| avail_ids.contains(id))
            .or_else(|| avail_ids.first().cloned());
        let selected_label = selected_id
            .as_ref()
            .and_then(|id| available.iter().find(|(pid, _)| pid == id))
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "暂无可添加的设备".to_string());
        let selected_for_add = selected_id.clone();

        let mut col = div()
            .id("general-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("常规"),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(0x3a3a40))
                            .child("本机名称（显示在对方列表里）"),
                    )
                    .child(div().w_full().h(px(34.)).child(self.name_edit.clone()))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(0x3a3a40))
                            .child("接收文件夹"),
                    )
                    .child(div().w_full().h(px(34.)).child(self.folder_edit.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("save-settings")
                                    .h(px(30.))
                                    .px(px(14.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(rgb(PRIMARY))
                                    .text_color(rgb(WHITE))
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .child("保存并重启接收服务")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let name = this.name_edit.read(cx).text.trim().to_string();
                                        let folder = this.folder_edit.read(cx).text.trim().to_string();
                                        if !name.is_empty() {
                                            this.settings.device_name = name;
                                        }
                                        if !folder.is_empty() {
                                            this.settings.folder = folder;
                                        }
                                        save_settings(&this.settings);
                                        this.stop_huawei();
                                        this.stop_xiaomi();
                                        this.hw_child = None;
                                        this.mi_child = None;
                                        this.apply_transfer_switches(cx);
                                        this.notice = "设置已保存".into();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                chip_button(("openfolder", 1), "打开文件夹").on_click(cx.listener(
                                    |this, _, _, _| {
                                        let _ = std::fs::create_dir_all(&this.settings.folder);
                                        let _ = Command::new("explorer.exe")
                                            .arg(&this.settings.folder)
                                            .spawn();
                                    },
                                )),
                            ),
                    ),
            );

        // 本机图标：自动 / 台式机 / 笔记本
        let mut seg = div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xdedee3))
            .bg(rgb(WHITE))
            .p(px(2.));
        for (i, (key, label, ic)) in [
            ("auto", "自动", None),
            ("desktop", "台式机", Some(("desktop", 0x6b6b73))),
            ("laptop", "笔记本", Some(("laptop", 0x6b6b73))),
        ]
        .into_iter()
        .enumerate()
        {
            let active = icon_choice == key;
            seg = seg.child(segment(("ci", i), label, active, ic).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.settings.device_icon = key.to_string();
                    save_settings(&this.settings);
                    cx.notify();
                },
            )));
        }
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child("本机图标"),
                )
                .child(div().flex_grow(1.).h(px(1.)))
                .child(seg),
        );

        // 显示传输速度
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child("显示传输速度"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED))
                                .w_full()
                                .child("在进度旁显示每秒传输量。"),
                        ),
                )
                .child(
                    div()
                        .id("tg-speed")
                        .cursor_pointer()
                        .child(toggle_switch(show_speed))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.show_speed = !this.settings.show_speed;
                            save_settings(&this.settings);
                            cx.notify();
                        })),
                ),
        );

        // 拖动文件时显示悬浮窗 + 默认停靠位置
        let mut float_col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(FG))
                                    .child("拖动文件时显示悬浮窗"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("把文件或链接拖到屏幕边缘，可同时发给多台设备。"),
                            ),
                    )
                    .child(
                        div()
                            .id("tg-float")
                            .cursor_pointer()
                            .child(toggle_switch(drag_float))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.drag_float = !this.settings.drag_float;
                                save_settings(&this.settings);
                                cx.notify();
                            })),
                    ),
            );
        if drag_float {
            let mut edges = div()
                .flex()
                .flex_row()
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(0xdedee3))
                .bg(rgb(0xfafafb))
                .p(px(2.));
            for (i, (side, label)) in [("right", "右侧"), ("left", "左侧"), ("top", "顶部"), ("bottom", "底部")]
                .into_iter()
                .enumerate()
            {
                let active = edge_now == side;
                edges = edges.child(segment(("ce", i), label, active, None).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.settings.dock_edge = side.to_string();
                        save_settings(&this.settings);
                        dock_edge(window, side);
                        cx.notify();
                    },
                )));
            }
            float_col = float_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(0x3a3a40))
                                    .child("默认停靠位置"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("拖动悬浮窗后会记住新位置。"),
                            ),
                    )
                    .child(edges),
            );
        }
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .child(float_col),
        );

        // 默认发送设备
        let avail_for_select = avail_ids.clone();
        let sel_now = selected_id.clone();
        let mut dev_card = div()
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(FG))
                    .child("默认发送设备"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .child("通过悬浮窗、右键菜单或快捷键发送时，自动发给这些设备。离线时等待 12 秒。"),
            );
        let select_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(
                div()
                    .id("def-select")
                    .flex_grow(1.)
                    .min_w_0()
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0xdedee3))
                    .bg(rgb(WHITE))
                    .text_size(px(12.))
                    .text_color(rgb(if selected_id.is_some() { 0x3a3a40 } else { 0xa0a0a8 }))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .overflow_hidden()
                            .child(selected_label),
                    )
                    .child(div().text_size(px(10.)).text_color(rgb(MUTED)).child("▾"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if avail_for_select.is_empty() {
                            return;
                        }
                        let cur = this.selected_default.clone().or_else(|| sel_now.clone());
                        let next = match cur
                            .and_then(|c| avail_for_select.iter().position(|x| x == &c))
                        {
                            Some(i) => avail_for_select[(i + 1) % avail_for_select.len()].clone(),
                            None => avail_for_select[0].clone(),
                        };
                        this.selected_default = Some(next);
                        cx.notify();
                    })),
            )
            .child(
                chip_button(("def-add", 1), "添加").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(id) = selected_for_add.clone() {
                            if !this.settings.default_devices.contains(&id) {
                                this.settings.default_devices.push(id);
                                this.selected_default = None;
                                save_settings(&this.settings);
                                cx.notify();
                            }
                        }
                    },
                )),
            );
        dev_card = dev_card.child(select_row);
        if defaults.is_empty() {
            dev_card = dev_card.child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .child("还没设置默认设备。也可以右键点击附近的设备来添加。"),
            );
        } else {
            let mut list = div().flex().flex_row().flex_wrap().gap(px(6.)).w_full();
            for (i, id) in defaults.iter().enumerate() {
                let name = self
                    .peers
                    .iter()
                    .find(|p| &p.id == id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| id.clone());
                let rm = id.clone();
                list = list.child(
                    chip_button(("defc", i), &format!("{name}  ✕")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.settings.default_devices.retain(|x| x != &rm);
                            save_settings(&this.settings);
                            cx.notify();
                        },
                    )),
                );
            }
            dev_card = dev_card.child(list);
        }
        col = col.child(dev_card);
        col
    }

    fn about_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("about-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(10.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("关于与更新"),
            )
            // 版本卡
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(42.))
                                    .h(px(42.))
                                    .rounded(px(11.))
                                    .bg(rgb(0x2c2c33))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(18.))
                                    .text_color(rgb(WHITE))
                                    .font_weight(FontWeight::BOLD)
                                    .child("N"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(15.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("NiuDrop"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MUTED))
                                                    .child("0.1.0"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("只做小米手机 / 华为平板 ↔ 电脑互传的轻量 Windows 客户端"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("btn-update")
                                    .h(px(30.))
                                    .px(px(16.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(rgb(0x2c2c33))
                                    .text_color(rgb(WHITE))
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .child("更新")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.notice = "当前已是最新版本 0.1.0（暂未接入在线更新）".into();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                chip_button(("btn-changelog", 1), "更新内容").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.notice = "0.1.0：仿 NekoDrop 界面 · 小米/华为系统分享互传 · 右下角停靠 · 配置存程序目录".into();
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            // 项目链接
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child("NiuDrop 官网 · GitHub 仓库"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .w_full()
                            .child("Niudrop.9niu.top · GitHub niustark/Niudrop"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                chip_button(("lk1", 1), "官网").on_click(cx.listener(|_, _, _, _| {
                                    open_url("https://niudrop.9niu.top");
                                })),
                            )
                            .child(
                                chip_button(("lk2", 2), "GitHub 仓库").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop");
                                    },
                                )),
                            )
                            .child(
                                chip_button(("lk3", 3), "更新日志").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop/releases");
                                    },
                                )),
                            )
                            .child(
                                chip_button(("lk4", 4), "发行版").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop/releases");
                                    },
                                )),
                            ),
                    ),
            )
            // 更新设置
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child("更新设置"),
                    )
                    .child(div().flex_grow(1.).h(px(1.)))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("自动检查更新 · 包括预览版  ▾"),
                    ),
            )
            // 开源与许可
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("开源与许可"),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .border_b_1()
                            .border_color(rgb(0xf3f3f5))
                            .child(icon("▤", 14., 0x5a5a62))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("许可证"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("遵循 GNU Affero 通用公共许可证第 3 版 (AGPL-3.0)。"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-license", 1), "查看许可证").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file("LICENSE-AGPL-3.0.txt", LICENSE_TEXT, &mut notice);
                                        this.notice = notice;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .child(icon("◈", 14., 0x5a5a62))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("第三方组件"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("开源组件、许可声明与贡献者名单。"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-third", 2), "查看许可声明").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file(
                                            "THIRD-PARTY-NOTICES.txt",
                                            THIRD_PARTY_TEXT,
                                            &mut notice,
                                        );
                                        this.notice = notice;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .child("协议实现参考 NekoDrop（GPL-2.0 / 华为分享部分 GPL-3.0，来自 anDrop）。移动端不装 App：小米走系统互传 / 小米分享，华为走华为分享。"),
            )
    }
}

impl Render for NiuDrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 首帧时窗口已真正创建，用 Win32 物理像素停靠到工作区右下角（或设置里选的边）
        if !self.docked {
            self.docked = true;
            let edge = self.settings.dock_edge.clone();
            dock_edge(window, &edge);
        }
        let content: gpui::AnyElement = match self.page {
            Page::Home => self.home_page(cx).into_any_element(),
            Page::Transfer => self.transfer_page(cx).into_any_element(),
            Page::General => self.general_page(cx).into_any_element(),
            Page::About => self.about_page(cx).into_any_element(),
        };
        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(rgb(WHITE))
            .text_color(rgb(FG))
            .font_family("Microsoft YaHei UI")
            .when(self.rail_open, |d| d.child(self.rail(cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_grow(1.)
                    .min_w_0()
                    .h_full()
                    .child(self.header(cx))
                    .child(content),
            )
    }
}

/// 仿 NekoDrop 主面板：468×700 逻辑像素，停靠在工作区右下角（或按设置停靠到左/上/底），距边缘 12 逻辑像素。
/// 用 Win32 物理像素定位，避免 gpui 与 Windows DPI 虚拟化的坐标系不一致。
#[cfg(windows)]
fn dock_edge(window: &Window, edge: &str) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, SystemParametersInfoW,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let hwnd = h.hwnd.get() as *mut core::ffi::c_void;
    let mut dx = 96u32;
    let mut dy = 96u32;
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let dpi_res = unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    let scale = if dpi_res == 0 && dx >= 96 { dx as f32 / 96.0 } else { 1.0 };
    let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut work as *mut _ as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 || work.right <= work.left || work.bottom <= work.top {
        return;
    }
    // 目标尺寸与边距都用物理像素计算（scale 来自显示器真实 DPI）
    let (w, h, gap) = (468.0f32, 700.0f32, 12.0f32);
    let gap_px = (gap * scale).round() as i32;
    let width_px = ((w * scale).round() as i32).min(work.right - work.left - gap_px * 2);
    let height_px = ((h * scale).round() as i32).min(work.bottom - work.top - gap_px * 2);
    let left_px = match edge {
        "left" => work.left + gap_px,
        _ => work.right - gap_px - width_px,
    };
    let top_px = match edge {
        "top" => work.top + gap_px,
        _ => work.bottom - gap_px - height_px,
    };
    // 进程已是 Per-Monitor V2 DPI 感知，Win32 坐标就是物理像素，直接设置
    unsafe {
        SetWindowPos(
            hwnd,
            core::ptr::null_mut(),
            left_px,
            top_px,
            width_px,
            height_px,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
fn dock_edge(_window: &Window, _edge: &str) {}

fn main() {
    // 先声明 Per-Monitor V2 DPI 感知，保证窗口坐标/大小都是物理像素，右下角停靠才准确
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
            SetThreadDpiAwarenessContext,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let settings = load_settings();
    let (tx, rx) = channel::<(u8, Value)>();
    application().run(move |cx: &mut App| {
        let name_edit = Edit::make(cx, settings.device_name.clone(), false);
        let folder_edit = Edit::make(cx, settings.folder.clone(), false);
        let ip = local_ipv4();
        let tx_main = tx.clone();
        let settings_main = settings.clone();
        // 初始位置先随便给个合法 bounds，窗口一创建就在 builder 里用 Win32 停靠到右下角
        let bounds = Bounds::new(gpui::point(px(100.0), px(100.0)), size(px(468.0), px(700.0)));
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                kind: WindowKind::PopUp,
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            move |_window, cx| {
                let tx_for_poll = tx_main.clone();
                let entity = cx.new(|cx| {
                    let mut app = NiuDrop {
                        page: Page::Home,
                        settings: settings_main.clone(),
                        ip,
                        prefix: 24,
                        peers: Vec::new(),
                        history: Vec::new(),
                        hist_tab: 0,
                        show_all_history: false,
                        pending_send: None,
                        incoming: None,
                        notice: String::new(),
                        hw_status: "未启动".into(),
                        mi_status: "未启动".into(),
                        hw_child: None,
                        hw_in: None,
                        mi_child: None,
                        mi_in: None,
                        rx,
                        tx: tx_for_poll,
                        name_edit,
                        folder_edit,
                        demo_peer: false,
                        send_speed: 0.0,
                        send_sample: None,
                        selected_default: None,
                        docked: false,
                        rail_open: true,
                        hw_last_try: None,
                        mi_last_try: None,
                    };
                    if app.settings.huawei {
                        app.start_huawei(cx);
                    }
                    if app.settings.xiaomi {
                        app.start_xiaomi(cx);
                    }
                    if std::env::var_os("NIUDROP_DEMO").is_some() {
                        app.peers.push(PeerInfo {
                            id: "demo-mi".into(),
                            name: "牛牛牛的Xiaomi 17 Ultra".into(),
                            model: "Xiaomi 17 Ultra".into(),
                            proto: "xiaomi",
                        });
                        app.peers.push(PeerInfo {
                            id: "demo-hw".into(),
                            name: "MatePad Pro".into(),
                            model: "Huawei tablet".into(),
                            proto: "huawei",
                        });
                        app.history.push(HistItem {
                            name: "Annotation_20261112_232206.jpg".into(),
                            folder: r"D:\Backup\Downloads\Niudrop".into(),
                            peer: "铁牛的MatePad Air".into(),
                            path: r"D:\Backup\Downloads\Niudrop\Annotation_20261112_232206.jpg".into(),
                            dir: 0,
                        });
                        app.history.push(HistItem {
                            name: "REC_20261217_203345.mp4".into(),
                            folder: r"D:\Backup\Downloads\Niudrop".into(),
                            peer: "牛牛牛的Xiaomi 17 Ultra".into(),
                            path: r"D:\Backup\Downloads\Niudrop\REC_20261217_203345.mp4".into(),
                            dir: 1,
                        });
                    }
                    // 轮询子进程事件
                    cx.spawn(async move |weak, cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(200))
                            .await;
                        if weak
                            .update(cx, |this, cx| {
                                this.pump(cx);
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
                    app
                });
                // 拖动文件时弹出的悬浮投递框（默认隐藏，检测到拖动文件时显示）
                let main_entity = entity.clone();
                let fb = Bounds::new(
                    gpui::point(px(100.0), px(100.0)),
                    size(px(FLOAT_W), px(FLOAT_H)),
                );
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(fb)),
                        titlebar: None,
                        kind: WindowKind::PopUp,
                        focus: false,
                        is_minimizable: false,
                        is_resizable: false,
                        window_background: gpui::WindowBackgroundAppearance::Transparent,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let hwnd = winfloat::hwnd_of(window).unwrap_or(0);
                        if hwnd != 0 {
                            winfloat::setup(hwnd);
                            winfloat::hide(hwnd);
                        }
                        cx.new(|cx| FloatView::new(main_entity.clone(), hwnd, cx))
                    },
                )
                .detach_and_log_err(cx);
                entity
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

const FLOAT_W: f32 = 470.0;
const FLOAT_H: f32 = 104.0;

struct FloatView {
    app: gpui::Entity<NiuDrop>,
    hwnd: isize,
    shown: bool,
    hold_since: Option<std::time::Instant>,
}

impl FloatView {
    fn new(app: gpui::Entity<NiuDrop>, hwnd: isize, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if weak.update(cx, |v, cx| v.poll(cx)).is_err() {
                break;
            }
        })
        .detach();
        Self {
            app,
            hwnd,
            shown: false,
            hold_since: None,
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.hwnd == 0 {
            return;
        }
        let (enabled, edge) = {
            let a = self.app.read(cx);
            (a.settings.drag_float, a.settings.dock_edge.clone())
        };
        if !enabled {
            if self.shown {
                winfloat::hide(self.hwnd);
                self.shown = false;
            }
            self.hold_since = None;
            return;
        }
        if winfloat::is_dragging() || std::env::var_os("NIUDROP_FLOAT_DEMO").is_some() {
            let since = *self.hold_since.get_or_insert_with(std::time::Instant::now);
            if !self.shown && since.elapsed() >= Duration::from_millis(280) {
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                self.shown = true;
                cx.notify();
            }
        } else {
            self.hold_since = None;
            if self.shown {
                winfloat::hide(self.hwnd);
                self.shown = false;
            }
        }
    }
}

impl Render for FloatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hwnd == 0 {
            if let Some(raw) = winfloat::hwnd_of(window) {
                self.hwnd = raw;
                winfloat::setup(raw);
                winfloat::hide(raw);
            }
        }
        let (n, has_defaults) = {
            let a = self.app.read(cx);
            (a.peers.len(), !a.settings.default_devices.is_empty())
        };
        let title = if has_defaults && n > 0 {
            format!("拖到这里，直接发给默认设备（{} 台）", n)
        } else {
            "拖到这里，发送到附近设备".to_string()
        };
        div()
            .id("niudrop-float")
            .flex()
            .flex_row()
            .items_center()
            .size_full()
            .gap(px(14.))
            .px(px(24.))
            .bg(rgb(WHITE))
            .rounded(px(26.))
            .border_1()
            .border_color(rgb(0xd4d4dc))
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(FG))
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                let app = this.app.clone();
                app.update(cx, |app, cx| app.send_dropped_files(files, cx));
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(56.))
                    .h(px(56.))
                    .rounded_full()
                    .bg(rgb(0xf1f1f5))
                    .child(
                        div()
                            .text_size(px(30.))
                            .text_color(rgb(0x5a5a66))
                            .child("◎"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_grow(1.)
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(MUTED))
                            .child("松手即可通过 Wi-Fi 直传到电脑"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(11.))
                    .py(px(6.))
                    .rounded_full()
                    .bg(rgb(SOFT))
                    .border_1()
                    .border_color(rgb(0xe2e2e7))
                    .child(div().w(px(9.)).h(px(9.)).rounded_full().bg(rgb(CHARCOAL)))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(0x3a3a40))
                            .child(format!("{n} 台在线")),
                    ),
            )
    }
}

#[cfg(windows)]
mod winfloat {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        SW_HIDE, WS_BORDER, WS_DLGFRAME, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    pub fn hwnd_of(window: &gpui::Window) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return None;
        };
        Some(h.hwnd.get() as isize)
    }

    pub fn setup(hwnd: isize) {
        unsafe {
            // 去掉窗口矩形边框，避免透明圆角外露出方框
            let style = GetWindowLongPtrW(hwnd as HWND, GWL_STYLE);
            SetWindowLongPtrW(
                hwnd as HWND,
                GWL_STYLE,
                style & !(WS_BORDER as isize) & !(WS_DLGFRAME as isize),
            );
            let ex = GetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE);
            SetWindowLongPtrW(
                hwnd as HWND,
                GWL_EXSTYLE,
                (ex & !(0x00000100isize) & !(0x00000200isize) & !(0x00020000isize))
                    | WS_EX_TOOLWINDOW as isize
                    | WS_EX_NOACTIVATE as isize,
            );
        }
    }

    pub fn hide(hwnd: isize) {
        unsafe {
            ShowWindow(hwnd as HWND, SW_HIDE);
        }
    }

    pub fn show(hwnd: isize, edge: &str, w_log: f32, h_log: f32) {
        unsafe {
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd as HWND);
            let scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
            let mut work = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let ok = windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
                windows_sys::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
                0,
                &mut work as *mut _ as *mut core::ffi::c_void,
                0,
            );
            if ok == 0 || work.right <= work.left {
                return;
            }
            let w = (w_log * scale).round() as i32;
            let h = (h_log * scale).round() as i32;
            let gap = (24.0 * scale).round() as i32;
            let cx_ = work.left + ((work.right - work.left) - w) / 2;
            let cy = work.top + ((work.bottom - work.top) - h) / 2;
            let (x, y) = match edge {
                "left" => (work.left + gap, cy),
                "top" => (cx_, work.top + gap),
                "bottom" => (cx_, work.bottom - gap - h),
                _ => (work.right - gap - w, cy),
            };
            // 将窗口本身裁成圆角，四个角彻底透明，不会露出矩形窗口边
            let radius = (26.0 * scale).round() as i32;
            let rgn = windows_sys::Win32::Graphics::Gdi::CreateRoundRectRgn(
                0,
                0,
                w + 1,
                h + 1,
                radius * 2,
                radius * 2,
            );
            if !rgn.is_null() {
                windows_sys::Win32::Graphics::Gdi::SetWindowRgn(hwnd as HWND, rgn, 1);
            }
            SetWindowPos(
                hwnd as HWND,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    fn fg_is_drag_source() -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return true;
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(fg, buf.as_mut_ptr(), 64);
            if n <= 0 {
                return false;
            }
            let name = String::from_utf16_lossy(&buf[..n as usize]);
            matches!(
                name.as_str(),
                "CabinetWClass"
                    | "Progman"
                    | "WorkerW"
                    | "Chrome_WidgetWin_1"
                    | "ApplicationFrameWindow"
            )
        }
    }

    pub fn is_dragging() -> bool {
        let down = unsafe { (GetAsyncKeyState(1) as u16 & 0x8000) != 0 };
        down && fg_is_drag_source()
    }
}

#[cfg(not(windows))]
mod winfloat {
    pub fn hwnd_of(_window: &gpui::Window) -> Option<isize> {
        None
    }
    pub fn setup(_hwnd: isize) {}
    pub fn hide(_hwnd: isize) {}
    pub fn show(_hwnd: isize, _edge: &str, _w: f32, _h: f32) {}
    pub fn is_dragging() -> bool {
        false
    }
}
