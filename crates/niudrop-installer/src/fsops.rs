// SPDX-License-Identifier: Apache-2.0
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::SHGetSpecialFolderPathW;

pub(crate) const APP_NAME: &str = "NiuDrop";
pub(crate) const DEFAULT_DIR: &str = r"D:\Program Files\NiuDrop";
pub(crate) const UNINSTALL_EXE: &str = "Uninstall.exe";
pub(crate) const LEGACY_UNINSTALL_EXE: &str = "NiuDropUninstall.exe";
pub(crate) const UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\NiuDrop";
pub(crate) const LEGACY_INNO_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{A7C2E6B1-3F4D-4C8A-9E21-6D5B0F7A9C31}_is1";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FW_RULES: [(&str, &str); 4] = [
    ("NiuDrop Xiaomi receiver", "XiaoMiShare.exe"),
    ("NiuDrop Huawei share", "HuaweiShare.exe"),
    ("NiuDrop OPPO share", "OPPOshare.exe"),
    ("NiuDrop App", "NiuDrop.exe"),
];
const LEGACY_FW_RULES: [&str; 0] = [];
pub(crate) const LEGACY_DOC_FILES: [&str; 7] = [
    "LICENSE",
    "LICENSE-GPL-3.0.txt",
    "LICENSE-APACHE-2.0.txt",
    "LICENSE.hyperclix.txt",
    "THIRD-PARTY-NOTICES.txt",
    "SOURCE.txt",
    "README.md",
];
const KILL_TARGETS: [&str; 4] = [
    "NiuDrop.exe",
    "HuaweiShare.exe",
    "OPPOshare.exe",
    "XiaoMiShare.exe",
];

pub struct Progress {
    pct: Arc<AtomicU32>,
    stage: Arc<Mutex<String>>,
}

impl Progress {
    pub fn from_parts(pct: Arc<AtomicU32>, stage: Arc<Mutex<String>>) -> Self {
        Self { pct, stage }
    }

    pub fn set(&self, pct: u32, stage: impl Into<String>) {
        self.pct.store(pct.min(100), Ordering::Relaxed);
        if let Ok(mut g) = self.stage.lock() {
            *g = stage.into();
        }
    }
}

// ---------- small helpers ----------

pub(crate) fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn hidden(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
}

fn run_tool(exe: &str, args: &[String]) {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    hidden(&mut cmd);
    let _ = cmd.status();
}

pub(crate) fn kill_processes() {
    for name in KILL_TARGETS {
        run_tool("taskkill.exe", &["/F".into(), "/IM".into(), name.into()]);
    }
}

pub fn default_install_dir() -> PathBuf {
    if let Some(dir) = read_install_location() {
        return dir;
    }
    PathBuf::from(DEFAULT_DIR)
}

fn read_install_location() -> Option<PathBuf> {
    unsafe {
        for subkey in [UNINSTALL_SUBKEY, LEGACY_INNO_SUBKEY] {
            let mut hkey = HKEY::default();
            let sub = wide(subkey);
            let err = RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sub.as_ptr()),
                None,
                KEY_READ,
                &mut hkey,
            );
            if err != ERROR_SUCCESS {
                continue;
            }
            let name = if subkey == UNINSTALL_SUBKEY {
                "InstallLocation"
            } else {
                "Inno Setup: App Path"
            };
            let value = reg_query_sz(hkey, name);
            let _ = RegCloseKey(hkey);
            if let Some(v) = value {
                if !v.is_empty() {
                    return Some(PathBuf::from(v));
                }
            }
        }
    }
    None
}

unsafe fn reg_query_sz(hkey: HKEY, value_name: &str) -> Option<String> {
    let name = wide(value_name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut size: u32 = 0;
    let err = RegQueryValueExW(
        hkey,
        PCWSTR(name.as_ptr()),
        None,
        Some(&mut ty),
        None,
        Some(&mut size),
    );
    if err != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size2 = (buf.len() * 2) as u32;
    let err = RegQueryValueExW(
        hkey,
        PCWSTR(name.as_ptr()),
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr() as *mut u8),
        Some(&mut size2),
    );
    if err != ERROR_SUCCESS {
        return None;
    }
    let len = (size2 as usize / 2).min(buf.len());
    let mut end = len;
    while end > 0 && buf[end - 1] == 0 {
        end -= 1;
    }
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn delete_registry_keys() {
    unsafe {
        for subkey in [UNINSTALL_SUBKEY, LEGACY_INNO_SUBKEY] {
            let sub = wide(subkey);
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr()));
        }
        let run = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let name = wide(APP_NAME);
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(run.as_ptr()), PCWSTR(name.as_ptr()));
    }
}

// ---------- shortcuts ----------

pub(crate) fn start_menu_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join(r"Microsoft\Windows\Start Menu\Programs\NiuDrop")
}

pub(crate) fn desktop_dir() -> PathBuf {
    unsafe {
        let mut buf = [0u16; 260];
        let ok = SHGetSpecialFolderPathW(None, &mut buf, 0x0010, false);
        if ok.as_bool() {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        }
    }
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Administrator"))
        .join("Desktop")
}

