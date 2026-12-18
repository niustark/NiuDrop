use crate::*;
use super::*;

impl NiuDrop {
    pub(crate) fn transfer_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let hw_on = self.settings.huawei;
        let mi_on = self.settings.xiaomi;
        let hw_status = self.hw_status.clone();
        let mi_status = self.mi_status.clone();
        let ip = self.ip.map(|i| i.to_string()).unwrap_or_else(|| "无".into());
        let mi_account = xiaomi_account_label();
        let mi_signed = xiaomi_login::signed_in();
        let mi_logging = self.mi_logging_in;
        let mi_qr = self.mi_qr.clone();
        let mi_error = self.mi_error.clone();
        let auto_accept = self.settings.auto_accept.clone();
        let copy_received_text = self.settings.copy_received_text;
        let keep_file_time = self.settings.keep_file_time;
                let mut col = div()
            .id("transfer-scroll")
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
                    .child("互传"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .child(format!("本机局域网地址 {ip} · 移动端无需装 App，走系统原生分享")),
            )
            // 华为分享
            .child(
                div()
                    .w_full()
                    .card_style()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .child("华为分享"),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .pr(px(8.))
                                    .text_size(px(11.))
                                    .text_color(rgb(0x6b6b73))
                                    .whitespace_nowrap()
                                    .child(hw_status),
                            )
                            .child(
                                div()
                                    .id("sw-huawei")
                                    .cursor_pointer()
                                    .child(toggle_switch(hw_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.huawei = !this.settings.huawei;
                                        this.apply_transfer_switches(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("同一局域网；首次在华为分享里设为“所有人可见”"),
                    ),
            )
            // 小米澎湃OS互联
            .child(
                div()
                    .w_full()
                    .card_style()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .child("小米澎湃 OS 互联"),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .pr(px(8.))
                                    .text_size(px(11.))
                                    .text_color(rgb(0x6b6b73))
                                    .whitespace_nowrap()
                                    .child(mi_status),
                            )
                            .child(
                                div()
                                    .id("sw-xiaomi")
                                    .cursor_pointer()
                                    .child(toggle_switch(mi_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.xiaomi = !this.settings.xiaomi;
                                        this.apply_transfer_switches(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("文件管理 → 发送 → 我的笔记本"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if mi_signed { rgb(0x2f8f6b) } else if mi_logging { rgb(0x2a8a8a) } else { rgb(0x6b6b73) })
                            .child(if mi_signed {
                                format!("已登录 · 小米账号 {mi_account}")
                            } else if mi_logging {
                                "等待扫码登录…".to_string()
                            } else {
                                "未登录。小米互传第一次发送时会要求扫码登录，也可以在这里先登录。".to_string()
                            }),
                    )
                    .child(
                        if mi_signed {
                            chip_button(("mi-logout", 1), "退出登录").self_start().on_click(cx.listener(
                                |this, _, _, cx| {
                                    xiaomi_login::cancel_login();
                                    this.stop_xiaomi();
                                    match xiaomi_login::logout() {
                                        Ok(()) => {
                                            this.mi_logging_in = false;
                                            this.mi_qr = None;
                                            this.mi_error.clear();
                                            this.mi_status = "未登录".into();
                                            this.notice = "已退出小米账号".into();
                                        }
                                        Err(e) => {
                                            this.notice = format!("退出登录失败：{e}");
                                        }
                                    }
                                    cx.notify();
                                },
                            ))
                        } else if mi_logging {
                            chip_button(("mi-login", 2), "取消扫码").on_click(cx.listener(
                                |this, _, _, cx| {
                                    xiaomi_login::cancel_login();
                                    this.mi_logging_in = false;
                                    this.mi_qr = None;
                                    this.mi_error.clear();
                                    this.mi_status = "未登录".into();
                                    cx.notify();
                                },
                            ))
                        } else {
                            div()
                                .id("mi-login")
                                .h(px(30.))
                                .px(px(16.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .bg(rgb(0x2c2c33))
                                .text_color(rgb(WHITE))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .child("扫码登录")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mi_logging_in = true;
                                    this.mi_qr = None;
                                    this.mi_error.clear();
                                    this.mi_status = "正在获取登录二维码…".into();
                                    this.notice = "正在向小米请求登录二维码…".into();
                                    xiaomi_login::spawn_login(this.tx.clone());
                                    cx.notify();
                                }))
                        },
                    )
                    .when(!mi_error.is_empty(), |card| {
                        card.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(0xc03b3b))
                                .child(mi_error.clone()),
                        )
                    })
                    .when(mi_qr.is_some(), |card| {
                        let qr = mi_qr.clone().unwrap();
                        card.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(12.))
                                .pt(px(2.))
                                .child(
                                    div()
                                        .w(px(180.))
                                        .h(px(180.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgb(LINE))
                                        .bg(rgb(WHITE))
                                        .overflow_hidden()
                                        .child(img(qr).w_full().h_full()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_grow(1.)
                                        .min_w_0()
                                        .gap(px(4.))
                                        .text_size(px(11.5))
                                        .text_color(rgb(MUTED))
                                        .child("请使用小米手机或平板，打开小米账号后扫码登录。")
                                        .child("扫码成功后会自动完成设备证书注册。"),
                                ),
                        )
                    }),
            );

        // 自动接收
        let mut auto_seg = div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xdedee3))
            .bg(rgb(0xfafafb))
            .p(px(2.));
        for (i, (key, label)) in [("off", "关闭"), ("contacts", "仅限联系人"), ("all", "全部")]
            .into_iter()
            .enumerate()
        {
            let active = auto_accept == key;
            auto_seg = auto_seg.child(segment(("ca", i), label, active, None).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.settings.auto_accept = key.to_string();
                    save_settings(&this.settings);
                    cx.notify();
                },
            )));
        }
        col = col.child(
            div()
                .w_full()
                .min_w_0()
                .card_style()
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child("自动接收"),
                        )
                        .child(auto_seg),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.5))
                        .text_color(rgb(MUTED))
                        .child("关闭时逐次询问。“仅限联系人”包括自己的设备，需先登录或导入证书。“全部”会直接接收任何人发来的文件和链接。"),
                ),
        );

        // 收到文件后
        fn after_row(
            id: &'static str,
            title: &'static str,
            desc: &'static str,
            on: bool,
        ) -> gpui::Stateful<gpui::Div> {
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .child(
                    div()
                        .flex_grow(1.)
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED))
                                .child(desc),
                        ),
                )
                .child(toggle_switch(on))
        }
        let copy_text_row = after_row(
            "after-copy-text",
            "自动复制收到的文本",
            "纯文本或备忘录会覆盖剪贴板中的内容。",
            copy_received_text,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.copy_received_text = !this.settings.copy_received_text;
            save_settings(&this.settings);
            cx.notify();
        }));
        let keep_time_row = after_row(
            "after-keep-time",
            "保留文件时间",
            "收发时保留创建、修改和访问时间。只有一个时间时，三项都用它。",
            keep_file_time,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.keep_file_time = !this.settings.keep_file_time;
            save_settings(&this.settings);
            cx.notify();
        }));
        col = col.child(
            div()
                .w_full()
                .min_w_0()
                .card_style()
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child("收到文件后"),
                )
                .child(copy_text_row)
                .child(keep_time_row),
        );
        col
    }

}
