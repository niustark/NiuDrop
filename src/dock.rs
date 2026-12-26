// SPDX-License-Identifier: Apache-2.0
//! 主窗口停靠、尺寸/位置记忆与显示器工作区计算（Win32 物理像素）。

use gpui::Window;

#[cfg(windows)]
static MAIN_OLD_WNDPROC: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

/// 可见客户区四周 6 逻辑像素设为缩放热区。
/// GPUI 的 PopUp 窗口默认只有系统外框能缩放，而外框在无边框窗口里是不可见的，
/// 用户几乎抓不到；这里把热区挪到可见内容边缘（四边+四角）。
#[cfg(windows)]
unsafe fn main_edge_hit_test(
    hwnd: windows_sys::Win32::Foundation::HWND,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> Option<windows_sys::Win32::Foundation::LRESULT> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
        HTTOPRIGHT,
    };
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    let (cr, org, dpi) = unsafe {
        let mut cr: RECT = std::mem::zeroed();
        let mut org = POINT { x: 0, y: 0 };
        if GetClientRect(hwnd, &mut cr) == 0 || ClientToScreen(hwnd, &mut org) == 0 {
            return None;
        }
        (cr, org, GetDpiForWindow(hwnd))
    };
    let (left, top) = (org.x, org.y);
    let (right, bottom) = (org.x + cr.right, org.y + cr.bottom);
    // 鼠标在系统非客户边框上时交给 DefWindowProc 处理，只拦截可见客户区内的近边位置
    if x < left || x >= right || y < top || y >= bottom {
        return None;
    }
    let edge = if dpi == 0 {
        6
    } else {
        ((6.0 * dpi as f32 / 96.0).round() as i32).max(4)
    };
    let l = x < left + edge;
    let r = x >= right - edge;
    let t = y < top + edge;
    let b = y >= bottom - edge;
    let code = match (l, r, t, b) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, _, _, _) => HTLEFT,
        (_, true, _, _) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ => return None,
    };
    Some(code as windows_sys::Win32::Foundation::LRESULT)
}

#[cfg(windows)]
unsafe extern "system" fn main_wnd_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CallWindowProcW, WM_NCHITTEST, WNDPROC};
    let old = MAIN_OLD_WNDPROC.load(Ordering::SeqCst);
    if old == 0 {
        return 0;
    }
    unsafe {
        let old_proc: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
        if msg == WM_NCHITTEST {
            if let Some(code) = main_edge_hit_test(hwnd, lparam) {
                return code;
            }
        }
        CallWindowProcW(old_proc, hwnd, msg, wparam, lparam)
    }
}

/// 主窗口默认内容尺寸与最小尺寸（逻辑像素）
pub(crate) const MAIN_W: f32 = 720.0;
pub(crate) const MAIN_H: f32 = 720.0;
pub(crate) const MAIN_MIN_W: f32 = 452.0;
pub(crate) const MAIN_MIN_H: f32 = 540.0;

// ---- 每块显示器独立记忆上次的窗口几何（位置 + 逻辑客户区尺寸） ----
// 以显示器设备名为键，存到 data/screen_layouts.json；
// 尺寸统一按逻辑像素保存，跨屏幕或修改系统缩放后按当前屏幕 DPI 重新放大，避免窗口越开越小。
#[cfg(windows)]
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize, Debug)]
pub(crate) struct ScreenLayout {
    x: i32,
    y: i32,
    /// 逻辑客户区宽度
    cw: i32,
    /// 逻辑客户区高度
    ch: i32,
}
#[cfg(windows)]
type ScreenLayouts = std::collections::BTreeMap<String, ScreenLayout>;
#[cfg(windows)]
static SCREEN_LAYOUTS: std::sync::OnceLock<std::sync::Mutex<ScreenLayouts>> =
    std::sync::OnceLock::new();

#[cfg(windows)]
fn screen_layouts_path() -> std::path::PathBuf {
    crate::data_dir().join("screen_layouts.json")
}