fn delete_shortcuts() {
    let menu = start_menu_dir();
    let _ = fs::remove_file(menu.join("NiuDrop.lnk"));
    let _ = fs::remove_file(menu.join("卸载 NiuDrop.lnk"));
    let _ = fs::remove_dir(&menu);
    let _ = fs::remove_file(desktop_dir().join("NiuDrop.lnk"));
}

// ---------- firewall ----------

pub(crate) fn set_firewall(dir: &Path, add: bool) {
    for name in LEGACY_FW_RULES {
        run_tool(
            "netsh.exe",
            &[
                "advfirewall".into(),
                "firewall".into(),
                "delete".into(),
                "rule".into(),
                format!("name={name}"),
            ],
        );
    }
    for (name, file) in FW_RULES {
        // Do not embed quotes here: std::process::Command already quotes arguments with spaces.
        let rule = format!("name={name}");
        if add {
            let exe = dir.join(file);
            let prog = format!("program={}", exe.display());
            run_tool(
                "netsh.exe",
                &[
                    "advfirewall".into(),
                    "firewall".into(),
                    "delete".into(),
                    "rule".into(),
                    rule.clone(),
                ],
            );
            run_tool(
                "netsh.exe",
                &[
                    "advfirewall".into(),
                    "firewall".into(),
                    "add".into(),
                    "rule".into(),
                    rule,
                    "dir=in".into(),
                    "action=allow".into(),
                    prog,
                    "enable=yes".into(),
                    "profile=any".into(),
                ],
            );
        } else {
            run_tool(
                "netsh.exe",
                &[
                    "advfirewall".into(),
                    "firewall".into(),
                    "delete".into(),
                    "rule".into(),
                    rule,
                ],
            );
        }
    }
}

// ---------- uninstall ----------

fn is_safe_install_dir(dir: &Path) -> bool {
    let s = dir.display().to_string();
    if s.len() < 6 {
        return false;
    }
    let p = dir.to_string_lossy().to_lowercase();
    if p == r"c:\windows" || p == r"c:\program files" || p == r"c:\" || p.ends_with(":\\") {
        return false;
    }
    dir.join("NiuDrop.exe").is_file() || dir.join(UNINSTALL_EXE).is_file()
}

pub fn wait_for_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, 15_000);
        }
    }
}

pub fn uninstall(dir: &Path, progress: Progress) -> Result<(), String> {
    progress.set(5, "正在结束 NiuDrop 相关进程…");
    // The temporary uninstaller must not kill itself: it runs from %TEMP%.
    kill_processes();
    thread::sleep(Duration::from_millis(300));

    progress.set(20, "正在删除快捷方式…");
    delete_shortcuts();

    progress.set(35, "正在移除防火墙规则…");
    set_firewall(dir, false);

    progress.set(50, "正在清理注册表…");
    delete_registry_keys();

    progress.set(65, "正在删除程序文件…");
    if is_safe_install_dir(dir) {
        let mut last_err = None;
        for _ in 0..12 {
            match fs::remove_dir_all(dir) {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    thread::sleep(Duration::from_millis(350));
                }
            }
        }
        if let Some(e) = last_err {
            return Err(format!("删除安装目录失败 {}: {e}", dir.display()));
        }
    } else {
        // Fallback: remove known files only, never an arbitrary directory.
        for name in [
            "NiuDrop.exe",
            "HuaweiShare.exe",
            "OPPOshare.exe",
            "XiaoMiShare.exe",
            UNINSTALL_EXE,
            LEGACY_UNINSTALL_EXE,
        ] {
            let _ = fs::remove_file(dir.join(name));
        }
        for name in LEGACY_DOC_FILES {
            let _ = fs::remove_file(dir.join(name));
        }
        let _ = fs::remove_dir_all(dir.join("licenses"));
        let _ = fs::remove_dir(dir.join("data"));
        let _ = fs::remove_dir(dir);
    }

    progress.set(100, "卸载完成");
    Ok(())
}

pub fn spawn_cleanup_copy(dir: &Path, silent: bool) -> Result<(), String> {
    let self_exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {e}"))?;
    let temp = std::env::temp_dir();
    let pid = std::process::id();
    let copy = temp.join(format!("Uninstall-{pid}.exe"));
    fs::copy(&self_exe, &copy).map_err(|e| format!("创建临时卸载程序失败: {e}"))?;
    let mut cmd = Command::new(&copy);
    cmd.arg("--uninstall")
        .arg("--cleanup")
        .arg("--dir")
        .arg(dir)
        .arg("--wait-pid")
        .arg(pid.to_string());
    if silent {
        cmd.arg("--silent");
    }
    hidden(&mut cmd);
    cmd.spawn().map_err(|e| format!("启动卸载程序失败: {e}"))?;
    Ok(())
}

pub fn schedule_self_delete() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let s = exe.display().to_string();
    let target = std::env::temp_dir()
        .join("niudrop-uninstall-cleanup.cmd");
    let script = format!(
        "@echo off\r\nping -n 2 127.0.0.1 >nul\r\ndel /f /q \"{s}\" >nul 2>nul\r\ndel /f /q \"%~f0\" >nul 2>nul\r\n"
    );
    if fs::write(&target, script).is_ok() {
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/C").arg(&target);
        hidden(&mut cmd);
        let _ = cmd.spawn();
    }
}

