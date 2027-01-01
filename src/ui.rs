// SPDX-License-Identifier: Apache-2.0
mod about;
mod feedback;
mod general;
mod home;
mod transfer;

use crate::*;
use gpui::prelude::*;
use gpui::{div, px, FontWeight, SharedString, WindowControlArea};

// ---------- 通用小部件 ----------

pub(crate) trait CardStyle: Sized {
    /// 统一的白色圆角卡片：12px 圆角 + 浅灰描边
    fn card_style(self) -> Self;
}

impl CardStyle for gpui::Div {
    fn card_style(self) -> Self {
        self.rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(WHITE))
    }
}

pub(crate) fn icon(ch: &str, size: f32, color: u32) -> impl IntoElement {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(SharedString::from(ch.to_string()))
}

pub(crate) fn rail_item(id: (&'static str, usize), svg_data: &'static str, active: bool, cx: &mut Context<NiuDrop>, page: Page) -> impl IntoElement {
    let base = div()
        .id(("rail", id.1))
        .w(px(40.))
        .h(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .cursor_pointer()
        .when(active, |d| d.bg(rgb(SURFACE_HOVER)))
        .hover(|d| d.bg(rgb(0xf5f5f7)));
    let fg = if active { FG } else { 0x8a8a92 };
    base.child(nav_svg(svg_data, 18., fg))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.page = page;
            cx.notify();
        }))
}

// 统一按钮色板：主按钮用品牌绿，次要按钮白底浅灰描边；不使用黑色强调色。
const BTN_BORDER: u32 = BORDER_SUBTLE;
const BTN_TEXT: u32 = TEXT_BODY;
const BTN_HOVER: u32 = SURFACE_HOVER;
const BTN_ACTIVE: u32 = 0xe2e2e6;
const BTN_PRIMARY_BG: u32 = 0x00c375;
const BTN_PRIMARY_HOVER: u32 = 0x00b56b;
const BTN_PRIMARY_ACTIVE: u32 = 0x00a65f;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Primary,
    Secondary,
}

/// 所有操作按钮共用的样式：8px 圆角、居中文字、悬停/按下反馈一致。
pub(crate) fn button_sized(
    id: (&'static str, usize),
    text: &str,
    kind: ButtonKind,
    height: f32,
    padding_x: f32,
    text_size: f32,
) -> gpui::Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .flex_none()
        .h(px(height))
        .px(px(padding_x))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_size(px(text_size))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(SharedString::from(text.to_string()));
    match kind {
        ButtonKind::Primary => base
            .bg(rgb(BTN_PRIMARY_BG))
            .text_color(fixed_rgb(0xffffff))
            .hover(|s| s.bg(rgb(BTN_PRIMARY_HOVER)))
            .active(|s| s.bg(rgb(BTN_PRIMARY_ACTIVE))),
        ButtonKind::Secondary => base
            .border_1()
            .border_color(rgb(BTN_BORDER))
            .bg(rgb(WHITE))
            .text_color(rgb(BTN_TEXT))
            .hover(|s| s.bg(rgb(BTN_HOVER)))
            .active(|s| s.bg(rgb(BTN_ACTIVE))),
    }
}

/// 标准高度（30px）操作按钮。
pub(crate) fn button(id: (&'static str, usize), text: &str, kind: ButtonKind) -> gpui::Stateful<gpui::Div> {
    button_sized(id, text, kind, 30., 12., 12.5)
}

/// 白底浅灰描边的次要按钮（历史调用名保留）。
pub(crate) fn chip_button(id: (&'static str, usize), text: &str) -> gpui::Stateful<gpui::Div> {
    button(id, text, ButtonKind::Secondary)
}

/// 仅图标的小按钮，边框、圆角与悬停反馈同次要按钮。
pub(crate) fn icon_button(
    id: (&'static str, usize),
    svg_data: &'static str,
    icon_size: f32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(28.))
        .h(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(BTN_BORDER))
        .bg(rgb(WHITE))
        .hover(|s| s.bg(rgb(BTN_HOVER)))
        .active(|s| s.bg(rgb(BTN_ACTIVE)))
        .cursor_pointer()
        .child(nav_svg(svg_data, icon_size, TEXT_SOFT))
}


pub(crate) fn toggle_switch(on: bool) -> impl IntoElement {
    div()
        .w(px(40.))
        .h(px(22.))
        .rounded_full()
        .bg(rgb(if on { toggle_on() } else { 0xd0d0d6 }))
        .flex()
        .items_center()
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded_full()
                .bg(fixed_rgb(0xffffff))
                .ml(px(if on { 20. } else { 3. })),
        )
}

/// 分段控件：选中时淡灰底 + 深色文字，可附带类型图标
pub(crate) fn segment(id: (&'static str, usize), text: &str, active: bool, icon: Option<(&'static str, u32)>) -> gpui::Stateful<gpui::Div> {
    let fg = if active { PRIMARY } else { TEXT_MUTED };
    let mut d = div()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(px(6.))
        .when(active, |d| d.bg(rgb(0xececee)))
        .text_size(px(12.))
        .text_color(rgb(fg))
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .cursor_pointer();
    if let Some((kind, color)) = icon {
        d = d.child(device_svg(kind, 13., if active { PRIMARY } else { color }));
    }
    d.child(SharedString::from(text.to_string()))
}

pub(crate) fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1048576.0)
}

