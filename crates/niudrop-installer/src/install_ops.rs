// SPDX-License-Identifier: Apache-2.0
//! 安装流程专用逻辑；仅 NiuDrop-Setup 引入，卸载程序不编译这些代码。

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
    KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::{
    BROWSEINFOW, IShellLinkW, SHBrowseForFolderW, SHGetPathFromIDListW, ShellLink, BIF_EDITBOX,
    BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
};

use crate::{fsops, payload};

pub const APP_VERSION: &str = env!("NIU_APP_VERSION");

unsafe fn reg_set_sz(hkey: HKEY, name: &str, value: &str) -> Result<(), String> {
    let name_w = fsops::wide(name);
    let val_w = fsops::wide(value);
    let bytes = std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2);
    let err = RegSetValueExW(
        hkey,
        PCWSTR(name_w.as_ptr()),
        None,
        REG_SZ,
        Some(bytes),
    );
    if err != ERROR_SUCCESS {
        return Err(format!("写入注册表值 {name} 失败: {}", err.0));
    }
    Ok(())
}

unsafe fn reg_set_dword(hkey: HKEY, name: &str, value: u32) -> Result<(), String> {
    let name_w = fsops::wide(name);
    let bytes = value.to_le_bytes();
    let err = RegSetValueExW(
        hkey,
        PCWSTR(name_w.as_ptr()),
        None,
        REG_DWORD,
        Some(&bytes),
    );
    if err != ERROR_SUCCESS {
        return Err(format!("写入注册表值 {name} 失败: {}", err.0));
    }
    Ok(())
}

fn write_uninstall_registry(dir: &Path) -> Result<(), String> {
    unsafe {
        let sub = fsops::wide(fsops::UNINSTALL_SUBKEY);
        let mut hkey = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if err != ERROR_SUCCESS {
            return Err(format!("无法创建卸载注册表项: {}", err.0));
        }
        let res = (|| -> Result<(), String> {
            let dir_s = dir.display().to_string();
            let exe = dir.join("NiuDrop.exe");
            let unins = dir.join(fsops::UNINSTALL_EXE);
            reg_set_sz(hkey, "DisplayName", fsops::APP_NAME)?;
            reg_set_sz(hkey, "DisplayVersion", APP_VERSION)?;
            reg_set_sz(hkey, "Publisher", fsops::APP_NAME)?;
            reg_set_sz(hkey, "DisplayIcon", &format!("{},0", exe.display()))?;
            reg_set_sz(hkey, "InstallLocation", &dir_s)?;
            reg_set_sz(
                hkey,
                "UninstallString",
                &format!("\"{}\" --uninstall", unins.display()),
            )?;
            reg_set_sz(
                hkey,
                "QuietUninstallString",
                &format!("\"{}\" --uninstall --silent", unins.display()),
            )?;
            reg_set_dword(hkey, "NoModify", 1)?;
            reg_set_dword(hkey, "NoRepair", 1)?;
            Ok(())
        })();
        let _ = RegCloseKey(hkey);
        res
    }
}

/// 清理 NiuDrop 的开机启动注册表项，保证安装后默认不会开机自启。
fn remove_autostart_entry() {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, HKEY_CURRENT_USER,
    };
    unsafe {
        let run = fsops::wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let name = fsops::wide("NiuDrop");
        let _ = RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(run.as_ptr()),
            PCWSTR(name.as_ptr()),
        );
    }
}

// ---------- shortcuts ----------

struct ComGuard(bool);

