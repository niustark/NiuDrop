// SPDX-License-Identifier: Apache-2.0
//! 拖拽文件到屏幕边缘时出现的悬浮投递窗。

use gpui::prelude::*;
use gpui::{div, px, relative, rgb, Context, ExternalPaths, IntoElement, Render, Window};
use std::time::Duration;
use crate::{
    CHARCOAL, FG, FLOAT_H, FLOAT_W, MUTED, NiuDrop, SOFT, WHITE,
};

/// 传输完成（100%）后在悬浮窗停留的时长，随后进入淡出
const FADE_HOLD: Duration = Duration::from_millis(1000);
/// 淡出持续时间
const FADE_DURATION: Duration = Duration::from_millis(320);

/// 进度条填充比例；显示四舍五入到 100% 时直接画满，避免文字 100% 条还差一截
fn bar_frac(done: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let frac = (done as f64 / total as f64).clamp(0.0, 1.0);
    if frac * 100.0 >= 99.5 {
        1.0
    } else {
        frac as f32
    }
}

/// 传输进度一行文案：百分比 · 已传/总量 · 速度 · 剩余时间
fn progress_meta(done: u64, total: u64, speed: f64) -> String {
    if total == 0 {
        return "准备中…".to_string();
    }
    let pct = (done as f32 / total as f32).clamp(0.0, 1.0) * 100.0;
    let eta = if speed > 1024.0 && total > done {
        let secs = (total - done) as f64 / speed;
        if secs < 60.0 {
            format!("{:.0} 秒", secs.max(1.0))
        } else if secs < 3600.0 {
            format!("{} 分 {:02} 秒", (secs / 60.0) as u64, (secs % 60.0) as u64)
        } else {
            format!(
                "{} 时 {:02} 分",
                (secs / 3600.0) as u64,
                ((secs % 3600.0) / 60.0) as u64
            )
        }
    } else {
        "--".to_string()
    };
    format!(
        "{:.0}% · {:.1}/{:.1} MB · {:.1} MB/s · 剩余 {}",
        pct,
        done as f64 / 1048576.0,
        total as f64 / 1048576.0,
        speed / 1048576.0,
        eta
    )
}

#[derive(Clone)]
pub(crate) enum FadeSnap {
    Send {
        peer: String,
        done: u64,
        total: u64,
        speed: f64,
        asking: bool,
        queued: usize,
    },
    Recv {
        sender: String,
        done: u64,
        total: u64,
        speed: f64,
        state: u8,
        queued: usize,
    },
}

impl FadeSnap {
    pub(crate) fn total(&self) -> u64 {
        match self {
            Self::Send { total, .. } | Self::Recv { total, .. } => *total,
        }
    }

    fn complete(&self) -> bool {
        match self {
            Self::Send { done, total, asking, .. } => {
                !*asking && *total > 0 && done.saturating_mul(100) >= total.saturating_mul(99)
            }
            Self::Recv { done, total, state, .. } => {
                *state >= 1 && *total > 0 && done.saturating_mul(100) >= total.saturating_mul(99)
            }
        }
    }
}

pub(crate) struct FloatView {
    app: gpui::Entity<NiuDrop>,
    hwnd: isize,
    shown: bool,
    shown_edge: String,
    hold_since: Option<std::time::Instant>,
    /// 最近一次渲染用的传输快照：传输结束后仍需展示 100% 并淡出
    snap: Option<FadeSnap>,
    /// 首次到达 100% 的时刻
    done_at: Option<std::time::Instant>,
    /// 当前整体透明度（仅淡出阶段 < 1）
    fade_alpha: f32,
    /// 最近一次已消费的传输完成序号
    handled_done_seq: u64,
}

impl FloatView {
    pub(crate) fn is_shown(&self) -> bool {
        self.shown
    }