#[cfg(windows)]
fn screen_layouts_cell() -> &'static std::sync::Mutex<ScreenLayouts> {
    SCREEN_LAYOUTS.get_or_init(|| {
        // 只接受新格式对象 { x, y, cw, ch }；旧版数组型物理矩形不参与恢复，
        // 避免把旧的物理宽高当成逻辑宽高导致窗口越开越小。
        let mut map = ScreenLayouts::new();
        if let Some(obj) = std::fs::read_to_string(screen_layouts_path())
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
        {
            for (key, val) in obj {
                let Some(o) = val.as_object() else { continue };
                let num = |name: &str| o.get(name).and_then(|v| v.as_i64()).map(|n| n as i32);
                if let (Some(x), Some(y), Some(cw), Some(ch)) =
                    (num("x"), num("y"), num("cw"), num("ch"))
                {
                    if cw >= 200 && ch >= 200 && cw <= 4000 && ch <= 4000 {
                        // 旧版默认逻辑尺寸 480×720 视为「未记忆」：升级后按新默认 720×720 居中打开一次
                        if cw == 480 && ch == 720 {
                            continue;
                        }
                        map.insert(key, ScreenLayout { x, y, cw, ch });
                    }
                }
            }
        }
        std::sync::Mutex::new(map)
    })
}

#[cfg(windows)]
fn write_screen_layouts(map: &ScreenLayouts) {
    if let Ok(text) = serde_json::to_string_pretty(map) {
        let path = screen_layouts_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }
}

/// 指定显示器的稳定标识（设备名，例如 `\\.\DISPLAY1`）。
#[cfg(windows)]
pub(crate) fn monitor_key(mon: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Option<String> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFOEXW};
    if mon.is_null() {
        return None;
    }
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(mon, &mut info.monitorInfo) == 0 {
            return None;
        }
        let n = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..n]);
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(windows)]
fn monitor_key_for_rect(rect: [i32; 4]) -> Option<String> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let pt = POINT {
        x: rect[0].saturating_add(rect[2] / 2),
        y: rect[1].saturating_add(rect[3] / 2),
    };
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    monitor_key(mon)
}

/// 读取窗口客户区相对外框的内缩，并按目标显示器的 DPI 缩放换算（物理像素）。
#[cfg(windows)]
fn insets_for_scale(
    hwnd: windows_sys::Win32::Foundation::HWND,
    target_scale: f32,
) -> (i32, i32, i32, i32) {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    let (fl, ft, fr, fb) = client_insets(hwnd);
    let cur_mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let cur_scale = monitor_work_area(cur_mon)
        .map(|(_, s)| s)
        .unwrap_or(target_scale);
    let k = if cur_scale > 0.0 {
        target_scale / cur_scale
    } else {
        1.0
    };
    (
        (fl as f32 * k).round() as i32,
        (ft as f32 * k).round() as i32,
        (fr as f32 * k).round() as i32,
        (fb as f32 * k).round() as i32,
    )
}

/// 记录窗口在所在显示器上的位置与逻辑客户区尺寸（不立即落盘，拖动过程中可高频调用）。
#[cfg(windows)]
pub(crate) fn remember_window_layout_hwnd(
    hwnd: windows_sys::Win32::Foundation::HWND,
    rect: [i32; 4],
) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    if hwnd.is_null() || rect[2] < 200 || rect[3] < 200 {
        return;
    }
    let Some(key) = monitor_key_for_rect(rect) else {
        return;
    };
    let pt = POINT {
        x: rect[0].saturating_add(rect[2] / 2),
        y: rect[1].saturating_add(rect[3] / 2),
    };
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let Some((_, scale)) = monitor_work_area(mon) else {
        return;
    };
    unsafe {
        let mut cr: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut cr) == 0 {
            return;
        }
        let cw = ((cr.right - cr.left) as f32 / scale)
            .round()
            .max(MAIN_MIN_W.round()) as i32;
        let ch = ((cr.bottom - cr.top) as f32 / scale)
            .round()
            .max(MAIN_MIN_H.round()) as i32;
        if let Ok(mut map) = screen_layouts_cell().lock() {
            map.insert(
                key,
                ScreenLayout {
                    x: rect[0],
                    y: rect[1],
                    cw,
                    ch,
                },
            );
        }
    }
}

