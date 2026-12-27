// SPDX-License-Identifier: Apache-2.0
use crate::*;
use super::*;

impl NiuDrop {
    pub(crate) fn about_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let about_msg = self.about_update_msg.clone();
        let auto_update = self.settings.auto_update;
        let update_info = self.update_info.clone();
        let has_new_update = update_info.as_ref().is_some_and(|info| {
            version_gt(
                info.tag.trim_start_matches(['v', 'V']),
                env!("CARGO_PKG_VERSION"),
            )
        });
        let update_url = update_info
            .as_ref()
            .map(|info| info.page.clone())
            .unwrap_or_else(|| LANZOU_URL.to_string());
        let tag = update_info
            .as_ref()
            .map(|info| info.tag.clone())
            .unwrap_or_default();
        // 有直链和校验和才显示“立即更新”
        let direct_size = update_info
            .as_ref()
            .and_then(|info| info.download.as_ref())
            .map(|d| d.size)
            .unwrap_or(0);
        let upd_stage = self.upd.stage;
        let upd_pct = self.upd.percent;
        let upd_done = self.upd.done;
        let upd_total = self.upd.total;
        let upd_msg = self.upd.msg.clone();
        let status_msg = if !about_msg.is_empty() {
            about_msg
        } else if has_new_update {
            format!("发现新版本 {tag}")
        } else {
            String::new()
        };
        div()
            .id("about-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(10.))
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("关于"),
                    )
                    .child(
                        chip_button(("lk1", 1), "官网").on_click(cx.listener(|_, _, _, _| {
                            open_url("https://niudrop.9niu.top");
                        })),
                    ),
            )
            // 版本卡
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .card_style()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(42.))
                                    .h(px(42.))
                                    .rounded(px(11.))
                                    .bg(rgb(0x2c2c33))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(nav_svg(SVG_NIU_LOGO, 30., 0xffffff)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(22.))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .h(px(22.))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .h(px(22.))
                                                            .flex()
                                                            .items_center()
                                                            .text_size(px(15.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child("NiuDrop"),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(22.))
                                                            .flex()
                                                            .items_center()
                                                            .text_size(px(12.))
                                                            .text_color(rgb(MUTED))
                                                            .child("牛投"),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(22.))
                                                            .flex()
                                                            .items_center()
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED))
                                                            .child(env!("CARGO_PKG_VERSION")),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .h(px(22.))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .h(px(22.))
                                                            .flex()
                                                            .items_center()
                                                            .flex_none()
                                                            .text_size(px(12.))
                                                            .text_color(rgb(0x3a3a40))
                                                            .child("自动检查更新"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("sw-auto-update")
                                                            .h(px(22.))
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .child(toggle_switch(auto_update))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                let next = !this.settings.auto_update;
                                                                this.settings.auto_update = next;
                                                                save_settings(&this.settings);
                                                                if next {
                                                                    this.update_dismissed = false;
                                                                    this.about_update_msg = "已开启自动检查更新，正在检查…".into();
                                                                    spawn_update_check(this.tx.clone(), true);
                                                                } else {
                                                                    this.update_info = None;
                                                                    this.update_dismissed = false;
                                                                    this.about_update_msg = "已关闭自动检查更新".into();
                                                                    tray::set_update_available(None);
                                                                }
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(22.))
                                                            .flex()
                                                            .items_center()
                                                            .w(px(14.))
                                                            .text_size(px(12.))
                                                            .text_color(rgb(MUTED))
                                                            .child(if auto_update { "开" } else { "关" }),
                                                    ),
                                            ),
                                    ),
                            ),
                    )
                    .when(!status_msg.is_empty(), |card| {
                        let mut block = div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x2f8f6b))
                                    .child(status_msg),
                            );
                        if has_new_update && upd_stage == 1 {
                            // 下载中：进度 + 取消
                            let label = if upd_total > 0 {
                                format!(
                                    "正在下载 {}%（{}/{} MB）",
                                    upd_pct,
                                    mb(upd_done),
                                    mb(upd_total)
                                )
                            } else {
                                format!("正在下载 {}%（{} MB）", upd_pct, mb(upd_done))
                            };
                            block = block.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_grow(1.)
                                            .min_w_0()
                                            .text_size(px(11.5))
                                            .text_color(rgb(0x1a73e8))
                                            .child(label),
                                    )
                                    .child(
                                        chip_button(("about-upd-cancel", 1), "取消").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.cancel_update_download(cx);
                                            }),
                                        ),
                                    ),
                            );
                        } else if has_new_update && upd_stage >= 2 {
                            // 已下载待安装 / 安装中
                            let text = if upd_msg.is_empty() {
                                "安装包已就绪".to_string()
                            } else {
                                upd_msg.clone()
                            };
                            let mut row = div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_grow(1.)
                                        .min_w_0()
                                        .text_size(px(11.5))
                                        .text_color(rgb(MUTED))
                                        .child(text),
                                );
                            if upd_stage == 2 {
                                row = row.child(
                                    chip_button(("about-upd-install", 2), "重试安装").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.install_downloaded(cx);
                                        }),
                                    ),
                                );
                            }
                            block = block.child(row);
                        } else if has_new_update && direct_size > 0 {
                            // 有直链：一键下载并静默安装
                            block = block.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_grow(1.)
                                            .min_w_0()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child(format!(
                                                "可直接下载安装（{} MB），需一次管理员授权",
                                                mb(direct_size)
                                            )),
                                    )
                                    .child(
                                        chip_button(("about-upd-start", 3), "立即更新").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.start_update_download(cx);
                                            }),
                                        ),
                                    ),
                            );
                        } else if has_new_update && upd_stage == 0 && !upd_msg.is_empty() {
                            block = block.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(0xc0392b))
                                    .child(upd_msg.clone()),
                            );
                        }
                        if has_new_update {
                            block = block.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child("蓝奏云："),
                                    )
                                    .child(
                                        div()
                                            .id("about-lanzou-link")
                                            .cursor_pointer()
                                            .text_size(px(11.5))
                                            .text_color(rgb(0x1a73e8))
                                            .child(update_url.clone())
                                            .on_click(cx.listener(move |_, _, _, _| {
                                                open_url(&update_url);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child(format!("提取码：{LANZOU_CODE}")),
                                    ),
                            );
                        }
                        card.child(block)
                    })
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .w_full()
                            .child("只做小米、华为与互传联盟手机 / 平板 ↔ 电脑互传的轻量 Windows 客户端"),
                    ),
            )
            // 支持与反馈
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("支持与反馈"),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .card_style()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .border_b_1()
                            .border_color(rgb(0xf3f3f5))
                            .child(nav_svg(SVG_FEEDBACK, 20., 0x5a5a62))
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("反馈问题"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("描述使用中遇到的问题，可附带运行环境诊断"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-feedback", 1), "反馈").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.open_feedback_form(cx);
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .child(icon("◷", 20., 0x5a5a62))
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("我的反馈"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("查看处理进度、开发者回复并补充说明"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-my-feedback", 2), "查看").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.open_feedback_list(cx);
                                    },
                                )),
                            ),
                    ),
            )
            // 开源与许可
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("开源与许可"),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .card_style()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .border_b_1()
                            .border_color(rgb(0xf3f3f5))
                            .child(icon("▤", 20., 0x5a5a62))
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("许可证"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("主程序与安装器：Apache-2.0")
                                            .child("小米互传引擎 XiaoMiShare：MIT")
                                            .child("华为分享 / 互传联盟引擎：GPL-3.0-only"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-license", 1), "查看许可证").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file("LICENSE", LICENSE_TEXT, &mut notice);
                                        this.notice = notice;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .child(icon("◈", 20., 0x5a5a62))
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("第三方组件"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("开源组件、许可声明与对应源码说明。"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-third", 2), "查看许可声明").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file(
                                            "THIRD-PARTY-NOTICES.txt",
                                            THIRD_PARTY_TEXT,
                                            &mut notice,
                                        );
                                        this.notice = notice;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .pl(px(44.))
                    .child("完整许可文本与源码获取说明见安装目录 licenses 文件夹。"),
            )
    }
}