impl ComGuard {
    fn new() -> Result<Self, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_ok() {
                Ok(ComGuard(true))
            } else if hr.0 == 0x8001_0106u32 as i32 {
                // RPC_E_CHANGED_MODE: already initialized differently, don't uninit.
                Ok(ComGuard(false))
            } else {
                Err(format!("COM 初始化失败: 0x{:08X}", hr.0 as u32))
            }
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn create_shortcut(
    lnk_path: &Path,
    target: &Path,
    args: &str,
    description: &str,
    icon: &Path,
    workdir: &Path,
) -> Result<(), String> {
    let _com = ComGuard::new()?;
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let target_w = wide(&target.display().to_string());
        link.SetPath(PCWSTR(target_w.as_ptr())).map_err(|e| e.to_string())?;
        let args_w = wide(args);
        link.SetArguments(PCWSTR(args_w.as_ptr())).map_err(|e| e.to_string())?;
        let desc_w = wide(description);
        link.SetDescription(PCWSTR(desc_w.as_ptr())).map_err(|e| e.to_string())?;
        let work_w = wide(&workdir.display().to_string());
        link.SetWorkingDirectory(PCWSTR(work_w.as_ptr()))
            .map_err(|e| e.to_string())?;
        let icon_w = wide(&icon.display().to_string());
        link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0)
            .map_err(|e| e.to_string())?;
        let persist: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        if let Some(parent) = lnk_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建快捷方式目录失败: {e}"))?;
        }
        let lnk_w = wide(&lnk_path.display().to_string());
        persist
            .Save(PCWSTR(lnk_w.as_ptr()), true)
            .map_err(|e| format!("写入快捷方式失败: {e}"))?;
    }
    Ok(())
}

fn create_shortcuts(dir: &Path, desktop: bool) -> Result<(), String> {
    let exe = dir.join("NiuDrop.exe");
    let unins = dir.join(fsops::UNINSTALL_EXE);
    let menu = fsops::start_menu_dir();
    fs::create_dir_all(&menu).map_err(|e| format!("创建开始菜单目录失败: {e}"))?;
    create_shortcut(
        &menu.join("NiuDrop.lnk"),
        &exe,
        "",
        "NiuDrop",
        &exe,
        dir,
    )?;
    create_shortcut(
        &menu.join("卸载 NiuDrop.lnk"),
        &unins,
        "--uninstall",
        "卸载 NiuDrop",
        &exe,
        dir,
    )?;
    if desktop {
        let desktop = fsops::desktop_dir();
        let _ = fs::create_dir_all(&desktop);
        create_shortcut(
            &desktop.join("NiuDrop.lnk"),
            &exe,
            "",
            "NiuDrop",
            &exe,
            dir,
        )?;
    }
    Ok(())
}

// ---------- install ----------

