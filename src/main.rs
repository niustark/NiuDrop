#![windows_subsystem = "windows"]
// SPDX-License-Identifier: Apache-2.0
mod dock;
mod edge_drop;
mod feedback;
mod floatwin;
mod icons;
mod input;
mod ipc;
mod net;
mod portal_fx;
mod protocol;
mod sound;
mod theme;
#[cfg(windows)]
mod tray;
mod ui;
mod updater;
mod win_util;
mod worker_events;
mod xiaomi_login;

pub(crate) use dock::{dock_edge, monitor_work_area};
pub(crate) use icons::*;
use ipc::{spawn_worker, worker_exe};
use input::Edit;
pub(crate) use theme::{
    fixed_rgb, modal_overlay, panel_bg, primary_fill, rgb, toggle_on, window_bg, BORDER_SUBTLE,
    DANGER, ICON_MUTED, LINK, SUCCESS, SUCCESS_BG, SUCCESS_BRIGHT, SURFACE_HOVER,
    SURFACE_NEUTRAL, SURFACE_SOFT, SURFACE_SUBTLE, TEXT_BODY, TEXT_MUTED, TEXT_SECONDARY,
    TEXT_SECONDARY_ALT, TEXT_SOFT,
};
use ui::*;
use win_util::wide;
pub(crate) use updater::{
    fetch_latest_update, send_update_event, spawn_update_check, update_info_from_event, version_gt,
    UpdateInfo,
};

use gpui::prelude::*;
use gpui::{
    div, img, px, size, App,
    Bounds, Context, ExternalPaths, FontWeight, Image, ImageFormat, Render,
    Window, WindowBounds, WindowKind, WindowOptions,
};
use gpui_platform::application;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::net::Ipv4Addr;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

const WHITE: u32 = 0xffffff;
const FG: u32 = 0x1b1b1f;
const MUTED: u32 = 0x8b8b93;
const LINE: u32 = 0xececef;
const SOFT: u32 = 0xf4f4f6;
/// 主色：低饱和深炭灰
const CHARCOAL: u32 = 0x3f3f44;
const PRIMARY: u32 = 0x2c2c33;
const LANZOU_URL: &str = "https://niustark.lanzoue.com/b00b65kdvi";
const LANZOU_CODE: &str = "9527";

const TAG_HW: u8 = 1;
const TAG_MI: u8 = 2;
const TAG_OP: u8 = 3;
const TAG_QS: u8 = 4;

fn tag_proto(tag: u8) -> Option<&'static str> {
    match tag {
        TAG_HW => Some(protocol::HUAWEI),
        TAG_MI => Some(protocol::XIAOMI),
        TAG_OP => Some(protocol::OPPO),
        TAG_QS => Some(protocol::QUICKSHARE),
        _ => None,
    }
}

fn rx_stage_label(stage: &str) -> &str {
    match stage {
        "setup" => "初始化",
        "connect" => "连接手机",
        "handshake" => "TLS 握手",
        "negotiation" => "建立通道",
        "offer" => "读取发送请求",
        "consent" => "等待确认",
        "download" => "下载数据",
        "unpack" => "解压文件",
        _ => stage,
    }
}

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
    oppo: bool,
    quickshare: bool,
    /// 本机图标：auto | desktop | laptop
    device_icon: String,
    /// 拖动文件时显示悬浮窗
    drag_float: bool,
    /// 悬浮窗样式：portal（传送门） | bar（长条悬浮窗）
    float_style: String,
    /// 传送门传输过程中的循环音效
    float_sound: bool,
    /// 默认停靠位置：right | left | top | bottom
    dock_edge: String,
    /// 默认发送设备（peer id 列表）
    default_devices: Vec<String>,
    /// 自动接收：off | all
    auto_accept: String,
    /// 收到文件后：自动复制收到的文本
    copy_received_text: bool,
    /// 收到文件后：保留文件时间
    keep_file_time: bool,
    /// 发送/接收完成提示音
    sound: bool,
    /// 开机启动
    start_with_windows: bool,
    /// 启动后隐藏窗口到托盘
    start_hidden: bool,
    /// 加载后自动检查新版本
    auto_update: bool,
    /// 关闭主窗口动作：ask | minimize | exit
    close_action: String,
    /// 暗色模式
    dark_mode: bool,
    /// 主窗口上次关闭时的位置与尺寸（物理像素：[x, y, w, h]）
    window_geom: Option<[i32; 4]>,
}
/// 默认接收目录：系统“下载”文件夹下的 NiuDrop。
/// 用 Known Folder 而不是写死 `%USERPROFILE%\Downloads`，兼容用户把下载目录迁到其他盘的情况。
fn default_receive_folder() -> String {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
        let mut ptr: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut ptr);
        if hr >= 0 && !ptr.is_null() {
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let base = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            CoTaskMemFree(ptr as *const core::ffi::c_void);
            if !base.is_empty() {
                return std::path::Path::new(&base)
                    .join("NiuDrop")
                    .to_string_lossy()
                    .into_owned();
            }
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    match home {
        Some(h) => h
            .join("Downloads")
            .join("NiuDrop")
            .to_string_lossy()
            .into_owned(),
        None => "NiuDrop".into(),
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: "牛投".into(),
            folder: default_receive_folder(),
            huawei: true,
            xiaomi: true,
            oppo: false,
            quickshare: false,
            device_icon: "auto".into(),
            drag_float: true,
            float_style: "portal".into(),
            float_sound: true,
            dock_edge: "right".into(),
            default_devices: Vec::new(),
            auto_accept: "off".into(),
            copy_received_text: false,
            keep_file_time: false,
            sound: true,
            start_with_windows: false,
            start_hidden: false,
            auto_update: true,
            close_action: "minimize".into(),
            dark_mode: false,
            window_geom: None,
        }
    }
}

#[derive(Clone)]
struct PeerInfo {
    id: String,
    name: String,
    model: String,
    proto: &'static str, // "huawei" | "xiaomi" | "oppo" | "quickshare"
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
    proto: &'static str, // "huawei" | "xiaomi" | "oppo" | "quickshare"，来自发起 asked 事件的 worker
    speed: f64,
    sample: Option<(u64, std::time::Instant)>,
}

/// 仅 debug 构建响应 NIUDROP_DEMO，正式版不编译演示数据。
#[cfg(debug_assertions)]
fn demo_mode() -> bool {
    std::env::var_os("NIUDROP_DEMO").is_some()
}

