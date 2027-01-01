// SPDX-License-Identifier: Apache-2.0
use crate::*;
use super::*;

const CLOSE_ACTIONS: [(&str, &str); 3] = [
    ("ask", "每次询问"),
    ("minimize", "最小化到托盘"),
    ("exit", "直接退出"),
];

impl NiuDrop {
    pub(crate) fn general_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_choice = self.settings.device_icon.clone();
        let drag_float = self.settings.drag_float;
        let float_style = self.settings.float_style.clone();
        let float_sound = self.settings.float_sound;
        let edge_now = self.settings.dock_edge.clone();
        let defaults = self.settings.default_devices.clone();
        let folder_display = self.folder_edit.read(cx).text.clone();
                let start_with_windows = self.settings.start_with_windows;
        let start_hidden = self.settings.start_hidden;
        let close_action = self.settings.close_action.clone();

        // 可添加的默认发送设备：已发现且尚未加入默认列表的
        let available: Vec<(String, String)> = self
            .peers
            .iter()
            .filter(|p| !defaults.contains(&p.id))
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let avail_ids: Vec<String> = available.iter().map(|(id, _)| id.clone()).collect();
        let selected_id = self
            .selected_default
            .clone()
            .filter(|id| avail_ids.contains(id))
            .or_else(|| avail_ids.first().cloned());
        let selected_label = selected_id
            .as_ref()
            .and_then(|id| available.iter().find(|(pid, _)| pid == id))
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "附近暂无可选设备".to_string());
        let selected_for_add = selected_id.clone();

        let show_saved = self
            .saved_at
            .map(|t| t.elapsed() < Duration::from_secs(3))
            .unwrap_or(false);
        let mut col = div()
            .id("general-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("常规"),
            );

        // 启动选项：启动后隐藏窗口在左，开机启动在右，放在常规页最上边
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(13.))
                                .text_color(rgb(FG))
                                .child("启动后隐藏窗口"),
                        )
                        .child(
                            div()
                                .id("sw-start-hidden")
                                .cursor_pointer()
                                .child(toggle_switch(start_hidden))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.start_hidden = !this.settings.start_hidden;
                                    save_settings(&this.settings);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .w(px(14.))
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(if start_hidden { "开" } else { "关" }),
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
                                .flex_none()
                                .text_size(px(13.))
                                .text_color(rgb(FG))
                                .child("开机启动"),
                        )
                        .child(
                            div()
                                .id("sw-autostart")
                                .cursor_pointer()
                                .child(toggle_switch(start_with_windows))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.settings.start_with_windows;
                                    match set_autostart(next) {
                                        Ok(()) => {
                                            this.settings.start_with_windows = next;
                                            save_settings(&this.settings);
                                        }
                                        Err(e) => {
                                            this.notice = format!("开机启动设置失败: {e}");
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .w(px(14.))
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(if start_with_windows { "开" } else { "关" }),
                        ),
                ),
        );

        // 关闭窗口动作：三档分段选择
        let mut close_seg = div()
            .flex()
            .flex_row()
            .flex_none()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(WHITE))
            .p(px(2.));
        for (idx, (val, label)) in CLOSE_ACTIONS.iter().enumerate() {
            let val = *val;
            let active = close_action == val;
            close_seg = close_seg.child(
                segment(("close-action-opt", idx), label, active, None).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.settings.close_action = val.to_string();
                        save_settings(&this.settings);
                        #[cfg(windows)]
                        tray::set_close_action(val);
                        cx.notify();
                    },
                )),
            );
        }
        let close_card = div()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(FG))
                            .child("关闭窗口动作"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("点击窗口右上角 × 按钮时的操作"),
                    ),
            )
            .child(close_seg);
        col = col.child(close_card);

        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(TEXT_BODY))
                                .child("本机名称（显示在对方列表里）"),
                        )
                        .when(show_saved, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(rgb(SUCCESS))
                                    .child("已保存"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .min_w_0()
                                .h(px(34.))
                                .child(self.name_edit.clone()),
                        )
                        .child(
                            button_sized(("save-settings", 0), "保存", ButtonKind::Secondary, 34., 14., 12.5)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let name = this.name_edit.read(cx).text.trim().to_string();
                                    let folder = this.folder_edit.read(cx).text.trim().to_string();
                                    if !name.is_empty() {
                                        this.settings.device_name = name;
                                    }
                                    if !folder.is_empty() {
                                        this.settings.folder = folder;
                                    }
                                    save_settings(&this.settings);
                                    this.stop_huawei();
                                    this.stop_xiaomi();
                                    this.stop_oppo();
                                    this.stop_quickshare();
                                    this.apply_transfer_switches(cx);
                                    this.saved_at = Some(std::time::Instant::now());
                                    this.notice = "设置已保存".into();
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child("澎湃OS 小米互传分享面板固定显示“我的笔记本”；自定义名称对华为分享、OPPO 互传、Quick Share 生效。"),
                )
                .child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(rgb(SURFACE_HOVER)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_grow(1.)
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(FG))
                                        .child("接收文件夹"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(MUTED))
                                        .overflow_hidden()
                                        .truncate()
                                        .child(folder_display),
                                ),
                        )
                        .child(
                            chip_button(("openfolder", 1), "打开文件夹").on_click(cx.listener(
                                |this, _, _, _| {
                                    let _ = std::fs::create_dir_all(&this.settings.folder);
                                    let _ = Command::new("explorer.exe")
                                        .arg(&this.settings.folder)
                                        .spawn();
                                },
                            )),
                        )
                        .child(
                            chip_button(("browsefolder", 2), "更改...")
                                .hover(|s| s.bg(rgb(SURFACE_HOVER)))
                                .active(|s| s.bg(rgb(0xe2e2e6)))
                                .on_click(cx.listener(|this, _, _, _cx| {
                                    #[cfg(windows)]
                                    {
                                        tray::set_dialog_open(true);
                                        pick_folder_async(tray::main_hwnd(), this.tx.clone());
                                    }
                                })),
                        ),
                )
        );

        // 本机图标：自动 / 台式机 / 笔记本
        let mut seg = div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(WHITE))
            .p(px(2.));
        for (i, (key, label, ic)) in [
            ("auto", "自动", None),
            ("desktop", "台式机", Some(("desktop", TEXT_MUTED))),
            ("laptop", "笔记本", Some(("laptop", TEXT_MUTED))),
        ]
        .into_iter()
        .enumerate()
        {
            let active = icon_choice == key;
            seg = seg.child(segment(("ci", i), label, active, ic).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.settings.device_icon = key.to_string();
                    save_settings(&this.settings);
                    cx.notify();
                },
            )));
        }
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child("本机图标"),
                )
                .child(div().flex_grow(1.).h(px(1.)))
                .child(seg),
        );

        // 拖动文件时显示悬浮窗 + 默认停靠位置
        let mut float_col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(FG))
                                    .child("拖动文件时显示悬浮窗"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("把文件拖到屏幕边缘，松手即可发给附近设备或默认设备。"),
                            ),
                    )
                    .child(
                        div()
                            .id("tg-float")
                            .cursor_pointer()
                            .child(toggle_switch(drag_float))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.drag_float = !this.settings.drag_float;
                                save_settings(&this.settings);
                                cx.notify();
                            })),
                    ),
            );
        if drag_float {
            // 悬浮窗样式：传送门 / 长条悬浮窗
            let mut style_seg = div()
                .flex()
                .flex_none()
                .flex_row()
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .bg(rgb(0xfafafb))
                .p(px(2.));
            for (i, (val, label)) in [("portal", "传送门"), ("bar", "长条悬浮窗")]
                .into_iter()
                .enumerate()
            {
                let active = float_style == val;
                style_seg = style_seg.child(segment(("fs", i), label, active, None).on_click(
                    cx.listener(move |this, _, _window, cx| {
                        if this.settings.float_style != val {
                            this.settings.float_style = val.to_string();
                            save_settings(&this.settings);
                            this.float_preview_at = Some(std::time::Instant::now());
                            cx.notify();
                        }
                    }),
                ));
            }
            float_col = float_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(TEXT_BODY))
                                    .child("悬浮窗样式"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("传送门：圆形进度光环，传输时外圈喷火花、内圈涡轮随进度开合。"),
                            ),
                    )
                    .child(style_seg),
            );
            // 传送门传输音效开关
            let sfx_on = float_sound;
            float_col = float_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(TEXT_BODY))
                                    .child("传送门传输音效"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("使用传送门悬浮窗时，传输过程中循环播放火花音效，传输完成后停止。"),
                            ),
                    )
                    .child(
                        div()
                            .id("sw-float-sound")
                            .cursor_pointer()
                            .child(toggle_switch(sfx_on))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.float_sound = !this.settings.float_sound;
                                save_settings(&this.settings);
                                if !this.settings.float_sound {
                                    crate::sound::set_spark_loop(false);
                                }
                                cx.notify();
                            })),
                    ),
            );
            let mut edges = div()
                .flex()
                .flex_row()
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .bg(rgb(0xfafafb))
                .p(px(2.));
            for (i, (side, label)) in [("left", "左侧"), ("right", "右侧"), ("top", "顶部"), ("bottom", "底部")]
                .into_iter()
                .enumerate()
            {
                let active = edge_now == side;
                edges = edges.child(segment(("ce", i), label, active, None).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.settings.dock_edge = side.to_string();
                        save_settings(&this.settings);
                        this.float_preview_at = Some(std::time::Instant::now());
                        crate::dock_edge(window, side == "bottom");
                        cx.notify();
                    },
                )));
            }
            float_col = float_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(TEXT_BODY))
                                    .child("默认停靠位置"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("拖拽文件或传输时会显示在所选边缘。"),
                            ),
                    )
                    .child(edges),
            );
        }
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .child(float_col),
        );

        // 传输完成提示音
        let sound_on = self.settings.sound;
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child("传输完成提示音"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED))
                                .w_full()
                                .child("发送或接收完成后播放提示音（程序内置生成）。"),
                        ),
                )
                .when(sound_on, |row| {
                    row.child(
                        chip_button(("sound-test", 9), "试听").on_click(cx.listener(
                            |_this, _, _, _| {
                                crate::sound::play();
                            },
                        )),
                    )
                })
                .child(
                    div()
                        .id("sw-sound")
                        .cursor_pointer()
                        .child(toggle_switch(sound_on))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.sound = !this.settings.sound;
                            save_settings(&this.settings);
                            if this.settings.sound {
                                crate::sound::play();
                            }
                            cx.notify();
                        })),
                ),
        );

        // 默认发送设备
        let default_id = defaults.first().cloned();
        let default_peer = default_id.as_ref().and_then(|id| {
            self.peers.iter().find(|p| &p.id == id).map(|p| {
                (p.name.clone(), protocol::label_or_unknown(p.proto))
            })
        });
        let avail_for_select = avail_ids.clone();
        let sel_now = selected_id.clone();
        let mut dev_card = div()
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(FG))
                    .child("默认发送设备"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .child("拖到悬浮窗时自动发给默认设备（离线时改发第一台在线设备）；在首页右键设备也可以快速切换。"),
            );
        if let Some(id) = default_id.clone() {
            let (name, proto_label) = match &default_peer {
                Some((n, pr)) => (n.clone(), pr.to_string()),
                None if id.starts_with("hw:") => ("华为设备（当前离线）".to_string(), String::new()),
                None if id.starts_with("mlx:") => ("小米设备（当前离线）".to_string(), String::new()),
                None if id.starts_with("mta11:") || id.starts_with("ble:") => ("OPPO / 一加 / 真我设备（当前离线）".to_string(), String::new()),
                None if id.starts_with("qs:") => ("Quick Share 设备（当前离线）".to_string(), String::new()),
                None => ("默认设备（当前离线）".to_string(), String::new()),
            };
            let rm = id.clone();
            dev_card = dev_card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(rgb(SOFT))
                    .border_1()
                    .border_color(rgb(0xe8e8ec))
                    .child(
                        div()
                            .flex_none()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded_full()
                            .bg(rgb(primary_fill()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(fixed_rgb(0xffffff))
                                    .child("★"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(FG))
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(name),
                            )
                            .when(!proto_label.is_empty(), |c| {
                                c.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(MUTED))
                                        .child(proto_label),
                                )
                            }),
                    )
                    .child(
                        chip_button(("def-rm", 1), "取消").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.settings.default_devices.retain(|x| x != &rm);
                                save_settings(&this.settings);
                                cx.notify();
                            },
                        )),
                    ),
            );
            if default_peer.is_none() && id.starts_with("mlx:") {
                dev_card = dev_card.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .w_full()
                        .child("小米手机首次开机若未显示，请先在手机上打开一次小米互传分享面板。"),
                );
            }
        } else {
            dev_card = dev_card.child(
                div()
                    .w_full()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0xe5e5ea))
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .child("未设置默认设备"),
            );
        }
        let has_avail = !avail_ids.is_empty();
        let mut select_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(
                div()
                    .id("def-select")
                    .flex_grow(1.)
                    .min_w_0()
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .bg(rgb(WHITE))
                    .text_size(px(12.))
                    .text_color(rgb(if has_avail { TEXT_BODY } else { 0xa0a0a8 }))
                    .when(has_avail, |d| d.cursor_pointer())
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .child(selected_label),
                    )
                    .when(has_avail, |d| {
                        d.child(div().flex_none().text_size(px(10.)).text_color(rgb(MUTED)).child("▾"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if avail_for_select.is_empty() {
                            return;
                        }
                        let cur = this.selected_default.clone().or_else(|| sel_now.clone());
                        let next = match cur
                            .and_then(|c| avail_for_select.iter().position(|x| x == &c))
                        {
                            Some(i) => avail_for_select[(i + 1) % avail_for_select.len()].clone(),
                            None => avail_for_select[0].clone(),
                        };
                        this.selected_default = Some(next);
                        cx.notify();
                    })),
            );
        if has_avail {
            select_row = select_row.child(
                chip_button(("def-add", 1), "设为默认").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(id) = selected_for_add.clone() {
                            this.settings.default_devices = vec![id];
                            this.selected_default = None;
                            save_settings(&this.settings);
                            cx.notify();
                        }
                    },
                )),
            );
        }
        dev_card = dev_card.child(select_row);
        col = col.child(dev_card);
        col
    }

}