    pub(crate) fn new(app: gpui::Entity<NiuDrop>, hwnd: isize, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if weak.update(cx, |v, cx| v.poll(cx)).is_err() {
                break;
            }
        })
        .detach();
        // 等首帧真正呈现后再移出屏幕，避免 GPUI 窗口从未在屏幕内绘制过导致空白
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let _ = weak.update(cx, |v, _cx| {
                if !v.shown {
                    winfloat::hide(v.hwnd);
                }
            });
        })
        .detach();
        Self {
            app,
            hwnd,
            shown: false,
            shown_edge: String::new(),
            hold_since: None,
            snap: None,
            done_at: None,
            fade_alpha: 1.0,
            handled_done_seq: 0,
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.hwnd == 0 {
            return;
        }
        let (enabled, edge, live_snap, previewing, done_seq, last_done) = {
            let a = self.app.read(cx);
            let snap = if a.send_active {
                Some(FadeSnap::Send {
                    peer: a.send_peer.clone(),
                    done: a.send_done,
                    total: a.send_total,
                    speed: a.send_speed,
                    asking: a.send_asking,
                    queued: a.send_queue.len(),
                })
            } else if let Some(i) = a.incoming.as_ref() {
                Some(FadeSnap::Recv {
                    sender: i.sender.clone(),
                    done: i.done,
                    total: i.total,
                    speed: i.speed,
                    state: i.state,
                    queued: a.send_queue.len(),
                })
            } else {
                None
            };
            (
                a.settings.drag_float,
                a.settings.dock_edge.clone(),
                snap,
                a.float_preview_at
                    .map(|t| t.elapsed() < Duration::from_millis(1600))
                    .unwrap_or(false),
                a.float_done_seq,
                a.last_float_done.clone(),
            )
        };
        let mut snap = live_snap;
        let mut just_done_at = None;
        if snap.is_some() {
            // 正在传输：同时把当前完成序号记为已消费，避免结束后重复补显
            self.handled_done_seq = done_seq;
        } else if done_seq != self.handled_done_seq {
            self.handled_done_seq = done_seq;
            if let Some((done_snap, at)) = last_done
                && at.elapsed() < FADE_HOLD + FADE_DURATION
            {
                snap = Some(done_snap);
                just_done_at = Some(at);
            }
        }
        let transfer = snap.is_some();
        crate::edge_drop::sync(enabled, &edge);
        let dropped = crate::edge_drop::take_dropped_files();
        if !dropped.is_empty() {
            let app = self.app.clone();
            app.update(cx, |app, cx| app.send_dropped_files(dropped, cx));
        }
        if transfer {
            self.hold_since = None;
            let complete = snap.as_ref().is_some_and(FadeSnap::complete);
            self.snap = snap;
            if let Some(at) = just_done_at {
                self.done_at = Some(at);
            } else if complete {
                self.done_at.get_or_insert_with(std::time::Instant::now);
            } else {
                self.done_at = None;
            }
            self.fade_alpha = 1.0;
            if !self.shown || self.shown_edge != edge || !winfloat::on_screen(self.hwnd) {
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                self.shown = true;
                self.shown_edge = edge;
            }
            // 进度、速度和排队提示都在主应用里更新，悬浮窗需要跟着刷新
            cx.notify();
            return;
        }
        // 传输结束：若停在 100%，先停留 1 秒再淡出，避免瞬间闪没
        if self.shown && self.done_at.is_some() && self.snap.as_ref().is_some_and(FadeSnap::complete) {
            let elapsed = self.done_at.map(|t| t.elapsed()).unwrap_or_default();
            if elapsed < FADE_HOLD {
                cx.notify();
                return;
            }
            let fade = elapsed.saturating_sub(FADE_HOLD);
            if fade < FADE_DURATION {
                let t = fade.as_secs_f32() / FADE_DURATION.as_secs_f32();
                self.fade_alpha = (1.0 - t).clamp(0.0, 1.0);
                cx.notify();
                return;
            }
            winfloat::hide(self.hwnd);
            self.shown = false;
            self.shown_edge.clear();
            self.done_at = None;
            self.snap = None;
            self.fade_alpha = 1.0;
            return;
        }
        // 没有完整收尾的传输（取消/失败）直接收起
        self.done_at = None;
        self.snap = None;
        self.fade_alpha = 1.0;
        if !enabled && !transfer {
            if self.shown {
                winfloat::hide(self.hwnd);
                self.shown = false;
                self.shown_edge.clear();
            }
            self.hold_since = None;
            return;
        }
        if previewing {
            self.hold_since = None;
            if !self.shown || self.shown_edge != edge || !winfloat::on_screen(self.hwnd) {
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                self.shown = true;
                self.shown_edge = edge;
                cx.notify();
            }
            return;
        }
        if crate::edge_drop::is_file_drag_active() || std::env::var_os("NIUDROP_FLOAT_DEMO").is_some() {
            let since = *self.hold_since.get_or_insert_with(std::time::Instant::now);
            if !self.shown || self.shown_edge != edge {
                if since.elapsed() >= Duration::from_millis(280) {
                    winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                    self.shown = true;
                    self.shown_edge = edge;
                    cx.notify();
                }
            } else if !winfloat::on_screen(self.hwnd) {
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                cx.notify();
            } else if !winfloat::cursor_on_window_monitor(self.hwnd) {
                // 拖着文件跨到另一块屏幕时，悬浮窗跟随到当前光标所在屏幕
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                cx.notify();
            }
        } else {
            self.hold_since = None;
            if self.shown {
                winfloat::hide(self.hwnd);
                self.shown = false;
                self.shown_edge.clear();
            }
        }
    }
}

