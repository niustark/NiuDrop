// SPDX-License-Identifier: Apache-2.0
//! 亮/暗色主题：界面代码仍按亮色设计值写色号，由 rgb() 在暗色模式下统一映射。

use std::sync::atomic::{AtomicBool, Ordering};

static DARK: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_dark(on: bool) {
    DARK.store(on, Ordering::Relaxed);
}

pub(crate) fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// 随主题切换的配色入口。
pub(crate) fn rgb(light: u32) -> gpui::Rgba {
    if !is_dark() {
        return gpui::rgb(light);
    }
    gpui::rgb(map_dark(light))
}

/// 不随主题变化的固定颜色（例如彩色底上的白字、开关滑块）。
pub(crate) fn fixed_rgb(hex: u32) -> gpui::Rgba {
    gpui::rgb(hex)
}

/// 弹窗遮罩：暗色模式下加深。
pub(crate) fn modal_overlay() -> gpui::Rgba {
    if is_dark() {
        gpui::rgba(0x00000099)
    } else {
        gpui::rgba(0x1b1b1f59)
    }
}

pub(crate) fn window_bg() -> u32 {
    if is_dark() { 0x141418 } else { 0xffffff }
}

pub(crate) fn panel_bg() -> u32 {
    if is_dark() { 0x1a1a1f } else { 0xffffff }
}

pub(crate) fn input_bg() -> u32 {
    if is_dark() { 0x17171c } else { 0xffffff }
}

pub(crate) fn primary_fill() -> u32 {
    if is_dark() { 0x3a3a46 } else { 0x2c2c33 }
}

/// 胶囊开关开启态：暗色下用低饱和墨绿，避免高亮绿色在深色卡片上过亮刺眼。
pub(crate) fn toggle_on() -> u32 {
    if is_dark() { 0x1b8a66 } else { 0x00c375 }
}

// 语义色板：界面代码优先引用这些常量，再交给 rgb() 做亮/暗色映射。
pub(crate) const TEXT_BODY: u32 = 0x3a3a40;
pub(crate) const TEXT_SOFT: u32 = 0x4a4a52;
pub(crate) const TEXT_SECONDARY: u32 = 0x5a5a62;
pub(crate) const TEXT_SECONDARY_ALT: u32 = 0x5a5a66;
pub(crate) const TEXT_MUTED: u32 = 0x6b6b73;
pub(crate) const ICON_MUTED: u32 = 0x6f6f77;
pub(crate) const SUCCESS: u32 = 0x2f8f6b;
pub(crate) const SUCCESS_BRIGHT: u32 = 0x5ed6a6;
pub(crate) const SUCCESS_BG: u32 = 0xeaf6f0;
pub(crate) const SURFACE_HOVER: u32 = 0xf0f0f2;
pub(crate) const SURFACE_SOFT: u32 = 0xf7f7f9;
pub(crate) const SURFACE_NEUTRAL: u32 = 0xf1f1f5;
pub(crate) const SURFACE_SUBTLE: u32 = 0xf3f3f5;
pub(crate) const BORDER_SUBTLE: u32 = 0xdedee3;
pub(crate) const LINK: u32 = 0x1a73e8;
pub(crate) const DANGER: u32 = 0xc0392b;

fn map_dark(light: u32) -> u32 {
    match light {
        // 表面、卡片、输入框
        0xffffff => 0x1f1f25,
        0xfafafb => 0x1c1c22,
        0xf7f7f9 => 0x202026,
        0xf7f7f8 => 0x23232a,
        0xf5f5f7 => 0x2a2a32,
        0xf4f4f6 => 0x25252c,
        0xf3f3f5 => 0x2a2a32,
        0xf3f3f6 => 0x282830,
        0xf2f2f4 => 0x24242b,
        0xf1f1f5 => 0x27272e,
        0xf1f1f4 => 0x2b2b33,
        0xf0f0f2 => 0x2b2b33,
        0xf0f8f4 => 0x1c3329,
        // 分隔线、描边、悬停态
        0xededf0 => 0x33333c,
        0xececef => 0x32323a,
        0xececee => 0x34343d,
        0xeaeaee => 0x2f2f38,
        0xe9e9ee => 0x35353e,
        0xe8e8ee => 0x2e2e36,
        0xe8e8ec => 0x2e2e36,
        0xe7e7ec => 0x30303a,
        0xe6e6ec => 0x35353e,
        0xe6e6ea => 0x3b3b46,
        0xe5e5ea => 0x33333c,
        0xe3e3e8 => 0x32323b,
        0xe2e2e7 => 0x35353e,
        0xe2e2e6 => 0x363640,
        0xe1e1e6 => 0x34343e,
        0xdedee3 => 0x3d3d48,
        0xdcdce2 => 0x363640,
        0xd9d9d9 => 0x4c4c58,
        0xd7d7dc => 0x3f3f4a,
        0xd4d4dc => 0x3f3f4a,
        0xd0d0d6 => 0x474753,
        0xeaf6f0 => 0x1b382b,
        0xd8f3e6 => 0x1c4535,
        0xcfe6da => 0x2f5a49,
        // 文字、图标
        0x1b1b1f => 0xececf2,
        0x2c2c33 => 0xdcdce6,
        0x3a3a40 => 0xd4d4de,
        0x3f3f44 => 0xc8c8d2,
        0x4a4a52 => 0xb8b8c4,
        0x5a5a62 => 0xa8a8b5,
        0x5a5a66 => 0xa8a8b5,
        0x6b6b73 => 0xa0a0ad,
        0x6f6f77 => 0xa4a4b0,
        0x8a8a92 => 0x8f8f9c,
        0x8b8b93 => 0x9a9aa6,
        0x9a9aa2 => 0x8f8f9c,
        0xa0a0a8 => 0x7f7f8c,
        0xaeacb5 => 0x62626f,
        // 语义强调色：暗底上适当提亮
        0x2f8f6b => 0x5ed6a6,
        0x2a8a8a => 0x6ad6d6,
        0x1a73e8 => 0x6ba9ff,
        0xc0392b | 0xc03b3b => 0xff7b72,
        0xb45309 => 0xf0a35b,
        0x7fd3b0 => 0x3f8f70,
        other => other,
    }
}