#[cfg(not(debug_assertions))]
fn demo_mode() -> bool {
    false
}

#[cfg(windows)]
fn main_window_visible() -> bool {
    tray::main_visible()
}

#[cfg(not(windows))]
fn main_window_visible() -> bool {
    true
}

/// 检测目录是否可写：直接以 FILE_ADD_FILE 打开目录句柄，不创建任何探测文件。
fn dir_writable(dir: &std::path::Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_ADD_FILE: u32 = 0x0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new()
        .access_mode(FILE_ADD_FILE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .is_ok()
}

/// 程序数据目录：优先放安装目录下的 `data`（不写 C 盘用户目录）；
/// 安装目录不可写时（例如 Program Files 受 UAC 限制）再退回 `%LOCALAPPDATA%\NiuDrop`。
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        let data = dir.join("data");
        if std::fs::create_dir_all(&data).is_ok() && dir_writable(&data) {
            return data;
        }
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("NiuDrop")
}

/// 把 %LOCALAPPDATA%\NiuDrop 的旧数据搬到程序 data 目录，保留登录态、设置与历史记录。
fn migrate_legacy_data() {
    let target = data_dir();
    if target.join("xiaomi-account").join("credentials.json").is_file() {
        return;
    }
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let src = base.join("NiuDrop");
    if src.is_dir() {
        let _ = copy_dir_all(&src, &target);
    }
}

fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            let _ = std::fs::copy(entry.path(), target);
        }
    }
    Ok(())
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// 判断一个 JSON 文件是不是 NiuDrop 主程序的配置（旧版遗留的 data/settings.json 可能混用其他格式的键名）。
fn is_niudrop_settings(p: &std::path::Path) -> bool {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .map(|v| {
            v.get("device_name").is_some()
                || v.get("device_icon").is_some()
                || v.get("folder").is_some()
        })
        .unwrap_or(false)
}

/// 把旧位置（程序根目录）的 settings.json 迁移到 data 目录；不删除不相关的旧文件，改名备份。
fn migrate_settings_to_data() {
    let Some(exe) = std::env::current_exe().ok() else {
        return;
    };
    let Some(root) = exe.parent() else {
        return;
    };
    let legacy = root.join("settings.json");
    let target = settings_path();
    if legacy == target || !legacy.is_file() || !is_niudrop_settings(&legacy) {
        return;
    }
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if target.is_file() && !is_niudrop_settings(&target) {
        let backup = target.with_file_name("settings.legacy.json");
        let _ = std::fs::rename(&target, &backup);
    }
    if target.is_file() {
        // data 目录里已有 NiuDrop 配置，根目录旧文件让位即可。
        let _ = std::fs::remove_file(&legacy);
    } else if std::fs::rename(&legacy, &target).is_err()
        && std::fs::copy(&legacy, &target).is_ok() {
            let _ = std::fs::remove_file(&legacy);
        }
}

fn load_settings() -> Settings {
    migrate_settings_to_data();
    let p = settings_path();
    let mut s = std::fs::read_to_string(p)
        .ok()
        .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
        .unwrap_or_default();
    // 早期版本把开发机的下载目录写死为默认值；读到该路径时改为本机“下载\NiuDrop”。
    let default_dir = default_receive_folder();
    if s.folder.trim().is_empty() || s.folder.eq_ignore_ascii_case(r"D:\Backup\Downloads\niudrop") {
        s.folder = default_dir;
    }
    // 旧三档设置里的 contacts 已废弃，统一回落到逐次询问
    if s.auto_accept != "all" {
        s.auto_accept = "off".into();
    }
    // 默认发送设备只保留一个：多选时取最近设置的那一个
    if s.default_devices.len() > 1
        && let Some(last) = s.default_devices.last().cloned() {
            s.default_devices = vec![last];
        }
    if !matches!(s.close_action.as_str(), "ask" | "minimize" | "exit") {
        s.close_action = "minimize".into();
    }
    s
}

fn save_settings(s: &Settings) {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(dir.join("settings.json"), text);
    }
    #[cfg(windows)]
    tray::set_close_action(&s.close_action);
}

