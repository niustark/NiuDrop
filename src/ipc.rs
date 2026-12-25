// SPDX-License-Identifier: Apache-2.0
//! 协议 worker 子进程的启动与 stdout/stderr 事件转发。

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;

pub(super) fn worker_exe(name: &str) -> PathBuf {
    // 安装版：worker 与主程序同目录，由安装包一起部署
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(std::path::Path::new(".")).join(name)
}

pub(super) fn spawn_worker(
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