#[cfg(windows)]
pub(crate) fn remember_window_layout(window: &Window, rect: [i32; 4]) {
    if let Some(hwnd) = hwnd_of_window(window) {
        remember_window_layout_hwnd(hwnd, rect);
    }
}

/// 把内存里的每屏几何写回 data/screen_layouts.json。
#[cfg(windows)]
pub(crate) fn persist_screen_layouts() {
    if let Ok(map) = screen_layouts_cell().lock() {
        write_screen_layouts(&map);
    }
}

#[cfg(windows)]
pub(crate) fn remembered_screen_layout(
    mon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
) -> Option<ScreenLayout> {
    let key = monitor_key(mon)?;
    screen_layouts_cell()
        .lock()
        .ok()
        .and_then(|map| map.get(&key).copied())
}

/// 按目标显示器当前 DPI 把记忆的逻辑尺寸还原成物理外框，并限制在工作区内。
#[cfg(windows)]
fn layout_outer_rect(
    hwnd: windows_sys::Win32::Foundation::HWND,
    layout: ScreenLayout,
    mon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
) -> Option<[i32; 4]> {
    let (work, scale) = monitor_work_area(mon)?;
    let work_w = (work.right - work.left).max(1);
    let work_h = (work.bottom - work.top).max(1);
    let (fl, ft, fr, fb) = insets_for_scale(hwnd, scale);
    let min_cw_log = MAIN_MIN_W.round() as i32;
    let min_ch_log = MAIN_MIN_H.round() as i32;
    let max_cw_log = (((work_w - fl - fr).max(1) as f32) / scale).floor() as i32;
    let max_ch_log = (((work_h - ft - fb).max(1) as f32) / scale).floor() as i32;
    let cw_log = layout
        .cw
        .clamp(min_cw_log.min(max_cw_log.max(1)), max_cw_log.max(1));
    let ch_log = layout
        .ch
        .clamp(min_ch_log.min(max_ch_log.max(1)), max_ch_log.max(1));
    let client_w = (cw_log as f32 * scale).round().max(1.0) as i32;
    let client_h = (ch_log as f32 * scale).round().max(1.0) as i32;
    let w = (client_w + fl + fr).min(work_w);
    let h = (client_h + ft + fb).min(work_h);
    let x = layout.x.clamp(work.left, (work.right - w).max(work.left));
    let y = layout.y.clamp(work.top, (work.bottom - h).max(work.top));
    Some([x, y, w, h])
}

#[cfg(windows)]
pub(crate) fn clamp_screen_layout(
    hwnd: windows_sys::Win32::Foundation::HWND,
    layout: ScreenLayout,
    mon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
) -> Option<[i32; 4]> {
    layout_outer_rect(hwnd, layout, mon)
}

