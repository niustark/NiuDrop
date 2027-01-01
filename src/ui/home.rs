// SPDX-License-Identifier: Apache-2.0
use crate::*;
use super::*;

/// 彩蛋虚拟设备（按九宫格空位补齐，不参与真实发现与发送）
const EASTER_PEERS: [(&str, &str, &str); 8] = [
    ("小米 15 Ultra", "Xiaomi HyperOS", "xiaomi"),
    ("小米 Pad 7", "Xiaomi HyperOS Pad", "xiaomi"),
    ("华为 Mate 70 Pro", "HarmonyOS 5", "huawei"),
    ("华为 MatePad Pro", "HarmonyOS 5 Pad", "huawei"),
    ("OPPO Find X8", "ColorOS 15", "oppo"),
    ("一加 13", "ColorOS 15", "oppo"),
    ("真我 GT7 Pro", "realme UI 6.0", "oppo"),
    ("vivo X200 Pro", "OriginOS 5", "oppo"),
];

const RING_PERIOD: f32 = 6.0;
const RING_BASE: f32 = 240.0;

#[derive(Clone, Copy, Default)]
struct RingGeo {
    r: f32,
    fade: f32,
}

/// 三圈扩散圆环当前时刻的半径与透明度
fn ring_geos(elapsed: f32) -> [RingGeo; 3] {
    let mut out = [RingGeo::default(); 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let raw = elapsed / RING_PERIOD + i as f32 / 3.0;
        let t = raw.rem_euclid(1.0);
        let eased = 1.0 - (1.0 - t).powf(2.2);
        let diameter = RING_BASE * (0.12 + (1.35 - 0.12) * eased);
        let fade = if t < 0.12 {
            0.3 + 0.7 * (t / 0.12)
        } else {
            0.3 + 0.7 * (1.0 - (t - 0.12) / 0.88).max(0.0)
        };
        *slot = RingGeo {
            r: diameter * 0.5,
            fade,
        };
    }
    out
}