impl Render for FloatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hwnd == 0 {
            if let Some(raw) = winfloat::hwnd_of(window) {
                self.hwnd = raw;
                winfloat::setup(raw);
            }
        }
        let (n, has_defaults, mut transfer, mut asking, mut peer, mut done, mut total, mut speed, mut incoming, mut queued) = {
            let a = self.app.read(cx);
            (
                a.peers.len(),
                !a.settings.default_devices.is_empty(),
                a.send_active,
                a.send_asking,
                a.send_peer.clone(),
                a.send_done,
                a.send_total,
                a.send_speed,
                a.incoming.as_ref().map(|i| {
                    (i.sender.clone(), i.done, i.total, i.speed, i.state)
                }),
                a.send_queue.len(),
            )
        };
        if let Some(s) = &self.snap {
            match s {
                FadeSnap::Send { peer: p, done: d, total: t, speed: sp, asking: a, queued: q } => {
                    transfer = true;
                    asking = *a;
                    peer = p.clone();
                    done = *d;
                    total = *t;
                    speed = *sp;
                    incoming = None;
                    queued = *q;
                }
                FadeSnap::Recv { sender, done: d, total: t, speed: sp, state, queued: q } => {
                    transfer = false;
                    incoming = Some((sender.clone(), *d, *t, *sp, *state));
                    queued = *q;
                }
            }
        }
        let title = if has_defaults {
            "拖到这里，直接发给默认设备".to_string()
        } else {
            "拖到这里，发送到附近设备".to_string()
        };
        let title_hint = if has_defaults {
            Some("（默认设备离线时改发第一个在线设备）")
        } else {
            None
        };
        let mut card = div()
            .id("niudrop-float")
            .flex()
            .flex_row()
            .items_center()
            .size_full()
            .gap(px(14.))
            .px(px(24.))
            .bg(rgb(WHITE))
            .rounded(px(26.))
            .border_1()
            .border_color(rgb(0xd4d4dc))
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(FG))
            .opacity(self.fade_alpha)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    winfloat::begin_drag(this.hwnd);
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    let app = this.app.clone();
                    app.update(cx, |app, cx| app.cancel_active_transfer(cx));
                }),
            )
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                let app = this.app.clone();
                app.update(cx, |app, cx| app.send_dropped_files(files, cx));
            }));
        let queue_pill = move |n: usize| {
            div()
                .flex_none()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(10.))
                .bg(rgb(0x1b1b1f))
                .text_color(rgb(WHITE))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(format!("已排队 {n} 个任务"))
        };
        if transfer {
            let frac = bar_frac(done, total);
            let send_title = if asking {
                if peer.trim().is_empty() {
                    "等待对方确认…".to_string()
                } else {
                    format!("正在发送到 {}", peer)
                }
            } else if peer.trim().is_empty() {
                "正在发送…".to_string()
            } else {
                format!("正在发送到 {}", peer)
            };
            let meta = if asking {
                "等待对方在手机上确认…".to_string()
            } else {
                progress_meta(done, total, speed)
            };
            card = card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(56.))
                        .h(px(56.))
                        .rounded_full()
                        .bg(rgb(0xf1f1f5))
                        .child(
                            div()
                                .text_size(px(26.))
                                .text_color(rgb(0x5a5a66))
                                .child("↑"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_w_0()
                        .gap(px(7.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .overflow_hidden()
                                .truncate()
                                .child(send_title),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(8.))
                                .rounded_full()
                                .bg(rgb(0xe8e8ee))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(frac))
                                        .rounded_full()
                                        .bg(rgb(0x5ed6a6)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(MUTED))
                                .overflow_hidden()
                                .truncate()
                                .child(meta),
                        ),
                );
            if queued > 0 {
                card = card.child(queue_pill(queued));
            }
            return card;
        }
        if let Some((sender, done, total, speed, state)) = incoming {
            let frac = bar_frac(done, total);
            let who = if sender.trim().is_empty() {
                "手机".to_string()
            } else {
                sender
            };
            let recv_title = if state == 0 {
                "手机正在推送文件…".to_string()
            } else {
                format!("正在接收来自 {} 的文件", who)
            };
            let meta = if state == 0 {
                "等待确认接收…".to_string()
            } else {
                progress_meta(done, total, speed)
            };
            card = card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(56.))
                        .h(px(56.))
                        .rounded_full()
                        .bg(rgb(0xf1f1f5))
                        .child(
                            div()
                                .text_size(px(26.))
                                .text_color(rgb(0x5a5a66))
                                .child("↓"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_w_0()
                        .gap(px(7.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .overflow_hidden()
                                .truncate()
                                .child(recv_title),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(8.))
                                .rounded_full()
                                .bg(rgb(0xe8e8ee))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(frac))
                                        .rounded_full()
                                        .bg(rgb(0x5ed6a6)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(MUTED))
                                .overflow_hidden()
                                .truncate()
                                .child(meta),
                        ),
                );
            if queued > 0 {
                card = card.child(queue_pill(queued));
            }
            return card;
        }
        card.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(56.))
                .h(px(56.))
                .child(crate::icons::nav_svg(
                    crate::icons::SVG_AIRDROP,
                    30.,
                    0x3a3a40,
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .flex_grow(1.)
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(17.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .child(title),
                )
                .when_some(title_hint, |d, hint| {
                    d.child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(0x5a5a66))
                            .whitespace_nowrap()
                            .child(hint),
                    )
                })
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(MUTED))
                        .whitespace_nowrap()
                        .child("松手即可通过 Wi-Fi 直传到设备"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(11.))
                .py(px(6.))
                .rounded_full()
                .bg(rgb(SOFT))
                .border_1()
                .border_color(rgb(0xe2e2e7))
                .child(div().w(px(9.)).h(px(9.)).rounded_full().bg(rgb(CHARCOAL)))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(0x3a3a40))
                        .child(format!("{n} 台在线")),
                ),
        )
    }
}