/// 目标显示器没有历史记忆时的默认几何：默认逻辑 720×720 按目标屏 DPI 放大并停在工作区右下角。
#[cfg(windows)]
pub(crate) fn default_rect_on_monitor(
    hwnd: windows_sys::Win32::Foundation::HWND,
    mon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
) -> Option<[i32; 4]> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    let (work, scale) = monitor_work_area(mon)?;
    let work_w = (work.right - work.left).max(1);
    let work_h = (work.bottom - work.top).max(1);
    let old_mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let old_scale = monitor_work_area(old_mon).map(|(_, s)| s).unwrap_or(scale);
    unsafe {
        let mut cr: RECT = std::mem::zeroed();
        let mut wr: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut cr) == 0 || GetWindowRect(hwnd, &mut wr) == 0 {
            return None;
        }
        let old_client_w = (cr.right - cr.left).max(1);
        let old_client_h = (cr.bottom - cr.top).max(1);
        let frame_w = ((wr.right - wr.left - old_client_w) as f32 * scale / old_scale)
            .round()
            .max(0.0) as i32;
        let frame_h = ((wr.bottom - wr.top - old_client_h) as f32 * scale / old_scale)
            .round()
            .max(0.0) as i32;
        let client_w = (MAIN_W * scale).round().max(1.0) as i32;
        let client_h = (MAIN_H * scale).round().max(1.0) as i32;
        let w = (client_w + frame_w).min(work_w);
        let h = (client_h + frame_h).min(work_h);
        let gap = (12.0 * scale).round() as i32;
        let x = (work.right - gap - w).max(work.left);
        let y = (work.bottom - gap - h).max(work.top);
        Some([x, y, w, h])
    }
}

#[cfg(not(windows))]
pub(crate) fn remember_window_layout(_window: &Window, _rect: [i32; 4]) {}
#[cfg(not(windows))]
pub(crate) fn persist_screen_layouts() {}

/// 读取指定显示器的工作区（物理像素）与有效 DPI 缩放。主窗口、悬浮窗、初始定位统一走这里。
#[cfg(windows)]
pub(crate) fn monitor_work_area(
    mon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
) -> Option<(windows_sys::Win32::Foundation::RECT, f32)> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    if mon.is_null() {
        return None;
    }
    unsafe {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        let mut dx = 96u32;
        let mut dy = 96u32;
        let res = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = if res == 0 && dx >= 96 { dx as f32 / 96.0 } else { 1.0 };
        Some((mi.rcWork, scale))
    }
}

#[cfg(windows)]
fn hwnd_of_window(window: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return None;
    };
    Some(h.hwnd.get() as *mut core::ffi::c_void)
}

/// 客户区相对窗口外框的四边内缩（物理像素）。无边框窗口加上 WS_THICKFRAME 后，
/// 外框会比可见内容大一圈；布局/停靠需要按可见客户区对齐，避免默认位置和尺寸跑偏。
#[cfg(windows)]
fn client_insets(hwnd: windows_sys::Win32::Foundation::HWND) -> (i32, i32, i32, i32) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    unsafe {
        let mut wr: RECT = std::mem::zeroed();
        let mut cr: RECT = std::mem::zeroed();
        let mut origin = POINT { x: 0, y: 0 };
        if GetWindowRect(hwnd, &mut wr) == 0
            || GetClientRect(hwnd, &mut cr) == 0
            || ClientToScreen(hwnd, &mut origin) == 0
        {
            return (0, 0, 0, 0);
        }
        (
            origin.x - wr.left,
            origin.y - wr.top,
            wr.right - (origin.x + cr.right),
            wr.bottom - (origin.y + cr.bottom),
        )
    }
}

/// 主窗口启动时的目标显示器：优先沿用上次窗口所在屏幕，没有记录则取鼠标所在屏幕。
#[cfg(windows)]
fn target_monitor_for_saved(
    saved: Option<[i32; 4]>,
) -> Option<windows_sys::Win32::Graphics::Gdi::HMONITOR> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let pt = if let Some([x, y, w, h]) = saved {
        POINT {
            x: x.saturating_add(w / 2),
            y: y.saturating_add(h / 2),
        }
    } else {
        let mut p = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } == 0 {
            return None;
        }
        p
    };
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    (!mon.is_null()).then_some(mon)
}

/// 交给 GPUI 作为初始 display_id，确保默认逻辑尺寸按该屏幕 DPI 自动放大且窗口直接落在该屏。
#[cfg(windows)]
pub(crate) fn initial_display_id(saved: Option<[i32; 4]>) -> Option<gpui::DisplayId> {
    target_monitor_for_saved(saved).map(|mon| gpui::DisplayId::new(mon as usize as u64))
}

