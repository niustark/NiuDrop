#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 便携版防火墙规则小工具：以管理员身份把同目录三个程序加入 Windows 防火墙入站白名单。
//! 规则名带 "Portable"，避免覆盖安装版 NiuDrop 的规则；`--remove` 可删除。

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
};

const RULES: [(&str, &str); 4] = [
    ("NiuDrop Portable App", "NiuDrop.exe"),
    ("NiuDrop Portable Xiaomi receiver", "XiaoMiShare.exe"),
    ("NiuDrop Portable Huawei share", "HuaweiShare.exe"),
    ("NiuDrop Portable OPPO share", "OPPOshare.exe"),
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn message(title: &str, text: &str, error: bool) {
    let t = wide(title);
    let b = wide(text);
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(b.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | icon | MB_SETFOREGROUND,
        );
    }
}

fn netsh(args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new("netsh.exe");
    cmd.args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let status = cmd.status().map_err(|e| format!("无法运行 netsh.exe: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("netsh 返回错误码 {:?}", status.code()))
    }
}

fn run(remove: bool) -> Result<String, String> {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .ok_or_else(|| "无法获取工具所在目录".to_string())?;

    if !remove {
        let missing: Vec<&str> = RULES
            .iter()
            .map(|(_, f)| *f)
            .filter(|f| !dir.join(f).is_file())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "以下程序不在工具同目录，请先把整个便携版文件夹解压到固定位置：\n{}",
                missing.join("\n")
            ));
        }
    }

    for (name, file) in RULES {
        let rule = format!("name={name}");
        netsh(&[
            "advfirewall".into(),
            "firewall".into(),
            "delete".into(),
            "rule".into(),
            rule.clone(),
        ])
        .ok();
        if !remove {
            let exe = dir.join(file);
            let prog = format!("program={}", exe.display());
            netsh(&[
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
            ])
            .map_err(|e| format!("添加防火墙规则失败（{}）：{e}", name))?;
        }
    }

    if remove {
        Ok(format!("已删除便携版 NiuDrop 防火墙规则。\n\n目录：\n{}", dir.display()))
    } else {
        Ok(format!(
            "已为便携版 NiuDrop 添加 Windows 防火墙入站允许规则。\n\n目录：\n{}\n\n如果以后移动了文件夹，请重新运行本工具；不再使用时可运行 `AddFirewallRule.exe --remove` 清理规则。",
            dir.display()
        ))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = args.iter().any(|a| a == "--silent");
    let remove = args.iter().any(|a| a == "--remove");
    match run(remove) {
        Ok(msg) => {
            if !silent {
                message("NiuDrop 便携版防火墙", &msg, false);
            }
        }
        Err(err) => {
            if !silent {
                message("NiuDrop 便携版防火墙", &err, true);
            }
            std::process::exit(1);
        }
    }
}