impl NiuDrop {
    pub(crate) fn home_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 雷达：同心圆 + 中央本机圆盘 + 环上设备节点（图标/名称/协议）
        let mut easter_snapshot = Vec::new();
        let peers_snapshot: &[PeerInfo] = if self.easter_devices && self.peers.len() < 8 {
            easter_snapshot.clone_from(&self.peers);
            let need = 8 - easter_snapshot.len();
            for (idx, (name, model, proto)) in EASTER_PEERS.iter().take(need).enumerate() {
                easter_snapshot.push(PeerInfo {
                    id: format!("easter:{idx}"),
                    name: (*name).to_string(),
                    model: (*model).to_string(),
                    proto,
                });
            }
            &easter_snapshot
        } else {
            &self.peers
        };
        let peer_count = peers_snapshot.len();
        let mut col = div()
            .id("home-scroll")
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
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("附近的设备"),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .rounded(px(5.))
                            .bg(rgb(SOFT))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(format!("{peer_count}")),
                    ),
            );

        // 雷达：同心圆 + 中央本机圆盘 + 环上设备节点（图标/名称/协议）
        let host = host_kind(&self.settings.device_icon);
        let cy = 200.0_f32;
        let update_prompt = if self.update_dismissed {
            None
        } else {
            self.update_info.clone()
        };
        let y_off = if update_prompt.is_some() { 48.0 } else { 0.0 };
        let radar_h = 400.0 + y_off;
        static RING_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let elapsed = RING_START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f32();
        let rings = ring_geos(elapsed);
        let mut radar = div()
            .relative()
            .w_full()
            .h(px(radar_h))
            .card_style()
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                this.send_dropped_files(files, cx);
            }))
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(y_off))
                    .w_full()
                    .h(px(400.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(240.))
                    .h(px(240.))
                    // ShareDrop 风格：3 圈从本机向外扩散并渐隐的素色圆环（每圈相位差 2s，周期 6s）
                    .child({
                        let mut waves = div()
                            .absolute()
                            .left(px(0.))
                            .top(px(0.))
                            .w(px(240.))
                            .h(px(240.));
                        for st in rings.iter() {
                            let d = st.r * 2.0;
                            let ring = div()
                                .absolute()
                                .left(px((240.0 - d) * 0.5))
                                .top(px((240.0 - d) * 0.5))
                                .w(px(d))
                                .h(px(d))
                                .rounded_full()
                                .border(px(1.15))
                                .border_color(rgb(0xeaeaee))
                                .opacity(st.fade.clamp(0.0, 1.0));
                            waves = waves.child(ring);
                        }
                        waves
                    })
                    // 本机圆盘
                    .child(
                        div()
                            .w(px(74.))
                            .h(px(74.))
                            .rounded_full()
                            .bg(rgb(0xf2f2f4))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(58.))
                                    .h(px(58.))
                                    .rounded_full()
                                    .bg(rgb(0xf7f7f8))
                                    .border_1()
                                    .border_color(rgb(PRIMARY))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(device_svg(host, 24., FG)),
                            ),
                    ),
            )
            )
            .child(
                div()
                    .absolute()
                    .top(px(y_off + cy + 38.0))
                    .left(px(0.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SOFT))
                            .child("本机"),
                    ),
            );
        let mut grid = div().relative().w(px(480.)).h(px(400.));
        for (i, p) in peers_snapshot.iter().take(8).enumerate() {
            // 3×3 九宫格布局：中间是本机，周围 8 个位置按顺时针放设备，
            // 每个设备都有独立的图标+名称+协议区域，多设备时不会互相遮挡。
            const COLS: [f32; 3] = [80.0, 240.0, 400.0];
            const ROWS: [f32; 3] = [56.0, 200.0, 336.0];
            const SLOTS: [(usize, usize); 8] = [
                (1, 0), // 上
                (2, 0), // 右上
                (2, 1), // 右
                (2, 2), // 右下
                (1, 2), // 下
                (0, 2), // 左下
                (0, 1), // 左
                (0, 0), // 左上
            ];
            let (col, row) = SLOTS[i % 8];
            let px_c = COLS[col];
            let py_c = ROWS[row];
            let kind = peer_kind(p);
            let proto_label = protocol::label_or_unknown(p.proto);
            let peer_id = p.id.clone();
            let peer_name = p.name.clone();
            let peer_id_2 = p.id.clone();
            let peer_name_2 = p.name.clone();
            let peer_id_3 = p.id.clone();
            let peer_name_3 = p.name.clone();
            let is_easter = p.id.starts_with("easter:");
            let is_default = self.settings.default_devices.first().is_some_and(|x| x == &p.id);
            grid = grid
                .child(
                    div()
                        .id(("peer-disc", i))
                        .occlude()
                        .cursor_pointer()
                        .absolute()
                        .left(px(px_c - 25.0))
                        .top(px(py_c - 25.0))
                        .w(px(50.))
                        .h(px(50.))
                        .rounded_full()
                        .bg(rgb(WHITE))
                        .border_1()
                        .border_color(rgb(if is_default { PRIMARY } else { 0xdcdce2 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| {
                            s.bg(rgb(0xf1f1f4))
                                .border_color(rgb(PRIMARY))
                                .shadow_md()
                        })
                        .when(!is_easter, |disc| {
                            disc.drag_over::<ExternalPaths>(|s, _p, _w, _cx| {
                                s.bg(rgb(0xd8f3e6)).border_color(rgb(0x7fd3b0))
                            })
                        })
                        .child(device_svg(kind, 24., FG))
                        .when(is_default, |disc| {
                            disc.child(
                                div()
                                    .absolute()
                                    .top(px(2.))
                                    .right(px(2.))
                                    .w(px(16.))
                                    .h(px(16.))
                                    .rounded_full()
                                    .bg(rgb(primary_fill()))
                                    .border_1()
                                    .border_color(rgb(WHITE))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .text_size(px(9.))
                                            .text_color(fixed_rgb(0xffffff))
                                            .child("★"),
                                    ),
                            )
                        })
                        .when(!is_easter, |disc| {
                            disc.on_mouse_down(gpui::MouseButton::Right, cx.listener({
                                let peer_id = peer_id.clone();
                                let peer_name = peer_name.clone();
                                move |this, _, _, cx| {
                                    this.toggle_default_device(&peer_id, &peer_name, cx);
                                }
                            }))
                            .on_drop(cx.listener({
                                let peer_id = peer_id.clone();
                                move |this, drop: &ExternalPaths, _, cx| {
                                    let files: Vec<String> = drop
                                        .paths()
                                        .iter()
                                        .map(|p| p.to_string_lossy().to_string())
                                        .collect();
                                    this.send_to_peer(&peer_id, files, cx);
                                }
                            }))
                        }),
                )
                .child(
                    div()
                        .id(("peer-name", i))
                        .occlude()
                        .cursor_pointer()
                        .absolute()
                        .left(px(px_c - 80.0))
                        .top(px(py_c + 28.0))
                        .w(px(160.))
                        .flex()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(FG))
                                .whitespace_nowrap()
                                .truncate()
                                .child(p.name.clone()),
                        )
                        .when(!is_easter, |name| {
                            name.on_mouse_down(gpui::MouseButton::Right, cx.listener({
                                let peer_id = peer_id_2.clone();
                                let peer_name = peer_name_2.clone();
                                move |this, _, _, cx| {
                                    this.toggle_default_device(&peer_id, &peer_name, cx);
                                }
                            }))
                            .on_drop(cx.listener({
                                let peer_id = peer_id_2.clone();
                                move |this, drop: &ExternalPaths, _, cx| {
                                    let files: Vec<String> = drop
                                        .paths()
                                        .iter()
                                        .map(|p| p.to_string_lossy().to_string())
                                        .collect();
                                    this.send_to_peer(&peer_id, files, cx);
                                }
                            }))
                        }),
                )
                .child(
                    div()
                        .id(("peer-proto", i))
                        .occlude()
                        .cursor_pointer()
                        .absolute()
                        .left(px(px_c - 80.0))
                        .top(px(py_c + 45.0))
                        .w(px(160.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(MUTED))
                                .child(proto_label),
                        )
                        .when(!is_easter, |proto| {
                            proto.on_mouse_down(gpui::MouseButton::Right, cx.listener({
                                let peer_id = peer_id_3.clone();
                                let peer_name = peer_name_3.clone();
                                move |this, _, _, cx| {
                                    this.toggle_default_device(&peer_id, &peer_name, cx);
                                }
                            }))
                            .on_drop(cx.listener({
                                let peer_id = peer_id_3.clone();
                                move |this, drop: &ExternalPaths, _, cx| {
                                    let files: Vec<String> = drop
                                        .paths()
                                        .iter()
                                        .map(|p| p.to_string_lossy().to_string())
                                        .collect();
                                    this.send_to_peer(&peer_id, files, cx);
                                }
                            }))
                        }),
                );
        }
        if !peers_snapshot.is_empty() {
            radar = radar.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(y_off))
                    .w_full()
                    .h(px(400.))
                    .flex()
                    .justify_center()
                    .child(grid),
            );
        }
        if peers_snapshot.is_empty() {
            radar = radar.child(
                div()
                    .absolute()
                    .top(px(y_off + 10.))
                    .left(px(0.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("等待手机/平板出现… 打开系统分享即可"),
                    ),
            );
        }
        if let Some(info) = update_prompt {
            let tag_label = format!(
                "发现新版本 {}{}",
                info.tag,
                if info.prerelease { "（预览版）" } else { "" }
            );
            let direct = info.download.as_ref().map(|d| d.size).unwrap_or(0);
            let stage = self.upd.stage;
            let pct = self.upd.percent;
            let subtitle = if stage == 1 {
                format!("正在下载 {pct}%")
            } else if stage >= 2 {
                "正在安装新版本…".to_string()
            } else if direct > 0 {
                format!("一键更新 · {} MB", mb(direct))
            } else {
                format!("蓝奏云下载 · 提取码 {LANZOU_CODE}")
            };
            let action = if stage == 1 {
                "取消"
            } else if stage >= 2 {
                "安装中"
            } else {
                "更新"
            };
            radar = radar
                .child(
                    div()
                        .absolute()
                        .top(px(47.))
                        .left(px(0.))
                        .w_full()
                        .h(px(1.))
                        .bg(rgb(0xededf0)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .left(px(0.))
                        .w_full()
                        .h(px(47.))
                        .px(px(14.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(FG))
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .child(tag_label),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(MUTED))
                                        .whitespace_nowrap()
                                        .child(subtitle),
                                ),
                        )
                        .child(
                            button_sized(("radar-upd-now", 0), action, ButtonKind::Primary, 28., 16., 12.5)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.upd.stage == 1 {
                                        this.cancel_update_download(cx);
                                    } else if this.upd.stage >= 2 {
                                        cx.notify();
                                    } else if this
                                        .update_info
                                        .as_ref()
                                        .and_then(|i| i.download.as_ref())
                                        .is_some()
                                    {
                                        this.start_update_download(cx);
                                    } else {
                                        this.update_dismissed = true;
                                        if let Some(info) = this.update_info.as_ref() {
                                            open_url(&info.page);
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            button_sized(("radar-upd-later", 0), "以后", ButtonKind::Secondary, 28., 14., 12.5)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_dismissed = true;
                                    cx.notify();
                                })),
                        ),
                );
        }
        col = col.child(radar);

        // 超过 4GB 大文件的发送前确认
        if let Some((_, _, _, big)) = self.large_confirm.clone() {
            col = col.child(
                div()
                    .w_full()
                    .card_style()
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
                            .child(format!("包含 {big} 个超过 4GB 的文件")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("部分手机存储（FAT32）无法保存超过 4GB 的单个文件，发送可能中途失败，是否继续？"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .child(
                                button(("big-send-ok", 0), "继续发送", ButtonKind::Primary)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some((proto, peer_id, files, _)) = this.large_confirm.take() {
                                            this.enqueue_send(&proto, peer_id, files, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                button(("big-send-cancel", 0), "取消", ButtonKind::Secondary)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.large_confirm = None;
                                        this.notice = "已取消发送".into();
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        // 接收确认 / 进度
        if let Some(inc) = self.incoming.as_ref() {
            let sender = inc.sender.clone();
            let id = inc.id.clone();
            let proto = inc.proto;
            let (state, count, total, done) = (inc.state, inc.count, inc.total, inc.done);
            let speed = inc.speed;
            let mut card = div()
                .w_full()
                .card_style()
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
                        .child(format!("{sender} 想要发送 {count} 个文件（{} MB）", mb(total))),
                );
            if state == 0 {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(
                            button(("accept", 0), "接受", ButtonKind::Primary)
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.cmd_to(proto, json!({"do":"answer","id":id,"accept":true}));
                                        if let Some(i) = this.incoming.as_mut() {
                                            i.state = 1;
                                        }
                                        // 手动接受一次后，以后收到的分享直接自动接收，不再弹确认
                                        if this.settings.auto_accept != "all" {
                                            this.settings.auto_accept = "all".into();
                                            save_settings(&this.settings);
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            button(("decline", 0), "拒绝", ButtonKind::Secondary)
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.cmd_to(proto, json!({"do":"answer","id":id,"accept":false}));
                                        this.incoming = None;
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            } else {
                let pct = done.saturating_mul(100).checked_div(total).unwrap_or(0);
                let text = if speed > 0.0 {
                    format!(
                        "传输中：{} MB / {} MB ({}%) · {:.1} MB/s",
                        mb(done),
                        mb(total),
                        pct,
                        speed / 1048576.0
                    )
                } else {
                    format!("传输中：{} MB / {} MB ({}%)", mb(done), mb(total), pct)
                };
                card = card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(TEXT_BODY))
                        .child(text),
                );
            }
            col = col.child(card);
        }

        
        if !self.notice.is_empty() {
            col = col.child(
                div()
                    .id("home-notice")
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(rgb(TEXT_BODY))
                    .child(self.notice.clone())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice.clear();
                        cx.notify();
                    })),
            );
        }

        // 最近收到 / 最近发送 + 全部历史
        let tab = self.hist_tab;
        let show_all = self.show_all_history;
        let tabs_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(2.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .bg(rgb(WHITE))
                    .p(px(2.))
                    .child(
                        segment(("ht", 0), "最近收到", tab == 0, None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hist_tab = 0;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        segment(("ht", 1), "最近发送", tab == 1, None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hist_tab = 1;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(div().flex_grow(1.).h(px(1.)))
            .child(
                chip_button(("allhist", 1), if show_all { "收起历史" } else { "全部历史" }).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.show_all_history = !this.show_all_history;
                        cx.notify();
                    }),
                ),
            );
        col = col.child(tabs_row);

        let items: Vec<HistItem> = self
            .history
            .iter()
            .filter(|h| h.dir == tab)
            .cloned()
            .collect();
        if items.is_empty() {
            col = col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(0xa0a0a8))
                    .child(if tab == 0 { "还没有收到文件" } else { "还没有发送记录" }),
            );
        } else {
            let limit = if show_all { 50 } else { 3 };
            for (i, h) in items.iter().take(limit).enumerate() {
                let path = h.path.clone();
                let folder = h.folder.clone();
                let path_copy = path.clone();
                let is_recv = h.dir == 0;
                let row = div()
                    .id(("hist", i))
                    .w_full()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(nav_svg(if is_recv { SVG_RECEIVED } else { SVG_SENT }, 14., TEXT_SECONDARY))
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(PRIMARY))
                            .child(format!("{} · {}", h.peer, h.name)),
                    )
                    .child(
                        icon_button(("histcopy", i), SVG_COPY, 14.)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    path_copy.clone(),
                                ));
                                this.notice = "已复制文件路径".into();
                                cx.notify();
                            })),
                    )
                    .child(
                        button_sized(("histopen", i), "打开", ButtonKind::Secondary, 26., 10., 11.5)
                            .on_click(cx.listener(move |_, _, _, _| {
                                if std::path::Path::new(&path).exists() {
                                    let _ = Command::new("explorer.exe")
                                        .arg(format!("/select,{}", path))
                                        .spawn();
                                } else {
                                    let _ = Command::new("explorer.exe").arg(&folder).spawn();
                                }
                            })),
                    );
                col = col.child(row);
            }
        }
        col
    }
}
