#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod fsops;
mod install_ops;
mod install_ui;
mod payload;
mod ui;
mod uninstall_flow;
mod util;

use std::path::{Path, PathBuf};
use std::process::Command;

use cli::{arg_value, has_flag};
use install_ops::APP_VERSION;
use uninstall_flow::silent_progress;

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
        if let Err(e) = uninstall_flow::run_uninstall(&args, silent) {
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
    ui::run_progress(
        "安装 NiuDrop",
        &format!("正在安装 NiuDrop {APP_VERSION}"),
        "正在准备安装…",
        "安装完成",
        &success_content,
        move |progress| install_ops::install(&install_dir, desktop, false, progress),
    )?;
    if !no_launch {
        let _ = launch_app(&dir);
    }
    Ok(())
}