/// 创建悬浮投递框：首个窗口按初始位置显示一帧，随后立即移到屏幕外隐藏，
/// 需要时（拖拽文件、传输、设置页预览）由 FloatView 的轮询重新显示。
pub(crate) fn open_float_window(main_entity: gpui::Entity<NiuDrop>, cx: &mut gpui::App) {
    let (mx, my) = winfloat::initial_main_pos();
    let fb = gpui::Bounds::new(
        gpui::point(px(mx), px(my)),
        gpui::size(px(FLOAT_W), px(FLOAT_H)),
    );
    cx.open_window(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(fb)),
            display_id: crate::dock::initial_display_id(None),
            titlebar: None,
            kind: gpui::WindowKind::PopUp,
            focus: false,
            is_minimizable: false,
            is_resizable: false,
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        move |window, cx| {
            let hwnd = winfloat::hwnd_of(window).unwrap_or(0);
            if hwnd != 0 {
                winfloat::setup(hwnd);
                #[cfg(windows)]
                {
                    crate::tray::set_float(hwnd);
                    let main_h = crate::tray::main_hwnd();
                    if main_h != 0 {
                        winfloat::place_behind(hwnd, main_h);
                    }
                }
            }
            let view = cx.new(|cx| FloatView::new(main_entity.clone(), hwnd, cx));
            let view_for_hide = view.clone();
            window.on_next_frame(move |window, cx| {
                let shown = view_for_hide.read(cx).is_shown();
                if !shown && let Some(h) = winfloat::hwnd_of(window) {
                    winfloat::hide(h);
                }
            });
            view
        },
    )
    .detach_and_log_err(cx);
}