#[cfg(not(windows))]
pub(crate) fn initial_display_id(_saved: Option<[i32; 4]>) -> Option<gpui::DisplayId> {
    None
}

/// 主窗口启动时的逻辑客户区 bounds：只使用当前屏幕记住的逻辑尺寸；
/// 老格式或没有记录时直接按默认 480×720（GPUI 会按目标屏 DPI 放大）。
#[cfg(windows)]
pub(crate) fn main_start_bounds(saved: Option<[i32; 4]>) -> (f32, f32, f32, f32) {
    if let Some(mon) = target_monitor_for_saved(saved) {
        if let Some((work, scale)) = monitor_work_area(mon) {
            if let Some(layout) = remembered_screen_layout(mon) {
                return (
                    layout.x as f32 / scale,
                    layout.y as f32 / scale,
                    layout.cw as f32,
                    layout.ch as f32,
                );
            }
            let work_l = work.left as f32 / scale;
            let work_t = work.top as f32 / scale;
            let work_w = (work.right - work.left) as f32 / scale;
            let work_h = (work.bottom - work.top) as f32 / scale;
            let x = work_l + ((work_w - MAIN_W) / 2.0).max(0.0);
            let y = work_t + ((work_h - MAIN_H) / 2.0).max(0.0);
            return (x, y, MAIN_W, MAIN_H);
        }
    }
    let (x, y) = crate::floatwin::winfloat::initial_main_pos();
    (x, y, MAIN_W, MAIN_H)
}

#[cfg(not(windows))]
pub(crate) fn main_start_bounds(_saved: Option<[i32; 4]>) -> (f32, f32, f32, f32) {
    (100.0, 100.0, MAIN_W, MAIN_H)
}

