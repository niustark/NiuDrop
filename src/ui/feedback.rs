// SPDX-License-Identifier: Apache-2.0
use crate::*;
use crate::feedback as fb;
use super::*;

impl NiuDrop {
    pub(crate) fn open_feedback_form(&mut self, cx: &mut Context<Self>) {
        self.fb_view = 1;
        self.fb_category = "other".into();
        self.fb_desc_edit.update(cx, |e, _| e.reset(String::new()));
        self.fb_contact_edit.update(cx, |e, _| e.reset(String::new()));
        self.fb_diag_on = true;
        self.fb_preview_open = false;
        self.fb_preview_ctx = None;
        self.fb_msg.clear();
        self.fb_busy = false;
        self.fb_images.clear();
        cx.notify();
    }

    pub(crate) fn open_feedback_list(&mut self, cx: &mut Context<Self>) {
        self.fb_view = 2;
        self.fb_selected = None;
        self.fb_msg.clear();
        self.fb_store = fb::load_store();
        self.spawn_feedback_sync();
        cx.notify();
    }

    fn spawn_feedback_sync(&self) {
        let items: Vec<(String, String, i64)> = self
            .fb_store
            .items
            .iter()
            .filter_map(|r| r.id.map(|id| (r.request_id.clone(), r.reply_key.clone(), id)))
            .collect();
        fb::spawn_sync(self.tx.clone(), items, false);
    }