#[cfg(windows)]
fn set_autostart(enabled: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    };
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide("NiuDrop");
    unsafe {
        if enabled {
            let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径: {e}"))?;
            let cmd = format!("\"{}\"", exe.display());
            let value = wide(&cmd);
            let err = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr() as *const _,
                (value.len() * 2) as u32,
            );
            if err != 0 {
                return Err(format!("写入开机启动注册表失败: {err}"));
            }
        } else {
            let err = RegDeleteKeyValueW(HKEY_CURRENT_USER, sub.as_ptr(), name.as_ptr());
            if err != 0 && err != 2 {
                return Err(format!("删除开机启动注册表失败: {err}"));
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn set_autostart(_enabled: bool) -> Result<(), String> {
    Ok(())
}

fn local_ipv4() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    if s.connect("8.8.8.8:80").is_err() {
        let _ = s.connect("223.5.5.5:80");
    }
    let ip = match s.local_addr().ok()? {
        std::net::SocketAddr::V4(v4) => *v4.ip(),
        _ => return None,
    };
    // 开机早期网络尚未就绪时 connect 可能失败并留下 0.0.0.0，不能当作有效局域网地址交给 worker。
    (!ip.is_unspecified() && !ip.is_loopback() && !ip.is_link_local()).then_some(ip)
}

/// 选择接收文件夹（Windows 原生文件夹选择框）
#[cfg(windows)]
fn pick_folder_async(owner: isize, tx: Sender<(u8, Value)>) {
    // 放到独立 STA 线程里调用 Shell 文件夹选择框，避免与 GPUI 主线程的 COM/渲染环境冲突；
    // 不阻塞主线程，选完通过事件队列回传路径
    std::thread::spawn(move || unsafe {
        use windows_sys::Win32::UI::Shell::{
            BIF_EDITBOX, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, ILFree,
            SHBrowseForFolderW, SHGetPathFromIDListW,
        };
        let _com = win_util::ComSta::init();
        let title = wide("选择接收文件夹");
        let mut display = [0u16; 260];
        let mut bi: BROWSEINFOW = std::mem::zeroed();
        bi.hwndOwner = owner as windows_sys::Win32::Foundation::HWND;
        bi.pszDisplayName = display.as_mut_ptr();
        bi.lpszTitle = title.as_ptr();
        bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX;
        let pidl = SHBrowseForFolderW(&bi);
        let result = if pidl.is_null() {
            String::new()
        } else {
            let mut buf = [0u16; 260];
            let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
            ILFree(pidl as *const _);
            if ok == 0 {
                String::new()
            } else {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16_lossy(&buf[..len])
            }
        };
        let _ = tx.send((0, json!({"event": "folder_picked", "path": result})));
    });
}

#[cfg(not(windows))]
fn pick_folder_async(_owner: isize, _tx: Sender<(u8, Value)>) {}

/// 一键更新的界面状态
#[derive(Default)]
struct UpdateUi {
    /// 0 空闲 / 1 下载中 / 2 已下载待安装 / 3 安装中
    stage: u8,
    percent: u8,
    done: u64,
    total: u64,
    /// 已下载并通过校验的安装包
    setup: Option<PathBuf>,
    /// 下载取消标志，交给下载线程轮询
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// 失败/取消等提示，显示在关于页更新卡片里
    msg: String,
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
    /// 关于页“检查更新”的结果提示
    about_update_msg: String,
    hw_status: String,
    mi_status: String,
    op_status: String,
    qs_status: String,
    hw_child: Option<Child>,
    hw_in: Option<ChildStdin>,
    mi_child: Option<Child>,
    mi_in: Option<ChildStdin>,
    op_child: Option<Child>,
    op_in: Option<ChildStdin>,
    qs_child: Option<Child>,
    qs_in: Option<ChildStdin>,
    rx: Receiver<(u8, Value)>,
    tx: Sender<(u8, Value)>,
    name_edit: gpui::Entity<Edit>,
    folder_edit: gpui::Entity<Edit>,
    send_speed: f64,
    send_sample: Option<(u64, std::time::Instant)>,
    send_active: bool,
    send_asking: bool,
    send_done: u64,
    send_total: u64,
    send_peer: String,
    send_job_id: Option<String>,
    /// 最近一次成功传输的完整快照与完成时刻，供悬浮窗补显短传输/错过轮询的收尾
    last_float_done: Option<(crate::floatwin::FadeSnap, std::time::Instant)>,
    /// 每次传输完成递增，悬浮窗据此只消费一次完成快照
    float_done_seq: u64,
    /// 悬浮窗缺失时的下一次重建尝试时间
    float_reopen_at: std::time::Instant,
    selected_default: Option<String>,
    docked: bool,
    /// 窗口位置/尺寸变化后延迟落盘的到期时间
    geom_dirty_at: Option<std::time::Instant>,
    bounds_sub: Option<gpui::Subscription>,
    rail_open: bool,
    hist_tab: u8,
    show_all_history: bool,
    pending_send: Option<(String, Vec<String>)>,
    /// 当前传输进行中时收到的发送请求，按先后顺序排队等待
    send_queue: VecDeque<(String, String, Vec<String>)>,
    queue_pump_scheduled: bool,
    hw_last_try: Option<std::time::Instant>,
    mi_last_try: Option<std::time::Instant>,
    op_last_try: Option<std::time::Instant>,
    qs_last_try: Option<std::time::Instant>,
    mi_logging_in: bool,
    mi_qr: Option<std::sync::Arc<Image>>,
    mi_error: String,
    saved_at: Option<std::time::Instant>,
    /// 新版本提示（版本、发布页、是否预览版、可选直链）
    update_info: Option<UpdateInfo>,
    /// 一键更新（下载安装包 → 校验 → 静默安装）的状态
    upd: UpdateUi,
    update_dismissed: bool,
    activation_sub: Option<gpui::Subscription>,
    /// 最近一次发送任务（proto、peer_id、未完成 files），用于失败后自动重试与多文件续传
    last_send: Option<(String, String, Vec<String>)>,
    /// 当前这次发送已经自动重试的次数
    send_retry_count: u8,
    /// 超过 4GB 大文件发送前的确认（proto、peer_id、files、超大文件数）
    large_confirm: Option<(String, String, Vec<String>, usize)>,
    /// 是否已阻止系统睡眠（传输进行中）
    keep_awake: bool,
    /// 设置停靠位置时，让悬浮窗预览到对应位置
    float_preview_at: Option<std::time::Instant>,
    /// 询问关闭方式的小弹窗是否显示
    close_prompt: bool,
    /// 应用内反馈状态
    fb_store: feedback::FeedbackStore,
    /// 0 关闭 / 1 填写反馈 / 2 我的反馈 / 3 反馈详情
    fb_view: u8,
    fb_category: String,
    fb_desc_edit: gpui::Entity<Edit>,
    fb_contact_edit: gpui::Entity<Edit>,
    fb_reply_edit: gpui::Entity<Edit>,
    fb_selected: Option<String>,
    fb_diag_on: bool,
    /// 反馈表单里“查看要发送的内容”是否展开
    fb_preview_open: bool,
    /// 展开预览时缓存的重信息（分类、是否带诊断、预览上下文）
    fb_preview_ctx: Option<(String, bool, feedback::SubmitPreviewContext)>,
    /// 监听反馈输入框变化，让预览内容随输入实时刷新
    fb_edit_subs: Vec<gpui::Subscription>,
    fb_msg: String,
    fb_busy: bool,
    fb_images: Vec<feedback::FeedbackImage>,
    /// 后台轮询反馈是否“处理完成”的计时与在途标记（2 分钟一次）
    fb_poll_last: Option<std::time::Instant>,
    fb_poll_pending: bool,
    /// 已向服务端上报过已读的回执：feedback_id -> 已上报的最后一条管理员回复 ID
    fb_read_sent: std::collections::HashMap<i64, i64>,
    /// 彩蛋：连点标题栏 NiuDrop 7 下的计数、上次点击时间与虚拟设备开关
    logo_clicks: u8,
    logo_click_last: Option<std::time::Instant>,
    easter_devices: bool,
}

/// 单文件超过此大小发送前提示确认（FAT32 存储等无法保存 >4GB 的单个文件）
const BIG_FILE_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
/// 传输中断后最多自动重试的次数
const MAX_SEND_RETRIES: u8 = 3;

/// 传输进行中阻止系统进入睡眠/息屏挂起；结束或退出时恢复
fn set_keep_awake(on: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Power::{
            ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        if on {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
    #[cfg(not(windows))]
    let _ = on;
}

/// 把 worker 返回的失败原因翻译成用户能看懂的话
fn friendly_fail_reason(reason: &str) -> String {
    let r = reason.trim();
    let low = r.to_ascii_lowercase();
    let net = ["timed out", "timeout", "connection", "reset", "closed", "broken pipe", "unexpected eof", "os error 10", "os error 64", "os error 10054", "os error 10060"];
    if net.iter().any(|k| low.contains(k)) {
        "连接中断（手机可能锁屏、离开了网络或退出了互传）".into()
    } else if low.contains("only files") || low.contains("unsupported number") {
        "文件类型或数量不受支持".into()
    } else if r.is_empty() {
        "未知错误".into()
    } else {
        r.to_string()
    }
}

/// 按 1024 进制显示容量，统一保留 1 位小数。
fn fmt_capacity(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 华为分享因接收盘空间不足被拒时，在电脑端明确展示原因和数字。
fn huawei_space_reject_notice(total: u64, required: u64, available: u64) -> String {
    format!(
        "华为分享已拒绝：接收目录所在盘剩余 {}，不足以接收 {} 的文件（至少需要 {}）。请清理该盘或在设置中更换接收目录",
        fmt_capacity(available),
        fmt_capacity(total),
        fmt_capacity(required)
    )
}

/// 把拖入/粘贴的路径展开为可发送的普通文件清单；目录递归收集其内部文件，忽略读不到/不存在的项。
fn collect_dir_files(dir: &std::path::Path, out: &mut Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_file() {
            out.push(path.to_string_lossy().into_owned());
        } else if meta.is_dir() {
            collect_dir_files(&path, out);
        }
    }
}

fn expand_send_paths(paths: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in paths {
        let p = std::path::Path::new(raw.trim());
        let meta = match std::fs::metadata(p) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_file() {
            out.push(p.to_string_lossy().into_owned());
        } else if meta.is_dir() {
            collect_dir_files(p, &mut out);
        }
    }
    // 去重（保持顺序）
    let mut seen = std::collections::HashSet::new();
    out.retain(|f| seen.insert(f.clone()));
    out
}

fn stop_worker(
    input: &mut Option<std::process::ChildStdin>,
    child: &mut Option<std::process::Child>,
) {
    if let Some(mut w) = input.take() {
        let _ = writeln!(w, "{}", json!({"do":"quit"}));
    }
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl NiuDrop {
    fn cmd_to(&mut self, proto: &str, v: Value) {
        let slot = if proto == protocol::HUAWEI {
            self.hw_in.as_mut()
        } else if proto == protocol::XIAOMI {
            self.mi_in.as_mut()
        } else if proto == protocol::QUICKSHARE {
            self.qs_in.as_mut()
        } else if proto == protocol::OPPO {
            self.op_in.as_mut()
        } else {
            return;
        };
        if let Some(w) = slot {
            let _ = writeln!(w, "{v}");
            let _ = w.flush();
        }
    }

    fn stop_huawei(&mut self) {
        stop_worker(&mut self.hw_in, &mut self.hw_child);
    }

    fn stop_xiaomi(&mut self) {
        stop_worker(&mut self.mi_in, &mut self.mi_child);
    }

    fn stop_oppo(&mut self) {
        stop_worker(&mut self.op_in, &mut self.op_child);
    }

    fn stop_quickshare(&mut self) {
        stop_worker(&mut self.qs_in, &mut self.qs_child);
    }

    /// 开机自启时系统网络可能还没就绪；运行期间 DHCP / 网卡切换也会更换 IPv4。
    /// 发现地址变化后重启互传 worker，避免它们一直绑在旧地址或 0.0.0.0 上。
    fn sync_local_ip(&mut self, cx: &mut Context<Self>) {
        let fresh = local_ipv4();
        if fresh == self.ip {
            return;
        }
        let Some(fresh) = fresh else {
            return;
        };
        self.ip = Some(fresh);
        self.stop_huawei();
        self.stop_xiaomi();
        self.stop_oppo();
        self.stop_quickshare();
        self.hw_last_try = None;
        self.mi_last_try = None;
        self.op_last_try = None;
        self.qs_last_try = None;
        cx.notify();
    }

    fn start_huawei(&mut self, cx: &mut Context<Self>) {
        self.stop_huawei();
        self.hw_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.hw_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("HuaweiShare.exe");
        if !exe.exists() {
            self.hw_status = "缺少 HuaweiShare.exe".into();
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
                self.cmd_to(protocol::HUAWEI, cfg);
                self.cmd_to(protocol::HUAWEI, json!({"do":"look","on":true}));
                self.hw_status = "运行中（UDP 5684）".into();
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
        let exe = worker_exe("XiaoMiShare.exe");
        if !exe.exists() {
            self.mi_status = "缺少 XiaoMiShare.exe".into();
            return;
        }
        if !xiaomi_login::signed_in() {
            self.mi_status = "未登录，点击扫码登录".into();
            cx.notify();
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
                self.mi_status = "运行中（mDNS Lyra）".into();
            }
            Err(e) => self.mi_status = format!("启动失败: {e}"),
        }
        cx.notify();
    }

    fn start_oppo(&mut self, cx: &mut Context<Self>) {
        self.stop_oppo();
        self.op_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.op_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("OPPOshare.exe");
        if !exe.exists() {
            self.op_status = "缺少 OPPOshare.exe".into();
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
        ];
        match spawn_worker(&exe, &args, TAG_OP, self.tx.clone()) {
            Ok((c, w)) => {
                self.op_child = Some(c);
                self.op_in = Some(w);
                let cfg = json!({"do":"config","values":{"discoverable": true}});
                self.cmd_to(protocol::OPPO, cfg);
                self.cmd_to(protocol::OPPO, json!({"do":"look","on":true}));
                self.op_status = "运行中".into();
            }
            Err(e) => self.op_status = format!("启动失败: {e}"),
        }
        cx.notify();
    }

    fn start_quickshare(&mut self, cx: &mut Context<Self>) {
        self.stop_quickshare();
        self.qs_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.qs_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("QuickShare.exe");
        if !exe.exists() {
            self.qs_status = "缺少 QuickShare.exe".into();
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
        ];
        match spawn_worker(&exe, &args, TAG_QS, self.tx.clone()) {
            Ok((c, w)) => {
                self.qs_child = Some(c);
                self.qs_in = Some(w);
                self.cmd_to(protocol::QUICKSHARE, json!({"do":"look","on":true}));
                self.qs_status = "运行中".into();
            }
            Err(e) => self.qs_status = format!("启动失败: {e}"),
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
        if self.settings.xiaomi && self.mi_child.is_none() && xiaomi_login::signed_in() {
            self.start_xiaomi(cx);
        } else if !self.settings.xiaomi {
            self.stop_xiaomi();
            self.mi_status = "已关闭".into();
        }
        if self.settings.oppo && self.op_child.is_none() {
            self.start_oppo(cx);
        } else if !self.settings.oppo {
            self.stop_oppo();
            self.op_status = "已关闭".into();
        }
        if self.settings.quickshare && self.qs_child.is_none() {
            self.start_quickshare(cx);
        } else if !self.settings.quickshare {
            self.stop_quickshare();
            self.qs_status = "已关闭".into();
        }
        cx.notify();
    }

    fn send_dropped_files(&mut self, files: Vec<String>, cx: &mut Context<Self>) {
        let files = expand_send_paths(&files);
        if files.is_empty() {
            self.notice = "文件夹里没有可发送的文件".into();
            cx.notify();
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
            self.request_send(peer.proto, peer.id.clone(), files.clone(), cx);
        }
    }

    /// 直接拖到某个设备图标上：只发送到这台设备
    fn send_to_peer(&mut self, peer_id: &str, files: Vec<String>, cx: &mut Context<Self>) {
        let files = expand_send_paths(&files);
        if files.is_empty() {
            self.notice = "文件夹里没有可发送的文件".into();
            cx.notify();
            return;
        }
        let Some(peer) = self.peers.iter().find(|p| p.id == peer_id).cloned() else {
            self.notice = "该设备已离线".into();
            cx.notify();
            return;
        };
        self.request_send(peer.proto, peer.id, files, cx);
    }

    /// 右键设备：设为唯一的默认发送设备；再次右键取消
    fn toggle_default_device(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if self.settings.default_devices.iter().any(|x| x == id) {
            self.settings.default_devices.retain(|x| x != id);
            self.notice = format!("已取消默认发送设备：{name}");
        } else {
            self.settings.default_devices.clear();
            self.settings.default_devices.push(id.to_string());
            self.notice = format!("已设为默认发送设备：{name}");
        }
        save_settings(&self.settings);
        cx.notify();
    }

    /// 用户触发的发起入口：检查是否有超过 4GB 的大文件，有则先弹确认卡
    fn request_send(&mut self, proto: &str, peer_id: String, files: Vec<String>, cx: &mut Context<Self>) {
        let big = files
            .iter()
            .filter(|f| {
                std::fs::metadata(f)
                    .map(|m| m.len() >= BIG_FILE_LIMIT)
                    .unwrap_or(false)
            })
            .count();
        if big > 0 {
            if self.large_confirm.is_none() {
                self.large_confirm = Some((proto.to_string(), peer_id, files, big));
                self.notice = format!("包含 {big} 个超过 4GB 的文件，确认后开始发送");
                cx.notify();
            }
            return;
        }
        self.enqueue_send(proto, peer_id, files, cx);
    }

    /// 空闲时立即发送；传输入口被占用时进入队列，等当前任务结束自动接着发
    fn enqueue_send(&mut self, proto: &str, peer_id: String, files: Vec<String>, cx: &mut Context<Self>) {
        if self.send_active || self.incoming.is_some() || self.queue_pump_scheduled || !self.send_queue.is_empty() {
            let ahead = self.send_queue.len() + usize::from(self.send_active);
            self.send_queue.push_back((proto.to_string(), peer_id, files));
            self.notice = format!("已加入传输队列（前面还有 {ahead} 个任务）");
            cx.notify();
            return;
        }
        self.send_retry_count = 0;
        self.dispatch_send(proto, peer_id, files, cx);
    }

    /// 当前发送/接收结束后，从队列取出下一个任务继续发送
    fn pump_send_queue(&mut self, cx: &mut Context<Self>) {
        if self.send_active || self.incoming.is_some() {
            return;
        }
        let Some((proto, peer_id, files)) = self.send_queue.pop_front() else {
            return;
        };
        self.send_retry_count = 0;
        self.dispatch_send(&proto, peer_id, files, cx);
        if !self.send_queue.is_empty() {
            self.notice.push_str(&format!("（队列剩余 {} 个任务）", self.send_queue.len()));
        }
    }

    /// 等上一条任务的 worker 现场彻底收尾后再启动下一条，避免连发时被 worker 判 busy
    fn schedule_pump_send_queue(&mut self, cx: &mut Context<Self>) {
        if self.send_queue.is_empty() || self.queue_pump_scheduled {
            return;
        }
        self.queue_pump_scheduled = true;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = weak.update(cx, |app, cx| {
                app.queue_pump_scheduled = false;
                app.pump_send_queue(cx);
            });
        })
        .detach();
    }

    /// 记录一次成功传输的完成快照；即使传输很快、悬浮窗轮询没赶上进行中状态，也能显示 100% 收尾
    pub(crate) fn record_float_done(&mut self, snap: crate::floatwin::FadeSnap) {
        self.float_done_seq = self.float_done_seq.wrapping_add(1);
        self.last_float_done = Some((snap, std::time::Instant::now()));
    }

    /// 实际把发送命令下发给 worker（也用于自动重试）
    fn dispatch_send(&mut self, proto: &str, peer_id: String, files: Vec<String>, cx: &mut Context<Self>) {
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
        self.last_send = Some((proto.to_string(), peer_id.clone(), files.clone()));
        self.pending_send = Some((peer_name.clone(), files.clone()));
        self.send_job_id = Some(id.clone());
        self.send_active = true;
        self.send_asking = true;
        self.send_done = 0;
        self.send_total = 0;
        self.send_peer = peer_name;
        self.send_speed = 0.0;
        self.send_sample = None;
        self.cmd_to(
            proto,
            json!({"do":"send","id":id,"peer":peer_id,"files":files}),
        );
        self.notice = format!("正在发送 {} 个文件…", files.len());
        cx.notify();
    }

    /// 悬浮窗右键：中断当前发送或接收任务
    pub(crate) fn cancel_active_transfer(&mut self, cx: &mut Context<Self>) {
        if self.send_active {
            let id = self.send_job_id.clone().unwrap_or_default();
            if let Some((proto, _, _)) = self.last_send.clone() {
                self.cmd_to(&proto, json!({"do":"cancel","id":id}));
            }
            self.send_active = false;
            self.send_asking = false;
            self.send_done = 0;
            self.send_total = 0;
            self.send_speed = 0.0;
            self.send_sample = None;
            self.send_job_id = None;
            self.pending_send = None;
            self.last_send = None;
            self.notice = "已取消传输".into();
            self.schedule_pump_send_queue(cx);
            cx.notify();
            return;
        }
        if let Some(inc) = self.incoming.take() {
            if inc.state == 0 {
                self.cmd_to(
                    inc.proto,
                    json!({"do":"answer","id":inc.id,"accept":false}),
                );
            } else {
                self.cmd_to(inc.proto, json!({"do":"cancel","id":inc.id}));
            }
            self.notice = "已取消传输".into();
            self.schedule_pump_send_queue(cx);
            cx.notify();
        }
    }

    /// 发送失败后自动重试（最多 3 次，指数退避）；已完成文件从重试列表中移除
    fn try_auto_retry(&mut self, reason: &str, cx: &mut Context<Self>) -> bool {
        if self.send_retry_count >= MAX_SEND_RETRIES {
            return false;
        }
        let low = reason.to_ascii_lowercase();
        if ["cancel", "declined", "busy", "peer_gone", "unavailable", "invalid files", "only files"]
            .iter()
            .any(|k| low.contains(k))
        {
            return false;
        }
        let Some((proto, peer_id, files)) = self.last_send.clone() else {
            return false;
        };
        if files.is_empty() || !self.peers.iter().any(|p| p.id == peer_id) {
            return false;
        }
        self.send_retry_count += 1;
        let attempt = self.send_retry_count;
        let delay_ms = match attempt {
            1 => 1200,
            2 => 2500,
            _ => 5000,
        };
        self.notice = format!(
            "发送中断，{} 秒后自动重试（{}/{}）…",
            delay_ms as f64 / 1000.0,
            attempt,
            MAX_SEND_RETRIES
        );
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = weak.update(cx, |app, cx| {
                if app.send_active || app.incoming.is_some() {
                    return;
                }
                if !app.peers.iter().any(|p| p.id == peer_id) {
                    app.notice = "设备已离线，自动重试取消".into();
                    cx.notify();
                    return;
                }
                let left = files.len();
                app.dispatch_send(&proto, peer_id.clone(), files.clone(), cx);
                app.notice = format!(
                    "正在自动重试剩余 {left} 个文件（{attempt}/{MAX_SEND_RETRIES}）…"
                );
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// 点击“更新”：有直链就后台下载安装包，没有直链则退回浏览器手动下载
    fn start_update_download(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.update_info.clone() else {
            return;
        };
        if self.upd.stage == 1 || self.upd.stage == 3 {
            return;
        }
        let Some(target) = info.download.clone() else {
            open_url(&info.page);
            return;
        };
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.upd = UpdateUi {
            stage: 1,
            percent: 0,
            done: 0,
            total: target.size,
            setup: None,
            cancel: Some(cancel.clone()),
            msg: "正在下载安装包…".into(),
        };
        self.about_update_msg.clear();
        crate::updater::spawn_download(info.tag.clone(), target, self.tx.clone(), cancel);
        cx.notify();
    }

    /// 取消进行中的下载
    fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.upd.cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.upd.msg = "正在取消…".into();
        cx.notify();
    }

    /// 用已校验的安装包静默升级（会弹一次管理员授权）
    fn install_downloaded(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = self.upd.setup.clone() else {
            return;
        };
        if self.upd.stage == 3 {
            return;
        }
        self.upd.stage = 3;
        self.upd.msg = "正在请求安装，请在系统提示中允许…".into();
        let tx = self.tx.clone();
        std::thread::spawn(move || match crate::updater::run_installer(&setup) {
            Ok(()) => {
                let _ = tx.send((0, json!({"event": "update_installing"})));
            }
            Err(msg) => {
                let _ = tx.send((0, json!({"event": "update_failed", "msg": msg})));
            }
        });
        cx.notify();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        self.pump_housekeeping(cx);
        self.pump_worker_events(cx);
        self.pump_worker_health(cx);
        self.pump_post_actions(cx);
    }
}

impl Drop for NiuDrop {
    fn drop(&mut self) {
        if self.geom_dirty_at.take().is_some() {
            dock::persist_screen_layouts();
            save_settings(&self.settings);
        }
        set_keep_awake(false);
        self.stop_huawei();
        self.stop_xiaomi();
        self.stop_oppo();
        self.stop_quickshare();
    }
}


impl NiuDrop {
    fn capture_window_geom(&mut self, window: &Window) {
        // 隐藏到托盘时窗口停在屏幕外，此时的位置/尺寸不记录，避免覆盖正常记忆
        if !main_window_visible() {
            return;
        }
        if let Some(rect) = dock::window_rect(window) {
            // 每块显示器各记一份：位置 + 逻辑客户区尺寸（跨 DPI 自动换算）
            dock::remember_window_layout(window, rect);
            if self.settings.window_geom != Some(rect) {
                self.settings.window_geom = Some(rect);
                self.geom_dirty_at = Some(std::time::Instant::now());
            }
        }
    }

    /// 关闭/退出前把还没落盘的窗口位置与尺寸立即写入配置
    fn flush_window_geom(&mut self) {
        if self.geom_dirty_at.take().is_some() {
            dock::persist_screen_layouts();
            save_settings(&self.settings);
        }
    }

    /// 关闭主窗口统一入口：根据设置决定询问、最小化到托盘还是直接退出
    fn request_close(&mut self, cx: &mut Context<Self>) {
        self.flush_window_geom();
        #[cfg(windows)]
        {
            match tray::close_action() {
                0 => {
                    self.close_prompt = true;
                    tray::set_dialog_open(true);
                }
                2 => {
                    self.close_prompt = false;
                    tray::set_dialog_open(false);
                    tray::quit();
                }
                _ => {
                    self.close_prompt = false;
                    tray::request_close();
                }
            }
            cx.notify();
        }
        #[cfg(not(windows))]
        {
            let _ = cx;
        }
    }

    fn close_prompt_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mini_btn = button_sized(("close-min", 0), "最小化到系统托盘", ButtonKind::Primary, 36., 16., 13.)
            .w_full()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_prompt = false;
                this.flush_window_geom();
                #[cfg(windows)]
                {
                    tray::set_dialog_open(false);
                    tray::request_close();
                }
                cx.notify();
            }));
        let exit_btn = button_sized(("close-exit", 0), "直接退出程序", ButtonKind::Secondary, 36., 16., 13.)
            .w_full()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_prompt = false;
                this.flush_window_geom();
                #[cfg(windows)]
                {
                    tray::set_dialog_open(false);
                    tray::quit();
                }
                cx.notify();
            }));
        let cancel = div()
            .id("close-cancel")
            .cursor_pointer()
            .w_full()
            .py(px(4.))
            .flex()
            .justify_center()
            .text_size(px(12.5))
            .text_color(rgb(MUTED))
            .child("取消")
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_prompt = false;
                #[cfg(windows)]
                tray::set_dialog_open(false);
                cx.notify();
            }));
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(modal_overlay())
            .child(
                div()
                    .w(px(300.))
                    .rounded(px(14.))
                    .bg(rgb(WHITE))
                    .px(px(20.))
                    .py(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(FG))
                            .child("关闭窗口"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(MUTED))
                            .child("点击窗口右上角 × 时，要执行哪个操作？"),
                    )
                    .child(div().h(px(2.)))
                    .child(mini_btn)
                    .child(exit_btn)
                    .child(cancel),
            )
    }
}