/// 给 Popup 主窗口补上可调整大小的系统边框（GPUI 的 PopUp 分支不会自己加 WS_THICKFRAME）。
/// 加边框时保持客户区尺寸不变，避免默认启动时窗口突然缩小一圈。
#[cfg(windows)]
pub(crate) fn enable_main_resize(window: &Window) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowLongW, GetWindowRect, GWLP_WNDPROC, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowLongW,
        SetWindowPos, WS_THICKFRAME,
    };
    let Some(hwnd) = hwnd_of_window(window) else {
        return;
    };
    unsafe {
        let mut cr0: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut cr0) == 0 {
            return;
        }
        let client_w = cr0.right - cr0.left;
        let client_h = cr0.bottom - cr0.top;
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if style & WS_THICKFRAME != 0 {
            return;
        }
        SetWindowLongW(hwnd, GWL_STYLE, (style | WS_THICKFRAME) as i32);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let mut wr: RECT = std::mem::zeroed();
        let mut cr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut wr) != 0 && GetClientRect(hwnd, &mut cr) != 0 {
            let frame_w = (wr.right - wr.left) - (cr.right - cr.left);
            let frame_h = (wr.bottom - wr.top) - (cr.bottom - cr.top);
            if frame_w > 0 || frame_h > 0 {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    wr.left,
                    wr.top,
                    client_w + frame_w,
                    client_h + frame_h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        // 子类化主窗口，补上“可见边缘 6px 内”的缩放宽热区
        if MAIN_OLD_WNDPROC.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            let old = SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                main_wnd_proc as *const () as usize as isize,
            );
            if old != 0 {
                MAIN_OLD_WNDPROC.store(old, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn enable_main_resize(_window: &Window) {}

/// 读取当前主窗口外框（物理像素）：[x, y, w, h]
#[cfg(windows)]
pub(crate) fn window_rect(window: &Window) -> Option<[i32; 4]> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = hwnd_of_window(window)?;
    unsafe {
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut wr) == 0 {
            return None;
        }
        let w = wr.right - wr.left;
        let h = wr.bottom - wr.top;
        (w > 0 && h > 0).then_some([wr.left, wr.top, w, h])
    }
}

#[cfg(not(windows))]
pub(crate) fn window_rect(_window: &Window) -> Option<[i32; 4]> {
    None
}

/// 启动首帧：优先恢复当前显示器记住的位置与逻辑尺寸；没有记忆时按默认 720×720 居中显示。
#[cfg(windows)]
pub(crate) fn restore_initial_main_layout(window: &Window, above_float: bool) {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let Some(hwnd) = hwnd_of_window(window) else {
        return;
    };
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if let Some(layout) = remembered_screen_layout(mon) {
        if let Some([x, y, w, h]) = layout_outer_rect(hwnd, layout, mon) {
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            return;
        }
    }
    dock_edge_default(window, above_float);
}

#[cfg(not(windows))]
pub(crate) fn restore_initial_main_layout(_window: &Window, _above_float: bool) {}

/// 主面板默认停靠在工作区右侧（或底部时上移给悬浮窗让位），距边缘 12 逻辑像素。
/// 保持当前窗口尺寸不变（用户调整过的尺寸在切换停靠位置时不会被重置）。
/// 用 Win32 物理像素定位，避免 gpui 与 Windows DPI 虚拟化的坐标系不一致。
#[cfg(windows)]
pub(crate) fn dock_edge(window: &Window, above_float: bool) {
    dock_edge_inner(window, above_float, false);
}

/// 首次启动且没有保存过窗口几何时使用：按当前显示器 DPI 把默认逻辑尺寸放大后停靠。
#[cfg(windows)]
pub(crate) fn dock_edge_default(window: &Window, above_float: bool) {
    dock_edge_inner(window, above_float, true);
}

#[cfg(not(windows))]
pub(crate) fn dock_edge_default(_window: &Window, _above_float: bool) {}

#[cfg(windows)]
fn dock_edge_inner(window: &Window, above_float: bool, use_default_size: bool) {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    };
    let Some(hwnd) = hwnd_of_window(window) else {
        return;
    };
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let Some((work, scale)) = monitor_work_area(mon) else {
        return;
    };
    if work.right <= work.left || work.bottom <= work.top {
        return;
    }
    let (client_w, client_h) = if use_default_size {
        (
            (MAIN_W * scale).round().max(1.0) as i32,
            (MAIN_H * scale).round().max(1.0) as i32,
        )
    } else {
        let mut cr: core::mem::MaybeUninit<windows_sys::Win32::Foundation::RECT> =
            core::mem::MaybeUninit::uninit();
        if unsafe { GetClientRect(hwnd, cr.as_mut_ptr()) } == 0 {
            return;
        }
        let cr = unsafe { cr.assume_init() };
        (
            (cr.right - cr.left).max(1),
            (cr.bottom - cr.top).max(1),
        )
    };
    let (fl, ft, fr, fb) = client_insets(hwnd);
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;
    let outer_w = (client_w + fl + fr).min(work_w);
    let outer_h = (client_h + ft + fb).min(work_h);
    let gap_px = (12.0 * scale).round() as i32;
    // 悬浮窗停靠“底部”时：主窗口上移，给下方悬浮窗（500×100，边距 24）留出空间，二者不重叠
    let extra_px = if above_float {
        ((24.0 + 100.0 + 10.0) * scale).round() as i32
    } else {
        0
    };
    // 首次打开（无屏幕记忆）时默认尺寸在工作区水平、垂直居中；其余情况按可见客户区对齐右下角/上移位置
    let (mut x, mut y) = if use_default_size {
        (
            work.left + (work_w - outer_w) / 2,
            work.top + (work_h - outer_h) / 2,
        )
    } else {
        (
            work.right - gap_px - client_w - fl,
            work.bottom - gap_px - client_h - extra_px - ft,
        )
    };
    let max_x = (work.right - outer_w).max(work.left);
    let max_y = (work.bottom - outer_h).max(work.top);
    x = x.clamp(work.left, max_x);
    y = y.clamp(work.top, max_y);
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            outer_w,
            outer_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn dock_edge(_window: &Window, _above_float: bool) {}