    /// 后台每 30 秒检查一次「已提交且未处理完成」的反馈状态与回复；
    /// 没有待跟进的反馈时不发任何请求。启动后首次检查会补上关闭期间错过的“处理完成”和新回复。
    pub(crate) fn poll_feedback_if_due(&mut self) {
        if self.fb_poll_pending {
            return;
        }
        let has_pending = self
            .fb_store
            .items
            .iter()
            .any(|r| r.id.is_some() && r.status != "resolved");
        if !has_pending {
            self.fb_poll_last = None;
            return;
        }
        if self
            .fb_poll_last
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30))
        {
            return;
        }
        let items: Vec<(String, String, i64)> = self
            .fb_store
            .items
            .iter()
            .filter(|r| r.status != "resolved")
            .filter_map(|r| r.id.map(|id| (r.request_id.clone(), r.reply_key.clone(), id)))
            .collect();
        if items.is_empty() {
            self.fb_poll_last = None;
            return;
        }
        self.fb_poll_last = Some(std::time::Instant::now());
        self.fb_poll_pending = true;
        fb::spawn_sync(self.tx.clone(), items, true);
    }

    /// 反馈详情已打开并展示出管理员回复时，向服务端上报这些回复已读
    pub(crate) fn report_feedback_read(&mut self) {
        if self.fb_view != 3 {
            return;
        }
        let Some(req) = self.fb_selected.as_ref() else {
            return;
        };
        let Some(rec) = self.fb_store.items.iter().find(|r| &r.request_id == req) else {
            return;
        };
        let Some(id) = rec.id else {
            return;
        };
        let Some(last_reply_id) = rec
            .replies
            .iter()
            .filter(|r| r.author == "admin")
            .map(|r| r.id)
            .max()
        else {
            return;
        };
        if self.fb_read_sent.get(&id).copied().unwrap_or(0) >= last_reply_id {
            return;
        }
        self.fb_read_sent.insert(id, last_reply_id);
        fb::spawn_mark_read(
            self.tx.clone(),
            rec.request_id.clone(),
            rec.reply_key.clone(),
            id,
            last_reply_id,
        );
    }

    pub(crate) fn on_fb_read_result(&mut self, v: &Value) {
        if !v["ok"].as_bool().unwrap_or(false)
            && let (Some(id), Some(last)) = (v["id"].as_i64(), v["last_reply_id"].as_i64())
                && self.fb_read_sent.get(&id).copied() == Some(last) {
                    self.fb_read_sent.remove(&id);
                }
    }

    /// 点击“反馈处理完成”通知后，打开对应反馈详情。
    pub(crate) fn open_feedback_by_id(&mut self, id: i64, cx: &mut Context<Self>) {
        self.fb_store = fb::load_store();
        let Some(req) = self
            .fb_store
            .items
            .iter()
            .find(|r| r.id == Some(id))
            .map(|r| r.request_id.clone())
        else {
            return;
        };
        self.fb_view = 3;
        self.fb_selected = Some(req);
        self.fb_msg.clear();
        self.fb_busy = false;
        self.fb_reply_edit.update(cx, |e, _| e.reset(String::new()));
        self.report_feedback_read();
        cx.notify();
    }

    fn retry_feedback(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let Some(rec) = self.fb_store.items.iter_mut().find(|r| r.request_id == request_id) else {
            return;
        };
        rec.error.clear();
        rec.status = "sending".into();
        let req_id = rec.request_id.clone();
        let key = rec.reply_key.clone();
        let cat = rec.category.clone();
        let desc = rec.description.clone();
        let contact = rec.contact.clone();
        let images = rec.images.clone();
        fb::save_store(&self.fb_store);
        self.fb_busy = true;
        self.fb_msg = "正在重新提交…".into();
        fb::spawn_submit(
            self.tx.clone(),
            fb::SubmitRequest {
                request_id: req_id,
                reply_key: key,
                category: cat,
                description: desc,
                contact,
                images,
                include_diag: true,
            },
        );
        cx.notify();
    }

    fn pick_feedback_images(&mut self, cx: &mut Context<Self>) {
        if self.fb_busy {
            return;
        }
        let remain = 3usize.saturating_sub(self.fb_images.len());
        if remain == 0 {
            self.fb_msg = "最多添加 3 张截图".into();
            cx.notify();
            return;
        }
        tray::set_dialog_open(true);
        fb::spawn_pick_images(self.tx.clone(), tray::main_hwnd(), remain);
    }

    pub(crate) fn on_fb_images_picked(&mut self, v: &Value, cx: &mut Context<Self>) {
        if v["cancel"].as_bool().unwrap_or(false) {
            cx.notify();
            return;
        }
        if let Some(arr) = v["images"].as_array() {
            for item in arr {
                if let Ok(im) = serde_json::from_value::<fb::FeedbackImage>(item.clone())
                    && self.fb_images.len() < 3 {
                        self.fb_images.push(im);
                    }
            }
        }
        let mut errors: Vec<String> = v["errors"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if v["truncated"].as_bool().unwrap_or(false) {
            errors.push("最多添加 3 张截图，已保留前面的图片".into());
        }
        if errors.is_empty() {
            self.fb_msg.clear();
        } else {
            self.fb_msg = errors.join("；");
        }
        cx.notify();
    }

    pub(crate) fn on_fb_submitted(&mut self, v: &Value, cx: &mut Context<Self>) {
        let req = v["request_id"].as_str().unwrap_or_default();
        let ok = v["ok"].as_bool().unwrap_or(false);
        let msg = v["msg"].as_str().unwrap_or("").to_string();
        if let Some(rec) = self.fb_store.items.iter_mut().find(|r| r.request_id == req) {
            if ok {
                rec.id = v["id"].as_i64();
                rec.status = v["status"].as_str().unwrap_or("open").to_string();
                rec.viewed_at = v["viewed_at"].as_i64().unwrap_or(0);
                rec.processing_at = v["processing_at"].as_i64().unwrap_or(0);
                rec.resolved_at = v["resolved_at"].as_i64().unwrap_or(0);
                rec.error.clear();
                rec.images.clear();
            } else {
                rec.status = "failed".into();
                rec.error = msg.clone();
            }
        }
        fb::save_store(&self.fb_store);
        self.fb_busy = false;
        if ok {
            // 提交成功后从当前时刻起按 2 分钟周期检查处理进度
            self.fb_poll_last = Some(std::time::Instant::now());
            self.fb_msg = "已提交，感谢反馈".into();
        } else {
            self.fb_msg = format!("提交失败：{msg}（已保存，可在“我的反馈”重试）");
        }
        cx.notify();
    }

    pub(crate) fn on_fb_synced(&mut self, v: &Value, cx: &mut Context<Self>) {
        let poll = v["poll"].as_bool().unwrap_or(false);
        if poll {
            self.fb_poll_pending = false;
        }
        let Some(results) = v["results"].as_array() else {
            return;
        };
        let mut removed: Vec<String> = Vec::new();
        let mut newly_resolved: Vec<i64> = Vec::new();
        let mut newly_replied: Vec<(i64, String)> = Vec::new();
        for r in results {
            let req = r["request_id"].as_str().unwrap_or_default();
            if r["deleted"].as_bool().unwrap_or(false) {
                removed.push(req.to_string());
                continue;
            }
            let Some(rec) = self.fb_store.items.iter_mut().find(|x| x.request_id == req) else {
                continue;
            };
            if r["ok"].as_bool().unwrap_or(false) {
                let old_status = rec.status.clone();
                let new_status = r["status"].as_str().unwrap_or("open").to_string();
                let old_last_admin_reply = rec
                    .replies
                    .iter()
                    .filter(|x| x.author == "admin")
                    .map(|x| x.id)
                    .max()
                    .unwrap_or(0);
                if poll && old_status != "resolved" && new_status == "resolved"
                    && let Some(id) = rec.id {
                        newly_resolved.push(id);
                    }
                rec.status = new_status;
                rec.viewed_at = r["viewed_at"].as_i64().unwrap_or(0);
                rec.processing_at = r["processing_at"].as_i64().unwrap_or(0);
                rec.resolved_at = r["resolved_at"].as_i64().unwrap_or(0);
                rec.error.clear();
                if let Some(arr) = r["replies"].as_array() {
                    let new_replies: Vec<fb::FeedbackReply> = arr
                        .iter()
                        .map(|x| fb::FeedbackReply {
                            id: x["id"].as_i64().unwrap_or(0),
                            author: x["author"].as_str().unwrap_or("admin").to_string(),
                            body: x["body"].as_str().unwrap_or("").to_string(),
                            created_at: x["created_at"].as_i64().unwrap_or(0),
                        })
                        .collect();
                    if poll
                        && let (Some(id), Some(reply)) = (
                            rec.id,
                            new_replies
                                .iter()
                                .filter(|x| x.author == "admin" && x.id > old_last_admin_reply)
                                .max_by_key(|x| x.id),
                        ) {
                            newly_replied.push((id, reply.body.clone()));
                        }
                    rec.replies = new_replies;
                }
            }
        }
        if !removed.is_empty() {
            self.fb_store.items.retain(|x| !removed.contains(&x.request_id));
            let sel_removed = self
                .fb_selected
                .as_ref()
                .map(|s| removed.contains(s))
                .unwrap_or(false);
            if sel_removed {
                self.fb_selected = None;
                self.fb_view = 2;
                self.fb_msg = "这条反馈已被开发者删除".into();
            }
        }
        fb::save_store(&self.fb_store);
        if self.fb_view == 3 {
            self.report_feedback_read();
        }
        if self.fb_msg == "正在刷新…" {
            self.fb_msg.clear();
        }
        if !newly_resolved.is_empty() {
            #[cfg(windows)]
            {
                let count = newly_resolved.len();
                let id = newly_resolved[0];
                let body = if count == 1 {
                    format!("你的反馈 #{id} 已处理完成，点击查看详情")
                } else {
                    format!("你的 {count} 条反馈已处理完成，点击查看详情")
                };
                tray::notify_feedback_resolved(id, "NiuDrop 反馈已处理完成", &body);
            }
        }
        if !newly_replied.is_empty() {
            #[cfg(windows)]
            {
                let (id, text) = &newly_replied[0];
                let preview: String = text
                    .chars()
                    .take(60)
                    .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
                    .collect();
                let preview = preview.trim();
                let body = if preview.is_empty() {
                    "开发者回复了你的反馈，点击查看详情".to_string()
                } else {
                    format!("开发者回复：{preview}，点击查看详情")
                };
                tray::notify_feedback_reply(*id, "NiuDrop 反馈有新回复", &body);
            }
        }
        cx.notify();
    }

    pub(crate) fn on_fb_reply_result(&mut self, v: &Value, cx: &mut Context<Self>) {
        self.fb_busy = false;
        if v["ok"].as_bool().unwrap_or(false) {
            self.fb_reply_edit.update(cx, |e, _| e.reset(String::new()));
            self.fb_msg = "补充内容已发送".into();
            self.spawn_feedback_sync();
        } else if v["deleted"].as_bool().unwrap_or(false) {
            let req = v["request_id"].as_str().unwrap_or_default();
            self.fb_store.items.retain(|x| x.request_id != req);
            self.fb_selected = None;
            self.fb_view = 2;
            self.fb_msg = "这条反馈已被开发者删除".into();
            fb::save_store(&self.fb_store);
        } else {
            self.fb_msg = format!("发送失败：{}", v["msg"].as_str().unwrap_or("网络错误"));
        }
        cx.notify();
    }

    fn fb_submit_now(&mut self, cx: &mut Context<Self>) {
        if self.fb_busy {
            return;
        }
        let desc = self.fb_desc_edit.read(cx).text.trim().to_string();
        if desc.chars().count() < 5 {
            self.fb_msg = "请把问题描述写得具体一些（至少 5 个字）".into();
            cx.notify();
            return;
        }
        let contact = self.fb_contact_edit.read(cx).text.trim().to_string();
        let images = self.fb_images.clone();
        let rec = fb::new_record(&self.fb_category, &desc, &contact, images.clone());
        let req_id = rec.request_id.clone();
        let key = rec.reply_key.clone();
        let category = rec.category.clone();
        self.fb_store.items.insert(0, rec);
        fb::save_store(&self.fb_store);
        self.fb_busy = true;
        self.fb_msg = "正在提交…".into();
        fb::spawn_submit(
            self.tx.clone(),
            fb::SubmitRequest {
                request_id: req_id,
                reply_key: key,
                category,
                description: desc,
                contact,
                images,
                include_diag: self.fb_diag_on,
            },
        );
        cx.notify();
    }

    pub(crate) fn feedback_modal(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let view = self.fb_view;
        let msg = self.fb_msg.clone();
        let busy = self.fb_busy;
        let close_btn = div()
            .id("fb-close")
            .cursor_pointer()
            .w(px(32.))
            .h(px(32.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(17.))
            .text_color(rgb(MUTED))
            .hover(|d| d.bg(rgb(SURFACE_HOVER)))
            .child("×")
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.fb_busy {
                    this.fb_view = 0;
                    this.fb_selected = None;
                    this.fb_msg.clear();
                    cx.notify();
                }
            }));

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child(match view {
                        1 => "反馈问题",
                        2 => "我的反馈",
                        _ => "反馈详情",
                    }),
            )
            .child(close_btn);

        let mut card = div()
            .w(px(560.))
            .max_h(px(680.))
            .rounded(px(16.))
            .bg(rgb(WHITE))
            .px(px(22.))
            .py(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.));

        if view == 1 {
            let cat_now = self.fb_category.clone();
            let diag_now = self.fb_diag_on;
            if self.fb_preview_open {
                let stale = self
                    .fb_preview_ctx
                    .as_ref()
                    .map(|(cat, diag, _)| cat != &cat_now || *diag != diag_now)
                    .unwrap_or(true);
                if stale {
                    let ctx = fb::load_preview_context(&cat_now, diag_now);
                    self.fb_preview_ctx = Some((cat_now.clone(), diag_now, ctx));
                }
            }
            let preview_open = self.fb_preview_open;
            let preview_text = if preview_open {
                self.fb_preview_ctx
                    .as_ref()
                    .map(|(_, _, ctx)| {
                        let desc = self.fb_desc_edit.read(cx).text.clone();
                        let contact = self.fb_contact_edit.read(cx).text.clone();
                        fb::render_submit_preview(
                            fb::category_label(&cat_now),
                            &desc,
                            &contact,
                            ctx,
                            &self.fb_images,
                        )
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mut cat_row = div().flex().flex_row().items_center().gap(px(6.)).flex_wrap();
            for (idx, (val, label)) in fb::CATEGORIES.iter().enumerate() {
                let active = cat_now.as_str() == *val;
                cat_row = cat_row.child(
                    div()
                        .id(("fb-cat", idx))
                        .cursor_pointer()
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgb(if active { SUCCESS_BRIGHT } else { BORDER_SUBTLE }))
                        .bg(rgb(if active { SUCCESS_BG } else { WHITE }))
                        .flex()
                        .items_center()
                        .text_size(px(13.))
                        .text_color(rgb(if active { SUCCESS } else { TEXT_BODY }))
                        .child(*label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.fb_category = (*val).to_string();
                            cx.notify();
                        })),
                );
            }
            let diag_on = self.fb_diag_on;
            let diag_desc = if diag_on {
                fb::diagnostics_text()
            } else {
                String::new()
            };
            let selected_images = self.fb_images.clone();
            let img_count = selected_images.len();
            let mut shot_row = div().flex().flex_row().items_center().gap(px(6.)).flex_wrap();
            for (idx, im) in selected_images.iter().enumerate() {
                let mut name = if im.name.is_empty() {
                    format!("截图 {}", idx + 1)
                } else {
                    im.name.clone()
                };
                if name.chars().count() > 12 {
                    let short: String = name.chars().take(10).collect();
                    name = format!("{short}…");
                }
                shot_row = shot_row.child(
                    div()
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(SURFACE_NEUTRAL))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(div().text_size(px(12.)).text_color(rgb(TEXT_BODY)).child(name))
                        .child(
                            div()
                                .id(("fb-img-x", idx))
                                .cursor_pointer()
                                .text_size(px(14.))
                                .text_color(rgb(MUTED))
                                .child("×")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.fb_busy && idx < this.fb_images.len() {
                                        this.fb_images.remove(idx);
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            }
            if img_count < 3 {
                shot_row = shot_row.child(
                    chip_button(("fb-add-img", img_count), if img_count == 0 { "添加截图" } else { "继续添加" })
                        .on_click(cx.listener(|this, _, _, cx| this.pick_feedback_images(cx))),
                );
            }
            card = card
                .child(header)
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(rgb(MUTED))
                        .child("发现问题可以在下面描述，内容会提交到 NiuDrop 反馈服务，只有开发者能看到。"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(div().text_size(px(13.5)).text_color(rgb(TEXT_BODY)).child("分类"))
                        .child(cat_row),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                            .text_size(px(13.5))
                            .text_color(rgb(TEXT_BODY))
                            .child("问题描述"),
                        )
                        .child(div().w_full().child(self.fb_desc_edit.clone()))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child("例如：哪台手机、做了什么操作、出现了什么提示或现象"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .flex_grow(1.)
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .text_color(rgb(TEXT_BODY))
                                        .child("截图（可选，最多 3 张）"),
                                )
                                .child(shot_row),
                        )
                        .child(
                            div()
                                .w(px(230.))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .text_color(rgb(TEXT_BODY))
                                        .child("联系方式（可选）"),
                                )
                                .child(
                                    div()
                                        .h(px(34.))
                                        .w_full()
                                        .child(self.fb_contact_edit.clone()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("fb-diag-switch")
                                .cursor_pointer()
                                .child(toggle_switch(diag_on))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fb_diag_on = !this.fb_diag_on;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex_grow(1.)
                                .text_size(px(12.5))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child("附带运行环境诊断（版本号、系统版本；不含设备名和 IP）"),
                        ),
                );
            if diag_on && !diag_desc.is_empty() {
                card = card.child(
                    div()
                        .w_full()
                        .rounded(px(8.))
                        .bg(rgb(SURFACE_SOFT))
                        .px(px(12.))
                        .py(px(7.))
                        .text_size(px(11.5))
                        .text_color(rgb(MUTED))
                        .child(diag_desc.replace('\n', " · ")),
                );
            }
            let preview_header = div()
                .id("fb-preview-toggle")
                .cursor_pointer()
                .w_full()
                .h(px(36.))
                .px(px(12.))
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(if preview_open { 0xcfe6da } else { 0xe3e3e8 }))
                .bg(rgb(if preview_open { 0xf0f8f4 } else { SURFACE_SOFT }))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(nav_svg(SVG_EYE, 17., TEXT_SECONDARY))
                .child(
                    div()
                        .flex_grow(1.)
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_BODY))
                        .child("查看要发送的内容"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(if preview_open { "收起" } else { "展开" }),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.fb_preview_open = !this.fb_preview_open;
                    if !this.fb_preview_open {
                        this.fb_preview_ctx = None;
                    }
                    cx.notify();
                }));
            if preview_open {
                card = card.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(preview_header)
                        .child(
                            div()
                                .id("fb-preview-body")
                                .w_full()
                                .max_h(px(150.))
                                .overflow_y_scroll()
                                .rounded(px(9.))
                                .border_1()
                                .border_color(rgb(0xe7e7ec))
                                .bg(rgb(SURFACE_SOFT))
                                .px(px(12.))
                                .py(px(9.))
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(11.5))
                                        .line_height(px(18.))
                                        .text_color(rgb(TEXT_SOFT))
                                        .whitespace_normal()
                                        .child(preview_text),
                                ),
                        ),
                );
            } else {
                card = card.child(preview_header);
            }
            if !msg.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(SUCCESS))
                        .child(msg),
                );
            }
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .child(
                        div()
                            .id("fb-open-list")
                            .cursor_pointer()
                            .text_size(px(13.))
                            .text_color(rgb(LINK))
                            .child("查看我的反馈")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_feedback_list(cx);
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                button_sized(("fb-cancel", 0), "取消", ButtonKind::Secondary, 36., 14., 13.5)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.fb_busy {
                                            this.fb_view = 0;
                                            this.fb_msg.clear();
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                button_sized(
                                    ("fb-submit", 0),
                                    if busy { "提交中…" } else { "提交反馈" },
                                    ButtonKind::Secondary,
                                    36.,
                                    18.,
                                    13.5,
                                )
                                .when(busy, |s| s.text_color(rgb(MUTED)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.fb_busy {
                                        this.fb_submit_now(cx);
                                    }
                                })),
                            ),
                    ),
            );
        } else if view == 2 {
            let items = self.fb_store.items.clone();
            card = card.child(header);
            if !msg.is_empty() {
                card = card.child(div().text_size(px(12.)).text_color(rgb(SUCCESS)).child(msg));
            }
            if items.is_empty() {
                card = card.child(
                    div()
                        .w_full()
                        .py(px(30.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child("还没有提交过反馈"))
                        .child(
                            chip_button(("fb-new", 1), "反馈问题").on_click(cx.listener(
                                |this, _, _, cx| this.open_feedback_form(cx),
                            )),
                        ),
                );
            } else {
                let mut list = div()
                    .id("fb-list-scroll")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .overflow_y_scroll();
                for rec in items {
                    let pending = rec.id.is_none();
                    let label = fb::category_label(&rec.category);
                    let status = if pending {
                        if rec.status == "sending" { "发送中" } else { "待重试" }
                    } else {
                        fb::status_label(&rec.status)
                    };
                    let done_status = matches!(rec.status.as_str(), "processing" | "resolved");
                    let last_reply = rec
                        .replies
                        .iter()
                        .rev()
                        .find(|r| r.author == "admin")
                        .map(|r| r.body.clone());
                    let desc = rec.description.clone();
                    let req = rec.request_id.clone();
                    let mut row = div()
                        .id(("fb-item", rec.created_at.unsigned_abs() as usize))
                        .w_full()
                        .rounded(px(11.))
                        .border_1()
                        .border_color(rgb(0xe5e5ea))
                        .px(px(14.))
                        .py(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(FG))
                                        .child(match rec.id {
                                            Some(id) => format!("{label} · #{id}"),
                                            None => format!("{label} · 未发送"),
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(if done_status { SUCCESS } else { MUTED }))
                                        .child(status),
                                )
                                .child(div().flex_grow(1.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(LINK))
                                        .child("查看详情 ›"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(TEXT_SECONDARY))
                                .overflow_hidden()
                                .truncate()
                                .child(desc),
                        );
                    if pending {
                        row = row.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(DANGER))
                                        .child(if rec.error.is_empty() {
                                            "等待发送".to_string()
                                        } else {
                                            format!("发送失败：{}", rec.error)
                                        }),
                                )
                                .child(div().flex_grow(1.))
                                .child(
                                    chip_button(("fb-retry", rec.created_at.unsigned_abs() as usize), "重试")
                                        .on_click(cx.listener({
                                            let req = req.clone();
                                            move |this, _, _, cx| {
                                                this.retry_feedback(&req, cx);
                                            }
                                        })),
                                ),
                        );
                    } else {
                        let req_click = req.clone();
                        row = row.on_click(cx.listener(move |this, _, _, cx| {
                            this.fb_selected = Some(req_click.clone());
                            this.fb_view = 3;
                            this.fb_msg.clear();
                            this.fb_busy = false;
                            this.fb_reply_edit.update(cx, |e, _| e.reset(String::new()));
                            this.spawn_feedback_sync();
                            this.report_feedback_read();
                            cx.notify();
                        }));
                        if let Some(r) = last_reply {
                            row = row.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(SUCCESS))
                                    .overflow_hidden()
                                    .truncate()
                                    .child(format!("开发者回复：{r}")),
                            );
                        }
                    }
                    list = list.child(row);
                }
                card = card.child(list);
            }
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .child(
                        chip_button(("fb-refresh", 2), "刷新").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.spawn_feedback_sync();
                                this.fb_msg = "正在刷新…".into();
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        chip_button(("fb-list-new", 3), "反馈问题").on_click(cx.listener(
                            |this, _, _, cx| this.open_feedback_form(cx),
                        )),
                    ),
            );
        } else {
            // 详情
            let rec = self
                .fb_selected
                .as_ref()
                .and_then(|req| self.fb_store.items.iter().find(|r| &r.request_id == req))
                .cloned();
            card = card.child(header);
            if let Some(rec) = rec {
                let label = fb::category_label(&rec.category);
                let status = if rec.id.is_none() {
                    "未发送"
                } else {
                    fb::status_label(&rec.status)
                };
                let title = match rec.id {
                    Some(id) => format!("{label} · 反馈 #{id}"),
                    None => format!("{label} · 未发送"),
                };
                let timeline = feedback_timeline_element(&rec);
                card = card
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(title))
                            .child(div().text_size(px(12.5)).text_color(rgb(MUTED)).child(status)),
                    )
                    .child(timeline)
                    .child(
                        div()
                            .w_full()
                            .rounded(px(10.))
                            .bg(rgb(SURFACE_SOFT))
                            .px(px(14.))
                            .py(px(12.))
                            .text_size(px(13.5))
                            .text_color(rgb(FG))
                            .child(rec.description.clone()),
                    );
                if rec.image_count > 0 {
                    card = card.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child(format!("已附 {} 张截图", rec.image_count)),
                    );
                }
                let mut replies_box = div()
                    .id("fb-replies")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .overflow_y_scroll()
                    .max_h(px(240.));
                if rec.replies.is_empty() {
                    replies_box = replies_box.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child("还没有回复。开发者回复后会显示在这里。"),
                    );
                }
                for rp in &rec.replies {
                    let admin = rp.author == "admin";
                    replies_box = replies_box.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(if admin { SUCCESS } else { MUTED }))
                                    .child(if admin { "NiuDrop 开发者" } else { "我" }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .rounded(px(8.))
                                    .bg(rgb(if admin { SUCCESS_BG } else { SURFACE_NEUTRAL }))
                                    .px(px(12.))
                                    .py(px(8.))
                                    .text_size(px(13.))
                                    .text_color(rgb(FG))
                                    .child(rp.body.clone()),
                            ),
                    );
                }
                card = card.child(replies_box);
                if !msg.is_empty() {
                    card = card.child(div().text_size(px(12.)).text_color(rgb(SUCCESS)).child(msg));
                }
                if let Some(id) = rec.id {
                    let req = rec.request_id.clone();
                    let key = rec.reply_key.clone();
                    card = card.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .w_full()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .h(px(34.))
                                    .child(self.fb_reply_edit.clone()),
                            )
                            .child(
                                chip_button(("fb-send-reply", 4), if busy { "发送中…" } else { "发送补充" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.fb_busy {
                                            return;
                                        }
                                        let text = this.fb_reply_edit.read(cx).text.trim().to_string();
                                        if text.is_empty() {
                                            this.fb_msg = "请先输入补充内容".into();
                                            cx.notify();
                                            return;
                                        }
                                        this.fb_busy = true;
                                        this.fb_msg = "正在发送…".into();
                                        fb::spawn_user_reply(
                                            this.tx.clone(),
                                            req.clone(),
                                            key.clone(),
                                            id,
                                            text,
                                        );
                                        cx.notify();
                                    })),
                            ),
                    );
                } else {
                    let req = rec.request_id.clone();
                    card = card.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .text_size(px(11.5))
                                    .text_color(rgb(DANGER))
                                    .child(if rec.error.is_empty() {
                                        "这条反馈还没有发送成功".to_string()
                                    } else {
                                        format!("发送失败：{}", rec.error)
                                    }),
                            )
                            .child(
                                chip_button(("fb-detail-retry", 5), "重试发送").on_click(cx.listener(
                                    move |this, _, _, cx| this.retry_feedback(&req, cx),
                                )),
                            ),
                    );
                }
            } else {
                card = card.child(div().text_size(px(12.)).text_color(rgb(MUTED)).child("记录不存在"));
            }
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .child(
                        chip_button(("fb-back", 6), "‹ 返回列表").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.fb_view = 2;
                                this.fb_selected = None;
                                this.fb_msg.clear();
                                cx.notify();
                            },
                        )),
                    ),
            );
        }

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(modal_overlay())
            .child(card)
            .into_any_element()
    }
}