#[cfg(windows)]
pub(crate) mod winfloat {
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
    };

    /// 窗口当前是否确实在某个显示器工作区内可见（防止逻辑上 shown 但实际被移出屏幕/隐藏）
    pub fn on_screen(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        unsafe {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowRect, IsWindowVisible,
            };
            let hw = hwnd as HWND;
            if IsWindowVisible(hw) == 0 {
                return false;
            }
            let mut rc: RECT = std::mem::zeroed();
            if GetWindowRect(hw, &mut rc) == 0 {
                return false;
            }
            let mon = windows_sys::Win32::Graphics::Gdi::MonitorFromWindow(
                hw,
                MONITOR_DEFAULTTONEAREST,
            );
            let Some((work, _)) = crate::monitor_work_area(mon) else {
                return false;
            };
            rc.right > work.left
                && rc.left < work.right
                && rc.bottom > work.top
                && rc.top < work.bottom
        }
    }

    pub fn hwnd_of(window: &gpui::Window) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return None;
        };
        Some(h.hwnd.get() as isize)
    }

    /// 读当前窗口的实际位置与尺寸，延迟做一次「宽 +1px → 原尺寸」轻推。
    /// 仅触发 WM_SIZE 让 GPUI 重新同步布局，不改位置，也不强行覆盖其他屏幕后的新尺寸。
    fn nudge_relayout_async(hwnd: isize, delay_ms: u64) {
        std::thread::spawn(move || unsafe {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOMOVE};
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            let mut rc: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd as HWND, &mut rc) == 0 {
                return;
            }
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);
            SetWindowPos(
                hwnd as HWND,
                HWND_TOPMOST,
                0,
                0,
                w + 1,
                h,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
            SetWindowPos(
                hwnd as HWND,
                HWND_TOPMOST,
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        });
    }

    /// 光标当前是否和悬浮窗在同一显示器（文件跨屏拖动时用来让悬浮窗跟随到新屏幕）。
    pub fn cursor_on_window_monitor(hwnd: isize) -> bool {
        use windows_sys::Win32::Graphics::Gdi::{
            MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow,
        };
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) == 0 {
                return true;
            }
            let cursor_mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let win_mon = MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST);
            cursor_mon.is_null() || cursor_mon == win_mon
        }
    }

    /// 按物理像素精确摆放悬浮窗。跨不同缩放比例的显示器时，系统/GPUI 的 WM_DPICHANGED
    /// 可能再次缩放一次窗口，这里核对实际尺寸后在目标屏上补一次精确设置，保证逻辑 500×100。
    fn place_exact(
        hwnd: isize,
        after: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        flags: u32,
    ) {
        unsafe {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetWindowPos};
            let hw = hwnd as HWND;
            SetWindowPos(hw, after, x, y, w, h, flags);
            let mut rc: RECT = std::mem::zeroed();
            let ok = GetWindowRect(hw, &mut rc) != 0;
            if !ok || (rc.right - rc.left) != w || (rc.bottom - rc.top) != h {
                SetWindowPos(hw, after, x, y, w, h, flags);
            }
        }
    }

    pub fn setup(hwnd: isize) {
        // 去掉系统给弹出窗口加的标题栏/边框（否则悬浮窗会出现两层边），保留可绘制内容
        unsafe {
            use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowLongW, GetWindowRect, SetWindowLongW, SetWindowPos, GWL_STYLE,
                SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
                WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_POPUP, WS_THICKFRAME,
            };
            let hw = hwnd as HWND;
            let style = GetWindowLongW(hw, GWL_STYLE) as u32;
            let new_style = (style
                & !(WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME))
                | WS_POPUP;
            SetWindowLongW(hw, GWL_STYLE, new_style as i32);
            SetWindowPos(
                hw,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            // 初始帧也按当前显示器 DPI 使用正确物理尺寸，避免首帧闪现过大的悬浮窗
            let mon = MonitorFromWindow(hw, MONITOR_DEFAULTTONEAREST);
            if let Some((work, scale)) = crate::monitor_work_area(mon) {
                let work_w = (work.right - work.left).max(1);
                let work_h = (work.bottom - work.top).max(1);
                let w = ((crate::FLOAT_W * scale).round() as i32).clamp(1, work_w);
                let h = ((crate::FLOAT_H * scale).round() as i32).clamp(1, work_h);
                let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                if GetWindowRect(hw, &mut rc) != 0 {
                    let x = rc.left.clamp(work.left, (work.right - w).max(work.left));
                    let y = rc.top.clamp(work.top, (work.bottom - h).max(work.top));
                    place_exact(hwnd, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    }

    pub fn place_behind(hwnd: isize, other: isize) {
        unsafe {
            SetWindowPos(
                hwnd as HWND,
                other as HWND,
                0,
                0,
                0,
                0,
                0x0001 | 0x0002 | SWP_NOACTIVATE,
            );
        }
    }

    /// 按住悬浮窗拖动：直接跟随鼠标移动窗口，不改动停靠边设置
    pub fn begin_drag(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
            use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
            let mut p = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut p) == 0 {
                return;
            }
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(hwnd as HWND, &mut rc) == 0 {
                return;
            }
            let ox = p.x - rc.left;
            let oy = p.y - rc.top;
            let mut last_mon = MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST);
            loop {
                if (GetAsyncKeyState(1) as u16 & 0x8000) == 0 {
                    break;
                }
                if GetCursorPos(&mut p) == 0 {
                    break;
                }
                SetWindowPos(
                    hwnd as HWND,
                    HWND_TOPMOST,
                    p.x - ox,
                    p.y - oy,
                    0,
                    0,
                    0x0001 | SWP_NOACTIVATE,
                );
                // 跨到不同 DPI 显示器时，系统会调整窗口物理尺寸；轻推一次让 GPUI 重新同步布局
                let mon = MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST);
                if mon != last_mon {
                    last_mon = mon;
                    nudge_relayout_async(hwnd, 60);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
        }
    }

    pub fn hide(hwnd: isize) {
        unsafe {
            // 不用 ShowWindow(SW_HIDE)：GPUI 窗口重新显示后不会重绘内容，改成移到屏幕外
            SetWindowPos(
                hwnd as HWND,
                std::ptr::null_mut(),
                -10000,
                -10000,
                0,
                0,
                0x0001 | SWP_NOACTIVATE | 0x0004,
            );
        }
    }

    /// 主窗口没有可用显示器信息时的兜底初始位置：放在鼠标所在显示器工作区正中间
    pub fn initial_main_pos() -> (f32, f32) {
        unsafe {
            let mut cursor = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut cursor);
            let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let Some((work, scale)) = crate::monitor_work_area(mon) else {
                return (100.0, 100.0);
            };
            let work_l = work.left as f32 / scale;
            let work_t = work.top as f32 / scale;
            let work_w = (work.right - work.left) as f32 / scale;
            let work_h = (work.bottom - work.top) as f32 / scale;
            let x = work_l + ((work_w - crate::dock::MAIN_W) / 2.0).max(0.0);
            let y = work_t + ((work_h - crate::dock::MAIN_H) / 2.0).max(0.0);
            (x, y)
        }
    }

    pub fn show(hwnd: isize, edge: &str, w_log: f32, h_log: f32) {
        unsafe {
            // 跟随鼠标所在显示器（支持多屏 / 不同分辨率与缩放），避免固定在主屏尺寸导致副屏显示不全
            let mut cursor = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut cursor);
            let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let Some((work, scale)) = crate::monitor_work_area(mon) else {
                return;
            };
            if work.right <= work.left || work.bottom <= work.top {
                return;
            }
            let area_w = work.right - work.left;
            let area_h = work.bottom - work.top;
            let w = ((w_log * scale).round() as i32).min(area_w);
            let h = ((h_log * scale).round() as i32).min(area_h);
            let gap = (24.0 * scale).round() as i32;
            let cx_ = work.left + (area_w - w) / 2;
            let cy = work.top + (area_h - h) / 2;
            let (mut x, mut y) = match edge {
                "left" => (work.left + gap, cy),
                "top" => (cx_, work.top + gap),
                "bottom" => (work.right - gap - w, work.bottom - gap - h),
                _ => (work.right - gap - w, cy),
            };
            // 兜底：无论屏幕多小、停靠边距多大，都保证窗口完整落在当前显示器工作区内
            let max_x = (work.right - w).max(work.left);
            let max_y = (work.bottom - h).max(work.top);
            x = x.clamp(work.left, max_x);
            y = y.clamp(work.top, max_y);
            // 透明窗口 + GPU 圆角（不再用 SetWindowRgn 1 位裁剪，避免圆角锯齿）
            place_exact(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            // 高 DPI 下 GPUI 的绘制区不会同步跟上首次显示/跨屏后的物理尺寸；
            // 延迟做一次「宽 +1px → 原尺寸」轻推，让事件循环先处理尺寸变化，再通过 WM_SIZE 重新同步布局。
            nudge_relayout_async(hwnd, 60);
            // 通知 GPUI 强制重绘一帧，避免显示后只有空白底
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                hwnd as HWND,
                0x0404,
                0,
                0,
            );
        }
    }

    }

#[cfg(not(windows))]
pub(crate) mod winfloat {
    pub fn on_screen(_hwnd: isize) -> bool {
        false
    }
    pub fn hwnd_of(_window: &gpui::Window) -> Option<isize> {
        None
    }
    pub fn setup(_hwnd: isize) {}
    pub fn place_behind(_hwnd: isize, _other: isize) {}
    pub fn hide(_hwnd: isize) {}
    pub fn begin_drag(_hwnd: isize) {}
    pub fn show(_hwnd: isize, _edge: &str, _w: f32, _h: f32) {}
    pub fn initial_main_pos() -> (f32, f32) {
        (100.0, 100.0)
    }
    pub fn is_dragging() -> bool {
        false
    }
}