impl Render for NiuDrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 首帧时窗口已真正创建：恢复当前显示器记住的位置/逻辑尺寸；没有记忆时按默认 720×720 居中显示
        if !self.docked {
            self.docked = true;
            dock::restore_initial_main_layout(window, self.settings.dock_edge == "bottom");
        }
        let content: gpui::AnyElement = match self.page {
            Page::Home => self.home_page(window, cx).into_any_element(),
            Page::Transfer => self.transfer_page(cx).into_any_element(),
            Page::General => self.general_page(cx).into_any_element(),
            Page::About => self.about_page(cx).into_any_element(),
        };
        let main_col = div()
            .flex()
            .flex_col()
            .flex_grow(1.)
            .min_w_0()
            .h_full()
            .child(self.header(cx));
        let modal = self.close_prompt.then(|| self.close_prompt_modal(cx).into_any_element());
        let fb_modal = (self.fb_view != 0).then(|| self.feedback_modal(cx).into_any_element());
        div()
            .relative()
            .flex()
            .flex_row()
            .size_full()
            .bg(rgb(window_bg()))
            .text_color(rgb(FG))
            .font_family("Microsoft YaHei UI")
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                this.send_dropped_files(files, cx);
            }))
            .when(self.rail_open, |d| d.child(self.rail(cx)))
            .child(main_col.child(content))
            .when_some(modal, |d, m| d.child(m))
            .when_some(fb_modal, |d, m| d.child(m))
    }
}

