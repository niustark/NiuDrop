// SPDX-License-Identifier: Apache-2.0
//! Setup 的 `--uninstall` 与独立 Uninstall.exe 共用的卸载流程。

use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};

use crate::cli::{arg_value, has_flag};
use crate::fsops::{self, Progress};
use crate::ui;

pub(crate) fn silent_progress() -> Progress {
    Progress::from_parts(Arc::new(AtomicU32::new(0)), Arc::new(Mutex::new(String::new())))
}

pub(crate) fn locate_uninstall_dir(args: &[String]) -> PathBuf {
    if let Some(d) = arg_value(args, "--dir") {
        return PathBuf::from(d);
    }
    let def = fsops::default_install_dir();
    if def.join("NiuDrop.exe").is_file() {
        return def;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            if parent.join("NiuDrop.exe").is_file() || parent.join("Uninstall.exe").is_file() {
                return parent.to_path_buf();
            }
        }
    }
    def
}

pub(crate) fn run_uninstall(args: &[String], silent: bool) -> Result<(), String> {
    let cleanup = has_flag(args, "--cleanup");
    let dir = locate_uninstall_dir(args);

    if !cleanup {
        if !silent && !ui::confirm_uninstall(&dir) {
            return Ok(());
        }
        return fsops::spawn_cleanup_copy(&dir, silent);
    }

    // Cleanup copy running from %TEMP%.
    if let Some(pid_s) = arg_value(args, "--wait-pid") {
        if let Ok(pid) = pid_s.parse::<u32>() {
            fsops::wait_for_pid(pid);
        }
    }

    let result = if silent {
        fsops::uninstall(&dir, silent_progress())
    } else {
        let target_dir = dir.clone();
        ui::run_progress(
            "卸载 NiuDrop",
            "正在卸载 NiuDrop",
            "正在准备卸载…",
            "卸载完成",
            "NiuDrop 已从电脑中移除。\n\n单击“完成”关闭窗口。",
            move |progress| fsops::uninstall(&target_dir, progress),
        )
    };

    fsops::schedule_self_delete();
    result
}