/// `keep_user_config` 为真时视为应用内一键升级：保留用户已有的“开机启动/启动后隐藏”设置
pub fn install(
    dir: &Path,
    desktop_shortcut: bool,
    keep_user_config: bool,
    progress: fsops::Progress,
) -> Result<(), String> {
    progress.set(2, "准备安装目录…");
    if dir.as_os_str().is_empty() || dir.parent().is_none() {
        return Err("安装目录无效".into());
    }
    fs::create_dir_all(dir).map_err(|e| format!("无法创建安装目录 {}: {e}", dir.display()))?;

    progress.set(8, "正在结束正在运行的 NiuDrop…");
    fsops::kill_processes();

    progress.set(14, "清理旧版本残留文件…");
    // 旧版把许可/说明文件散放在安装根目录，升级后统一迁入 licenses/
    for legacy in fsops::LEGACY_DOC_FILES {
        let _ = fs::remove_file(dir.join(legacy));
    }
    // licenses/README.md 已不再随程序分发，升级时清掉旧副本
    let _ = fs::remove_file(dir.join("licenses").join("README.md"));
    let _ = fs::remove_file(dir.join("unins000.exe"));
    let _ = fs::remove_file(dir.join("unins000.dat"));
    let _ = fs::remove_file(dir.join(fsops::LEGACY_UNINSTALL_EXE));

    let entries = payload::entries()?;
    let has_uninstaller = entries.iter().any(|e| e.name == fsops::UNINSTALL_EXE);
    let total = entries.len().max(1) as u32;
    for (i, entry) in entries.iter().enumerate() {
        let stage = format!("正在释放 {}…", entry.name);
        progress.set(18 + (i as u32 * 42) / total, stage);
        let dst = dir.join(&entry.name);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
        }
        let file_name = dst
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("无效的文件名: {}", entry.name))?;
        let tmp = dst.with_file_name(format!(".{file_name}.tmp"));
        fs::write(&tmp, &entry.data)
            .map_err(|e| format!("写入 {} 失败: {e}", tmp.display()))?;
        if dst.exists() {
            let _ = fs::remove_file(&dst);
        }
        fs::rename(&tmp, &dst)
            .map_err(|e| format!("替换 {} 失败: {e}", dst.display()))?;
    }

    // 安装时写入默认设置：华为/小米互传默认开启，OPPO/一加/真我互传默认关闭；
    // “开机启动”“启动后隐藏窗口”默认关闭（全新安装写入显式 false，覆盖安装也强制重置为关闭）。
    let data_dir = dir.join("data");
    let settings_path = data_dir.join("settings.json");
    if fs::create_dir_all(&data_dir).is_ok() {
        let mut obj = fs::read_to_string(&settings_path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        if obj.is_empty() {
            obj.insert("huawei".into(), true.into());
            obj.insert("xiaomi".into(), true.into());
            obj.insert("oppo".into(), false.into());
        }
        // 一键升级不覆盖用户的启动偏好，也不清掉已有的开机启动项
        if !keep_user_config {
            obj.insert("start_with_windows".into(), false.into());
            obj.insert("start_hidden".into(), false.into());
        }
        let _ = fs::write(
            &settings_path,
            serde_json::Value::Object(obj).to_string(),
        );
    }
    if !keep_user_config {
        remove_autostart_entry();
    }

    progress.set(64, "正在写入卸载程序…");
    if !has_uninstaller {
        let self_exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {e}"))?;
        let unins_dst = dir.join(fsops::UNINSTALL_EXE);
        let unins_tmp = dir.join(format!(".{}.tmp", fsops::UNINSTALL_EXE));
        fs::copy(&self_exe, &unins_tmp).map_err(|e| format!("写入卸载程序失败: {e}"))?;
        if unins_dst.exists() {
            let _ = fs::remove_file(&unins_dst);
        }
        fs::rename(&unins_tmp, &unins_dst).map_err(|e| format!("替换卸载程序失败: {e}"))?;
    }

    progress.set(74, "正在创建快捷方式…");
    create_shortcuts(dir, desktop_shortcut)?;

    progress.set(84, "正在写入卸载信息…");
    write_uninstall_registry(dir)?;
    // Remove stale Inno Setup uninstall entry (same registry key is overwritten above,
    // legacy key is removed inside delete_registry_keys only on uninstall).
    unsafe {
        let sub = fsops::wide(fsops::LEGACY_INNO_SUBKEY);
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr()));
    }

    progress.set(92, "正在配置防火墙规则…");
    fsops::set_firewall(dir, true);

    progress.set(100, "安装完成");
    Ok(())
}

// ---------- dialogs helpers ----------

pub fn browse_folder(initial: &Path) -> Option<PathBuf> {
    let _com = ComGuard::new().ok()?;
    unsafe {
        let title = wide("选择 NiuDrop 安装目录");
        let buf = [0u16; 260];
        let mut display = buf;
        let bi = BROWSEINFOW {
            hwndOwner: HWND::default(),
            pidlRoot: std::ptr::null_mut(),
            pszDisplayName: windows::core::PWSTR(display.as_mut_ptr()),
            lpszTitle: PCWSTR(title.as_ptr()),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
            lpfn: None,
            lParam: windows::Win32::Foundation::LPARAM(0),
            iImage: 0,
        };
        let _ = initial;
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut path_buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl as *const _, &mut path_buf).as_bool();
        CoTaskMemFree(Some(pidl as *const std::ffi::c_void));
        if !ok {
            return None;
        }
        let len = path_buf.iter().position(|&c| c == 0).unwrap_or(0);
        if len == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&path_buf[..len])))
    }
}