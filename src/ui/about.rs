use crate::*;
use super::*;

impl NiuDrop {
    pub(crate) fn about_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let about_msg = self.about_update_msg.clone();
        let has_new_update = self.update_info.as_ref().is_some_and(|(tag, _, _)| {
            version_gt(tag.trim_start_matches(['v', 'V']), env!("CARGO_PKG_VERSION"))
        });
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
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("关于"),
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
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(15.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("NiuDrop"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(rgb(MUTED))
                                                    .child("牛投"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MUTED))
                                                    .child(env!("CARGO_PKG_VERSION")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("btn-update")
                                            .self_start()
                                            .h(px(28.))
                                            .px(px(14.))
                                            .mt(px(4.))
                                            .flex()
                                            .items_center()
                                            .rounded(px(8.))
                                            .bg(rgb(0x2c2c33))
                                            .text_color(rgb(WHITE))
                                            .text_size(px(12.5))
                                            .cursor_pointer()
                                            .child("检查更新")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.notice = "正在检查更新…".into();
                                                this.about_update_msg = "正在检查更新…".into();
                                                spawn_update_check(this.tx.clone(), true);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(!about_msg.is_empty(), |card| {
                        let mut block = div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x2f8f6b))
                                    .child(about_msg),
                            );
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
                                            .child(LANZOU_URL)
                                            .on_click(cx.listener(|_, _, _, _| {
                                                open_url(LANZOU_URL);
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
                            .child("只做小米手机 / 华为平板 ↔ 电脑互传的轻量 Windows 客户端"),
                    ),
            )
            // 项目链接
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .card_style()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child("NiuDrop 官网 · GitHub 仓库"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                chip_button(("lk1", 1), "官网").on_click(cx.listener(|_, _, _, _| {
                                    open_url("https://niudrop.9niu.top");
                                })),
                            )
                            .child(
                                chip_button(("lk2", 2), "GitHub 仓库").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop");
                                    },
                                )),
                            )
                            .child(
                                chip_button(("lk4", 4), "发行版").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop/releases");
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
                            .child(icon("▤", 14., 0x5a5a62))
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
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("遵循 GNU Affero 通用公共许可证第 3 版 (AGPL-3.0)。"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-license", 1), "查看许可证").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file("LICENSE-AGPL-3.0.txt", LICENSE_TEXT, &mut notice);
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
                            .child(icon("◈", 14., 0x5a5a62))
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
                                            .child("开源组件、许可声明与贡献者名单。"),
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
                    .child("协议实现参考 NekoDrop（GPL-2.0 / 华为分享部分 GPL-3.0，来自 anDrop）。移动端不装 App：小米走系统互传 / 小米分享，华为走华为分享。"),
            )
    }
}