pub(crate) fn open_url(url: &str) {
    let _ = Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

const LICENSE_TEXT: &str = include_str!("../licenses/LICENSE");
const THIRD_PARTY_TEXT: &str = include_str!("../licenses/THIRD-PARTY-NOTICES.txt");

/// 优先直接打开安装目录 licenses/ 下的许可文件；开发环境/便携目录缺失时再写入数据目录
pub(crate) fn show_license_file(name: &str, content: &str, notice: &mut String) {
    let installed = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("licenses").join(name)))
        .filter(|p| p.is_file());
    let path = if let Some(path) = installed {
        path
    } else {
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        if let Err(e) = std::fs::write(&path, content) {
            *notice = format!("写入 {name} 失败：{e}");
            return;
        }
        path
    };
    let _ = Command::new("notepad.exe").arg(&path).spawn();
    *notice = format!("已打开 {name}：{}", path.display());
}

/// 读取共用的小米账号 ID（安装目录\data\xiaomi-account\credentials.json）
pub(crate) fn xiaomi_account_label() -> String {
    xiaomi_login::account_label()
}


impl NiuDrop {
    pub(crate) fn logo_click(&mut self, cx: &mut Context<Self>) {
        let now = std::time::Instant::now();
        let rapid = self
            .logo_click_last
            .is_some_and(|t| now.duration_since(t) <= std::time::Duration::from_millis(1500));
        self.logo_clicks = if rapid {
            self.logo_clicks.saturating_add(1)
        } else {
            1
        };
        self.logo_click_last = Some(now);
        if self.logo_clicks >= 7 {
            self.easter_devices = !self.easter_devices;
            self.logo_clicks = 0;
            self.logo_click_last = None;
        }
        cx.notify();
    }

    pub(crate) fn toggle_dark_mode(&mut self, cx: &mut Context<Self>) {
        self.settings.dark_mode = !self.settings.dark_mode;
        theme::set_dark(self.settings.dark_mode);
        save_settings(&self.settings);
        cx.notify();
    }

    pub(crate) fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(46.))
            .px(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(SURFACE_SUBTLE));
        if !self.rail_open {
            row = row.child(
                div()
                    .id("rail-toggle")
                    .w(px(26.))
                    .h(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(SURFACE_HOVER)))
                    .child(nav_svg(SVG_MENU, 17., ICON_MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail_open = true;
                        cx.notify();
                    })),
            );
        }
        // 标题栏空白/状态文字区域按住可拖动窗口；关闭按钮放在拖拽区之外，保证可点击
        // NiuDrop 品牌区单独留作点击彩蛋入口：连点 7 下填充 8 台虚拟设备。
        let brand = div()
            .id("brand-easter")
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .h_full()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.logo_click(cx);
            }))
            .child(nav_svg(SVG_AIRDROP, 16., TEXT_BODY))
            .child(
                div()
                    .flex_none()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("NiuDrop"),
            );
        let drag_area = div()
            .id("win-drag")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .flex_grow(1.)
            .h_full()
            .min_w_0()
            .window_control_area(WindowControlArea::Drag)
            .child(div().flex_none().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(0x279968)))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.5))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "已就绪 · {} · {}",
                        self.settings.device_name,
                        self.ip.map(|i| i.to_string()).unwrap_or_else(|| "无网络".into())
                    )),
            )
            .child(div().flex_grow(1.).h(px(1.)));
        row.child(brand).child(drag_area)
            .child(
                div()
                    .id("theme-toggle")
                    .flex_none()
                    .w(px(26.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(SURFACE_HOVER)))
                    .child(nav_svg(
                        if self.settings.dark_mode { SVG_SUN } else { SVG_MOON },
                        15.,
                        ICON_MUTED,
                    ))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.toggle_dark_mode(cx);
                    })),
            )
            .child(
                div()
                    .id("win-close")
                    .flex_none()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.request_close(cx);
                    }))
                    .child(nav_svg(SVG_CLOSE, 13., ICON_MUTED)),
            )
    }

    pub(crate) fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(56.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(6.))
            .pb(px(10.))
            .gap(px(6.))
            .bg(rgb(panel_bg()))
            .border_r_1()
            .border_color(rgb(SURFACE_SUBTLE))
            .child(
                div()
                    .id("rail-toggle")
                    .w(px(40.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(SURFACE_HOVER)))
                    .child(nav_svg(SVG_MENU, 18., ICON_MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail_open = false;
                        cx.notify();
                    })),
            )
            .child(div().w(px(26.)).h(px(1.)).bg(rgb(0xe6e6ec)).my(px(2.)))
            .child(rail_item(("h", 0), SVG_HOME, self.page == Page::Home, cx, Page::Home))
            .child(rail_item(("t", 1), SVG_TRANSFER, self.page == Page::Transfer, cx, Page::Transfer))
            .child(rail_item(("g", 2), SVG_SETTINGS, self.page == Page::General, cx, Page::General))
            .child(div().flex_grow(1.).h(px(1.)))
            .child(div().w(px(26.)).h(px(1.)).bg(rgb(0xe6e6ec)).mb(px(2.)))
            .child(rail_item(("a", 3), SVG_INFO, self.page == Page::About, cx, Page::About))
    }
}