/// 反馈状态时间轴：反馈已提交 → 开发者已查看 → 正在处理 → 处理完成
fn feedback_timeline_element(rec: &fb::FeedbackLocal) -> gpui::AnyElement {
    let submitted = rec.id.is_some();
    let steps: [(&str, i64, bool); 4] = [
        ("反馈已提交", rec.created_at, submitted),
        ("开发者已查看", rec.viewed_at, rec.viewed_at > 0),
        ("正在处理", rec.processing_at, rec.processing_at > 0),
        ("处理完成", rec.resolved_at, rec.resolved_at > 0),
    ];
    let mut row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .rounded(px(10.))
        .bg(rgb(SURFACE_SOFT))
        .px(px(6.))
        .py(px(8.));
    for i in 0..4 {
        let (label, at, done) = steps[i];
        let next_done = i < 3 && steps[i + 1].2;
        let left_color = if i == 0 {
            SURFACE_SOFT
        } else if done {
            SUCCESS_BRIGHT
        } else {
            0xe1e1e6
        };
        let right_color = if i == 3 {
            SURFACE_SOFT
        } else if next_done {
            SUCCESS_BRIGHT
        } else {
            0xe1e1e6
        };
        let dot_color = if done { SUCCESS_BRIGHT } else { 0xd9d9d9 };
        let time = if done {
            fb::fmt_short_ts(at)
        } else {
            "—".to_string()
        };
        let col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(px(12.))
                    .child(div().flex_grow(1.).h(px(2.)).bg(rgb(left_color)))
                    .child(
                        div()
                            .w(px(10.))
                            .h(px(10.))
                            .rounded_full()
                            .bg(rgb(dot_color))
                            .flex_none(),
                    )
                    .child(div().flex_grow(1.).h(px(2.)).bg(rgb(right_color))),
            )
            .child(
                div().w_full().flex().justify_center().child(
                    div()
                        .text_size(px(10.))
                        .whitespace_nowrap()
                        .text_color(rgb(if done { TEXT_BODY } else { 0x9a9aa2 }))
                        .child(label),
                ),
            )
            .child(
                div().w_full().flex().justify_center().child(
                    div()
                        .text_size(px(9.))
                        .whitespace_nowrap()
                        .text_color(rgb(0x9a9aa2))
                        .child(time),
                ),
            );
        row = row.child(col);
    }
    row.into_any_element()
}