fn main() {
    if let Ok(outp) = std::env::var("NIUDROP_MI_REGTEST") {
        let r = xiaomi_login::self_test_register().unwrap_or_else(|e| format!("ERR: {e}"));
        let _ = std::fs::write(outp, r);
        return;
    }
    // 单实例：如果已经有 NiuDrop 在运行，直接把它的主窗口唤出来并退出本次启动
    #[cfg(windows)]
    {
        if tray::already_running() {
            tray::activate_existing();
            return;
        }
    }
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
    theme::set_dark(settings.dark_mode);
    if settings.start_with_windows {
        let _ = set_autostart(true);
    }
    migrate_legacy_data();
    let (tx, rx) = channel::<(u8, Value)>();
    // 启用自动检查更新时，启动后后台检查官网 version.json 是否有新版本（有则顶部提示条 + 托盘提醒）
    if settings.auto_update {
        let tx_upd = tx.clone();
        std::thread::spawn(move || {
            if std::env::var_os("NIUDROP_UPDATE_DEMO").is_some() {
                std::thread::sleep(Duration::from_millis(700));
                send_update_event(
                    &tx_upd,
                    &UpdateInfo {
                        tag: "v0.2.0".into(),
                        page: LANZOU_URL.into(),
                        prerelease: true,
                        download: None,
                    },
                    true,
                );
                return;
            }
            // 启动 10 秒后再检测新版本，避免和启动流程抢资源
            std::thread::sleep(Duration::from_secs(10));
            if let Ok(Some(info)) = fetch_latest_update() {
                send_update_event(&tx_upd, &info, false);
            }
        });
    }
    application().run(move |cx: &mut App| {
        let name_edit = Edit::make(cx, settings.device_name.clone());
        let folder_edit = Edit::make(cx, settings.folder.clone());
        let fb_desc_edit = Edit::make_multiline(cx, String::new(), 5);
        let fb_contact_edit = Edit::make(cx, String::new());
        let fb_reply_edit = Edit::make(cx, String::new());
        let ip = local_ipv4();
        let tx_main = tx.clone();
        let settings_main = settings.clone();
        // 初始位置：有上次关闭的几何就按它摆放（物理→逻辑换算），否则保持原来的默认右下角定位
        let (init_x, init_y, init_w, init_h) = dock::main_start_bounds(settings.window_geom);
        let bounds = Bounds::new(
            gpui::point(px(init_x), px(init_y)),
            size(px(init_w), px(init_h)),
        );
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: dock::initial_display_id(settings.window_geom),
                titlebar: None,
                kind: WindowKind::PopUp,
                is_minimizable: false,
                is_resizable: true,
                window_min_size: Some(size(px(dock::MAIN_MIN_W), px(dock::MAIN_MIN_H))),
                ..Default::default()
            },
            move |window, cx| {
                #[cfg(windows)]
                {
                    if let Some(h) = floatwin::winfloat::hwnd_of(window) {
                        tray::set_main(h);
                        tray::set_close_action(&settings_main.close_action);
                        tray::start();
                    }
                    // 无边框 PopUp 窗口补上系统缩放入口（四边/四角可拖动调整大小）
                    dock::enable_main_resize(window);
                }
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
                        send_queue: VecDeque::new(),
                        queue_pump_scheduled: false,
                        incoming: None,
                        notice: String::new(),
                        about_update_msg: String::new(),
                        hw_status: "未启动".into(),
                        mi_status: "未启动".into(),
                        op_status: "未启动".into(),
                        qs_status: "未启动".into(),
                        hw_child: None,
                        hw_in: None,
                        mi_child: None,
                        mi_in: None,
                        op_child: None,
                        op_in: None,
                        qs_child: None,
                        qs_in: None,
                        rx,
                        tx: tx_for_poll,
                        name_edit,
                        folder_edit,
                        send_speed: 0.0,
                        send_sample: None,
                        send_active: false,
                        send_asking: false,
                        send_done: 0,
                        send_total: 0,
                        send_peer: String::new(),
                        send_job_id: None,
                        last_float_done: None,
                        float_done_seq: 0,
                        float_reopen_at: std::time::Instant::now() + Duration::from_secs(3),
                        selected_default: None,
                        docked: false,
                        geom_dirty_at: None,
                        bounds_sub: None,
                        rail_open: true,
                        hw_last_try: None,
                        mi_last_try: None,
                        op_last_try: None,
                        qs_last_try: None,
                        mi_logging_in: false,
                        mi_qr: None,
                        mi_error: String::new(),
                        saved_at: None,
                        update_info: None,
                        upd: UpdateUi::default(),
                        update_dismissed: false,
                        activation_sub: None,
                        last_send: None,
                        send_retry_count: 0,
                        large_confirm: None,
                        keep_awake: false,
                        float_preview_at: None,
                        close_prompt: false,
                        fb_store: feedback::load_store(),
                        fb_view: 0,
                        fb_category: "other".into(),
                        fb_desc_edit,
                        fb_contact_edit,
                        fb_reply_edit,
                        fb_selected: None,
                        fb_diag_on: true,
                        fb_preview_open: false,
                        fb_preview_ctx: None,
                        fb_edit_subs: Vec::new(),
                        fb_msg: String::new(),
                        fb_busy: false,
                        fb_images: Vec::new(),
                        fb_poll_last: None,
                        fb_poll_pending: false,
                        fb_read_sent: std::collections::HashMap::new(),
                        logo_clicks: 0,
                        logo_click_last: None,
                        easter_devices: false,
                    };
                    let fb_desc_watch = app.fb_desc_edit.clone();
                    let fb_contact_watch = app.fb_contact_edit.clone();
                    app.fb_edit_subs.push(cx.observe(&fb_desc_watch, |_, _, cx| cx.notify()));
                    app.fb_edit_subs.push(cx.observe(&fb_contact_watch, |_, _, cx| cx.notify()));
                    if app.settings.huawei {
                        app.start_huawei(cx);
                    }
                    if app.settings.xiaomi {
                        app.start_xiaomi(cx);
                    }
                    if app.settings.oppo {
                        app.start_oppo(cx);
                    }
                    if app.settings.quickshare {
                        app.start_quickshare(cx);
                    }
                    #[cfg(debug_assertions)]
                    if demo_mode() {
                        let demo_devices: [(&str, &str, &str); 8] = [
                            ("铁牛的Xiaomi 17 Ultra", "Xiaomi 17 Ultra", "xiaomi"),
                            ("铁牛的MatePad Air", "HUAWEI MatePad Air", "huawei"),
                            ("华为 Mate 70 Pro", "HUAWEI Mate 70 Pro", "huawei"),
                            ("小米 Pad 7", "Xiaomi Pad 7", "xiaomi"),
                            ("书房的 MateBook", "HUAWEI MateBook", "huawei"),
                            ("客厅的 MatePad", "HUAWEI MatePad 11", "huawei"),
                            ("Xiaomi 15", "Xiaomi 15", "xiaomi"),
                            ("HUAWEI Pura 80", "HUAWEI Pura 80", "huawei"),
                        ];
                        for (i, (name, model, proto)) in demo_devices.into_iter().enumerate() {
                            app.peers.push(PeerInfo {
                                id: format!("demo-{i}"),
                                name: name.into(),
                                model: model.into(),
                                proto,
                            });
                        }
                        app.settings.default_devices = vec!["demo-0".into()];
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
                    // 轮询子进程事件：只有可见首页才按约 30fps 刷新以驱动雷达动画；
                    // 隐藏到托盘后降到 2fps 只收事件、不重绘。
                    cx.spawn(async move |weak, cx| loop {
                        let delay = weak
                            .update(cx, |this, _| {
                                if this.send_active
                                    || this.incoming.is_some()
                                    || !this.send_queue.is_empty()
                                {
                                    // 传输（含等待确认/排队）期间保持约 30fps 收取进度事件，
                                    // 否则主窗口隐藏时 500ms 轮询会把实时进度合并成一次 100%。
                                    Duration::from_millis(33)
                                } else if !main_window_visible() {
                                    Duration::from_millis(500)
                                } else if this.page == Page::Home {
                                    Duration::from_millis(33)
                                } else {
                                    Duration::from_millis(200)
                                }
                            })
                            .unwrap_or(Duration::from_millis(500));
                        cx.background_executor().timer(delay).await;
                        if weak
                            .update(cx, |this, cx| {
                                if tray::is_quitting() {
                                    cx.quit();
                                    return;
                                }
                                this.pump(cx);
                                if main_window_visible() {
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
                    app
                });
                // 主窗口失焦（点击桌面/其他程序空白处）时自动隐藏到托盘
                #[cfg(windows)]
                {
                    let close_entity = entity.clone();
                    window.on_window_should_close(cx, move |_window, cx| {
                        if tray::is_quitting() {
                            return true;
                        }
                        close_entity.update(cx, |app, cx| app.request_close(cx));
                        false
                    });
                    entity.update(cx, |app, cx| {
                        app.activation_sub = Some(cx.observe_window_activation(
                            window,
                            |_app, window, cx| {
                                if window.is_window_active() {
                                    // 从托盘重新显示时立即触发一次重绘，不等后台轮询定时器。
                                    cx.notify();
                                } else if !demo_mode()
                                    && !tray::is_quitting()
                                    && !tray::dialog_open()
                                {
                                    tray::hide_main_auto();
                                }
                            },
                        ));
                        // 用户拖动/缩放主窗口后记下最新位置与尺寸，延迟落盘并供下次启动恢复。
                        app.bounds_sub = Some(cx.observe_window_bounds(
                            window,
                            |app, window, _cx| {
                                app.capture_window_geom(window);
                            },
                        ));
                    });
                }
                // 拖动文件时弹出的悬浮投递框（启动后位于屏幕外，检测到拖动文件/传输时显示）
                floatwin::open_float_window(entity.clone(), cx);
                entity
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
        // 启动隐藏：GPUI 首次摆放窗口会晚于创建回调，延迟一点再移出屏幕，避免被初始定位覆盖
        #[cfg(windows)]
        if settings.start_hidden {
            let timer = cx
                .background_executor()
                .timer(Duration::from_millis(200));
            cx.spawn(async move |_cx| {
                timer.await;
                tray::hide_main();
            })
            .detach();
        }
    });
}

const FLOAT_W: f32 = 500.0;
const FLOAT_H: f32 = 100.0;
