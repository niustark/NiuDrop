#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fsops;
mod install_ops;
mod install_ui;
mod payload;
mod ui;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};

use fsops::Progress;
use install_ops::APP_VERSION;

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], key: &str) -> bool {
    args.iter().any(|a| a == key)
}

fn silent_progress() -> Progress {
    Progress::from_parts(Arc::new(AtomicU32::new(0)), Arc::new(Mutex::new(String::new())))
}

fn launch_app(dir: &Path) -> Result<(), String> {
    let exe = dir.join("NiuDrop.exe");
    Command::new(&exe)
        .current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 NiuDrop 失败: {e}"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = has_flag(&args, "--silent");
    let exe_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let uninstall_mode = has_flag(&args, "--uninstall") || exe_name.contains("uninstall");

    if uninstall_mode {
        if let Err(e) = run_uninstall(&args, silent) {
            if !silent {
                eprintln!("{e}");
            }
            std::process::exit(1);
        }
    } else if let Err(e) = run_install(&args, silent) {
        if !silent {
            eprintln!("{e}");
        }
        std::process::exit(1);
    }
}

fn run_install(args: &[String], silent: bool) -> Result<(), String> {
    let mut dir = arg_value(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(fsops::default_install_dir);
    let desktop_override = if has_flag(args, "--no-desktop") {
        Some(false)
    } else if has_flag(args, "--desktop") {
        Some(true)
    } else {
        None
    };
    let no_launch = has_flag(args, "--no-launch");
    // 应用内一键更新：保留用户设置的“开机启动/启动后隐藏”，并在装完后自动拉起新版本
    let upgrade = has_flag(args, "--upgrade");

    if silent {
        let desktop = match desktop_override {
            Some(v) => v,
            // 升级时沿用“桌面快捷方式是否还在”，不凭升级动作把它加回来
            None if upgrade => fsops::desktop_dir().join("NiuDrop.lnk").is_file(),
            None => true,
        };
        install_ops::install(&dir, desktop, upgrade, silent_progress())?;
        // 静默安装默认不启动；带 --launch 时按一键更新流程拉起新版本
        if has_flag(args, "--launch") && !no_launch {
            let _ = launch_app(&dir);
        }
        return Ok(());
    }

    let desktop = loop {
        match install_ui::confirm_install(APP_VERSION, &dir) {
            install_ui::InstallAction::Install { desktop } => break desktop,
            install_ui::InstallAction::ChangeDir => {
                if let Some(new_dir) = install_ops::browse_folder(&dir) {
                    dir = new_dir;
                }
            }
            install_ui::InstallAction::Cancel => return Ok(()),
        }
    };

    let install_dir = dir.clone();
    let success_content = format!(
        "NiuDrop {APP_VERSION} 已成功安装到：\n{}\n\n单击“完成”关闭窗口。",
        install_dir.display()
    );
    let result = ui::run_progress(
        "安装 NiuDrop",
        &format!("正在安装 NiuDrop {APP_VERSION}"),
        "正在准备安装…",
        "安装完成",
        &success_content,
        move |progress| install_ops::install(&install_dir, desktop, false, progress),
    )?;
    let _ = result;
    if !no_launch {
        let _ = launch_app(&dir);
    }
    Ok(())
}

fn locate_uninstall_dir(args: &[String]) -> PathBuf {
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

fn run_uninstall(args: &[String], silent: bool) -> Result<(), String> {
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