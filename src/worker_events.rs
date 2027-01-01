// SPDX-License-Identifier: Apache-2.0
//! 主循环的 worker 消息分发、子进程健康检查与定时收尾。

use crate::*;

impl NiuDrop {
    /// 拖动/缩放落盘、悬浮窗补建与局域网地址同步。
    pub(crate) fn pump_housekeeping(&mut self, cx: &mut Context<Self>) {
        if self
            .geom_dirty_at
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(350))
        {
            self.geom_dirty_at = None;
            dock::persist_screen_layouts();
            save_settings(&self.settings);
        }
        if tray::float_hwnd() == 0 && std::time::Instant::now() >= self.float_reopen_at {
            self.float_reopen_at = std::time::Instant::now() + Duration::from_secs(3);
            let entity = cx.entity();
            floatwin::open_float_window(entity, cx);
        }
        self.sync_local_ip(cx);
    }

    /// 排空窗口消息通道，把 worker 事件交给对应处理器。
    pub(crate) fn pump_worker_events(&mut self, cx: &mut Context<Self>) {
        while let Ok((tag, v)) = self.rx.try_recv() {
            self.dispatch_worker_event(tag, &v, cx);
        }
    }

    fn dispatch_worker_event(&mut self, tag: u8, v: &Value, cx: &mut Context<Self>) {
        match v["event"].as_str().unwrap_or("") {
            "peer" => self.on_worker_peer(tag, v),
            "peer_gone" => self.on_worker_peer_gone(v),
            "asked" => self.on_worker_asked(tag, v),
            "incoming" => self.on_worker_incoming(v),
            "stored" => self.on_worker_stored(v, cx),
            "lost" => self.on_worker_lost(v, cx),
            "send" => self.on_worker_send(v, cx),
            "send_file" => self.on_worker_send_file(v),
            "fb_submitted" => self.on_fb_submitted(v, cx),
            "fb_synced" => self.on_fb_synced(v, cx),
            "fb_reply_result" => self.on_fb_reply_result(v, cx),
            "fb_read_result" => self.on_fb_read_result(v),
            "fb_images_picked" => {
                #[cfg(windows)]
                tray::set_dialog_open(false);
                self.on_fb_images_picked(v, cx);
            }
            "folder_picked" => self.on_worker_folder_picked(v, cx),
            "update_result" | "update" | "update_progress" | "update_downloaded"
            | "update_failed" | "update_canceled" | "update_installing" => {
                self.on_worker_update_event(v["event"].as_str().unwrap_or(""), v, cx)
            }
            "log" | "mi_login_qr" | "mi_login_ok" | "mi_login_err" => {
                self.on_worker_status_event(tag, v, cx)
            }
            _ => {}
        }
    }

    fn on_worker_peer(&mut self, tag: u8, v: &Value) {
        let id = v["id"].as_str().unwrap_or_default().to_string();
        let name = v["name"].as_str().unwrap_or("设备").to_string();
        let model = v["model"].as_str().unwrap_or("").to_string();
        let Some(proto) = tag_proto(tag) else { return };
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

    fn on_worker_peer_gone(&mut self, v: &Value) {
        let id = v["id"].as_str().unwrap_or_default();
        self.peers.retain(|p| p.id != id);
    }

    fn on_worker_asked(&mut self, tag: u8, v: &Value) {
        let id = v["id"].as_str().unwrap_or_default().to_string();
        let sender = v["sender"].as_str().unwrap_or("设备").to_string();
        let total = v["total"].as_u64().unwrap_or(0);
        let count = v["files"].as_array().map(|a| a.len()).unwrap_or(0);
        let Some(proto) = tag_proto(tag) else { return };
        // 上一张确认卡还没处理就被新请求覆盖时，先替它拒绝，避免对面干等
        if let Some(old) = self.incoming.take()
            && old.state == 0 {
                self.cmd_to(old.proto, json!({"do":"answer","id":old.id,"accept":false}));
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
        // 自动接收策略：关闭时逐次询问，全部时直接接收
        let id2 = self.incoming.as_ref().map(|i| i.id.clone()).unwrap_or_default();
        let auto = self.settings.auto_accept == "all";
        if auto {
            self.cmd_to(proto, json!({"do":"answer","id":id2,"accept":true}));
            if let Some(inc) = self.incoming.as_mut() {
                inc.state = 1;
            }
        }
    }

    fn on_worker_incoming(&mut self, v: &Value) {
        if let Some(inc) = self.incoming.as_mut()
            && inc.id == v["id"].as_str().unwrap_or_default() {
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

    fn on_worker_folder_picked(&mut self, v: &Value, cx: &mut Context<Self>) {
        #[cfg(windows)]
        tray::set_dialog_open(false);
        let p = v["path"].as_str().unwrap_or("");
        if !p.is_empty() {
            self.folder_edit.update(cx, |e, _| e.reset(p.to_string()));
            if self.settings.folder != p {
                self.settings.folder = p.to_string();
                save_settings(&self.settings);
                self.stop_huawei();
                self.stop_xiaomi();
                self.stop_oppo();
                self.stop_quickshare();
                self.apply_transfer_switches(cx);
                self.notice = format!("接收文件夹已更改为 {p}");
            }
        }
    }

    fn on_worker_stored(&mut self, v: &Value, cx: &mut Context<Self>) {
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
        let sorted: Vec<(String, String)> = names
            .iter()
            .map(|n| {
                (
                    n.clone(),
                    std::path::Path::new(&folder)
                        .join(n)
                        .to_string_lossy()
                        .to_string(),
                )
            })
            .collect();
        for (n, full) in sorted.iter().take(20) {
            // 自动复制收到的文本：收到纯文本文件时写入剪贴板
            if self.settings.copy_received_text {
                let ext = std::path::Path::new(n.as_str())
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase());
                if matches!(ext.as_deref(), Some("txt" | "text" | "md" | "log"))
                    && let Ok(meta) = std::fs::metadata(full)
                        && meta.len() <= 512 * 1024
                            && let Ok(text) = std::fs::read_to_string(full) {
                                cx.write_to_clipboard(
                                    gpui::ClipboardItem::new_string(text),
                                );
                            }
            }
            self.history.insert(
                0,
                HistItem {
                    name: n.clone(),
                    folder: folder.clone(),
                    peer: sender.clone(),
                    path: full.clone(),
                    dir: 0,
                },
            );
        }
        if self.history.len() > 50 {
            self.history.truncate(50);
        }
        let done_snap = self.incoming.as_ref().map(|inc| crate::floatwin::FadeSnap::Recv {
            sender: inc.sender.clone(),
            done: inc.total.max(inc.done),
            total: inc.total,
            speed: 0.0,
            state: 1,
            queued: self.send_queue.len(),
        });
        if self.incoming.as_ref().is_some_and(|inc| Some(inc.id.as_str()) == v["id"].as_str() || v["id"].is_null()) {
            self.incoming = None;
        }
        if let Some(snap) = done_snap && snap.total() > 0 {
            self.record_float_done(snap);
        }
        self.notice = format!("已收到 {} 个文件 → {}", names.len().max(1), folder);
        if self.settings.sound {
            sound::play();
        }
        self.schedule_pump_send_queue(cx);
    }

    fn on_worker_lost(&mut self, v: &Value, cx: &mut Context<Self>) {
        let id = v["id"].as_str().unwrap_or_default();
        let reason = v["reason"].as_str().unwrap_or("");
        let space_rejected = reason == "insufficient_space";
        if space_rejected {
            let total = v["total"].as_u64().unwrap_or(0);
            let required = v["required"]
                .as_u64()
                .unwrap_or_else(|| total.saturating_add(16 << 20));
            let available = v["available"].as_u64().unwrap_or(0);
            self.notice =
                huawei_space_reject_notice(total, required, available);
        }
        // 只处理当前正在进行的接收任务；传输成功后 worker 重新挂起的空闲接收
        // 在会话正常关闭时也会失败一次，不能拿它覆盖“已收到文件”的提示。
        if self
            .incoming
            .as_ref()
            .is_some_and(|inc| id.is_empty() || inc.id == id)
        {
            self.incoming = None;
            if !space_rejected {
                self.notice = match v["rxStage"].as_str().filter(|s| !s.is_empty()) {
                    Some(stage) => {
                        format!("传输取消或中断（{}）: {reason}", rx_stage_label(stage))
                    }
                    None => format!("传输取消或中断: {reason}"),
                };
            }
        }
        self.schedule_pump_send_queue(cx);
    }

    fn on_worker_send(&mut self, v: &Value, cx: &mut Context<Self>) {
        let state = v["state"].as_str().unwrap_or("");
        if state != "sending" && state != "asking" {
            self.send_sample = None;
            self.send_speed = 0.0;
        }
        match state {
            "asking" => {
                self.send_active = true;
                self.send_asking = true;
                self.send_done = 0;
                self.send_total = 0;
            }
            "sending" => {
                self.send_active = true;
                self.send_asking = false;
            }
            _ => {
                self.send_active = false;
                self.send_asking = false;
                self.send_job_id = None;
            }
        }
        let mut retrying = false;
        let notice = match state {
            "asking" => "等待对方确认…".into(),
            "sending" => {
                let d = v["done"].as_u64().unwrap_or(0);
                let t = v["total"].as_u64().unwrap_or(0);
                self.send_done = d;
                self.send_total = t;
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
                format!(
                    "发送中 {:.1} / {:.1} MB · {:.1} MB/s",
                    d as f64 / 1048576.0,
                    t as f64 / 1048576.0,
                    self.send_speed / 1048576.0
                )
            }
            "sent" => {
                let total = if self.send_total > 0 {
                    self.send_total.max(self.send_done)
                } else {
                    self.pending_send
                        .as_ref()
                        .map(|(_, files)| {
                            files
                                .iter()
                                .filter_map(|f| std::fs::metadata(f).ok())
                                .map(|m| m.len())
                                .sum::<u64>()
                        })
                        .unwrap_or(0)
                };
                if total > 0 {
                    self.record_float_done(crate::floatwin::FadeSnap::Send {
                        peer: self.send_peer.clone(),
                        done: total,
                        total,
                        speed: 0.0,
                        asking: false,
                        queued: self.send_queue.len(),
                    });
                }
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
                if self.settings.sound {
                    sound::play();
                }
                self.last_send = None;
                "已发送".into()
            }
            "declined" => "对方拒绝了（可能是手机存储空间不足或已锁屏）".into(),
            "cancelled" | "canceled" => "已取消传输".into(),
            "failed" => {
                let reason = v["reason"].as_str().unwrap_or("").to_string();
                let low = reason.to_ascii_lowercase();
                if low.contains("cancel") || reason.contains("取消") {
                    "已取消传输".into()
                } else if self.try_auto_retry(&reason, cx) {
                    retrying = true;
                    self.notice.clone()
                } else {
                    format!("发送失败：{}", friendly_fail_reason(&reason))
                }
            }
            other => format!("发送: {other}"),
        };
        self.notice = notice;
        if state != "asking" && state != "sending" && !retrying {
            self.schedule_pump_send_queue(cx);
        }
    }

    fn on_worker_send_file(&mut self, v: &Value) {
        // 单个文件完成后从待重试列表移除，后续失败只续传剩余文件
        let path = v["path"].as_str().unwrap_or("");
        if !path.is_empty()
            && let Some((_, _, files)) = self.last_send.as_mut()
            && let Some(index) = files.iter().position(|f| f == path)
        {
            files.remove(index);
        }
    }

    fn on_worker_update_event(&mut self, event: &str, v: &Value, cx: &mut Context<Self>) {
        match event {
            "update_result" => {
                // 检查更新结果只在关于页版本卡里展示
                let msg = v["msg"].as_str().unwrap_or_default().to_string();
                if !msg.is_empty() {
                    self.about_update_msg = msg;
                }
            }
            "update" => {
                let manual = v["manual"].as_bool().unwrap_or(false);
                if (self.settings.auto_update || manual)
                    && let Some(info) = update_info_from_event(v) {
                        self.update_info = Some(info.clone());
                        self.update_dismissed = false;
                        self.upd = UpdateUi::default();
                        tray::set_update_available(Some(&info.tag));
                    }
            }
            "update_progress" => {
                self.upd.stage = 1;
                self.upd.percent = v["percent"].as_u64().unwrap_or(0).min(100) as u8;
                self.upd.done = v["done"].as_u64().unwrap_or(0);
                self.upd.total = v["total"].as_u64().unwrap_or(0);
            }
            "update_downloaded" => {
                let path = v["path"].as_str().unwrap_or_default();
                if path.is_empty() {
                    self.upd = UpdateUi::default();
                    self.upd.msg = "安装包路径异常，请重试".into();
                } else {
                    self.upd.stage = 2;
                    self.upd.percent = 100;
                    self.upd.setup = Some(PathBuf::from(path));
                    self.upd.cancel = None;
                    self.upd.msg = "安装包已下载并校验通过，正在安装…".into();
                    self.install_downloaded(cx);
                }
            }
            "update_failed" => {
                let msg = v["msg"].as_str().unwrap_or("更新失败").to_string();
                let keep = self.upd.setup.is_some();
                self.upd.stage = if keep { 2 } else { 0 };
                self.upd.cancel = None;
                self.upd.msg = msg;
            }
            "update_canceled" => {
                self.upd = UpdateUi::default();
                self.upd.msg = "已取消更新".into();
                self.about_update_msg = "已取消更新".into();
            }
            "update_installing" => {
                self.upd.stage = 3;
                self.upd.msg = "正在安装新版本，程序即将退出…".into();
                cx.notify();
                // 安装器已在跑：退出自身，稍后由安装器按 --launch 拉起新版本
                cx.spawn(async move |_weak, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(600))
                        .await;
                    crate::tray::quit();
                })
                .detach();
            }
            _ => {}
        }
    }

    fn on_worker_status_event(&mut self, tag: u8, v: &Value, cx: &mut Context<Self>) {
        match v["event"].as_str().unwrap_or("") {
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
                                "端口 5684 被占用（可能有其他华为分享程序在运行）· 端口释放后会自动重试".into()
                            } else {
                                format!("启动失败 · {shown}")
                            };
                        } else {
                            self.hw_status = "运行中（UDP 5684）".into();
                        }
                    } else if tag == TAG_OP {
                        if is_err {
                            self.op_status = format!("启动失败 · {shown}");
                        } else {
                            self.op_status = "运行中".into();
                        }
                    } else if tag == TAG_QS {
                        self.qs_status = "运行中".into();
                    } else if is_err {
                        self.mi_status = format!("启动失败 · {shown}");
                    } else {
                        self.mi_status = "运行中（mDNS Lyra）".into();
                    }
                }
            }
            "mi_login_qr" => {
                if v["gen"].as_u64() == Some(xiaomi_login::current_gen()) {
                    let path = v["path"].as_str().unwrap_or_default().to_string();
                    self.mi_error.clear();
                    self.mi_status = "等待手机扫码登录…".into();
                    if let Ok(bytes) = std::fs::read(&path) {
                        self.mi_qr = Some(std::sync::Arc::new(Image::from_bytes(
                            ImageFormat::Png,
                            bytes,
                        )));
                    }
                }
            }
            "mi_login_ok" => {
                if v["gen"].as_u64() == Some(xiaomi_login::current_gen()) {
                    let uid = v["uid"].as_str().unwrap_or_default().to_string();
                    self.mi_logging_in = false;
                    self.mi_qr = None;
                    self.mi_error.clear();
                    self.mi_status = "已登录".into();
                    self.notice = format!("小米账号登录成功（{uid}）");
                    if !self.settings.xiaomi {
                        self.settings.xiaomi = true;
                        save_settings(&self.settings);
                    }
                    self.start_xiaomi(cx);
                }
            }
            "mi_login_err"
                if v["gen"].as_u64() == Some(xiaomi_login::current_gen()) => {
                    let msg = v["msg"].as_str().unwrap_or("未知错误").to_string();
                    self.mi_logging_in = false;
                    self.mi_qr = None;
                    self.mi_error = msg.clone();
                    self.mi_status = "未登录".into();
                    self.notice = format!("小米登录失败：{msg}");
                }
            _ => {}
        }
    }

    /// 检查各协议 worker 子进程是否退出，并按 5 秒节流自动重启。
    pub(crate) fn pump_worker_health(&mut self, cx: &mut Context<Self>) {
        let mut dead = false;
        if let Some(c) = self.hw_child.as_mut()
            && let Ok(Some(st)) = c.try_wait() {
                self.hw_child = None;
                self.hw_in = None;
                if self.settings.huawei && !self.hw_status.contains("端口 5684") && !self.hw_status.starts_with("启动失败") {
                    self.hw_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        if let Some(c) = self.mi_child.as_mut()
            && let Ok(Some(st)) = c.try_wait() {
                self.mi_child = None;
                self.mi_in = None;
                if self.settings.xiaomi && !self.mi_status.starts_with("启动失败") {
                    self.mi_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        if let Some(c) = self.op_child.as_mut()
            && let Ok(Some(st)) = c.try_wait() {
                self.op_child = None;
                self.op_in = None;
                if self.settings.oppo && !self.op_status.starts_with("启动失败") {
                    self.op_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        if let Some(c) = self.qs_child.as_mut()
            && let Ok(Some(st)) = c.try_wait() {
                self.qs_child = None;
                self.qs_in = None;
                if self.settings.quickshare && !self.qs_status.starts_with("启动失败") {
                    self.qs_status = format!("已退出 ({st})");
                }
                dead = true;
            }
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
            && !self.mi_logging_in
            && xiaomi_login::signed_in()
            && self.mi_child.is_none()
            && self.mi_in.is_none()
            && retry_due(self.mi_last_try)
        {
            self.start_xiaomi(cx);
            dead = true;
        }
        if self.settings.oppo
            && self.op_child.is_none()
            && self.op_in.is_none()
            && retry_due(self.op_last_try)
        {
            self.start_oppo(cx);
            dead = true;
        }
        if self.settings.quickshare
            && self.qs_child.is_none()
            && self.qs_in.is_none()
            && retry_due(self.qs_last_try)
        {
            self.start_quickshare(cx);
            dead = true;
        }
        if dead {
            cx.notify();
        }
    }

    /// 反馈轮询、托盘跳转与传输期间防休眠。
    pub(crate) fn pump_post_actions(&mut self, cx: &mut Context<Self>) {
        self.poll_feedback_if_due();
        #[cfg(windows)]
        if let Some(id) = tray::take_pending_feedback_open() {
            self.open_feedback_by_id(id, cx);
        }
        let want_awake = self.send_active || self.incoming.is_some();
        if self.keep_awake != want_awake {
            self.keep_awake = want_awake;
            set_keep_awake(want_awake);
        }
    }
}
