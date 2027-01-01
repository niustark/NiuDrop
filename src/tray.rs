// SPDX-License-Identifier: Apache-2.0
//! 系统托盘、托盘菜单与主窗口显隐控制。

    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, AtomicU8, Ordering};
    use crate::win_util::wide;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED};
    use windows_sys::core::PCWSTR;

    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    /// 主窗口当前是否处于“已显示”状态（隐藏到托盘时移出屏幕而不是 SW_HIDE）
    static MAIN_SHOWN: AtomicBool = AtomicBool::new(false);
    /// 主窗口隐藏时停放的位置（屏幕外）
    const MAIN_PARK_X: i32 = -30000;
    const MAIN_PARK_Y: i32 = -30000;
    static FLOAT_HWND: AtomicIsize = AtomicIsize::new(0);
    static QUITTING: AtomicBool = AtomicBool::new(false);
    static STARTED: AtomicBool = AtomicBool::new(false);
    static FOUND: AtomicIsize = AtomicIsize::new(0);
    static LAST_AUTOHIDE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static UPDATE_TAG: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    /// 关闭主窗口动作：0 每次询问 / 1 最小化到托盘 / 2 直接退出
    static CLOSE_ACTION: AtomicU8 = AtomicU8::new(1);
    /// 当前托盘气泡对应的反馈 id（用户点气泡时打开它的详情）
    static BALLOON_FEEDBACK_ID: AtomicI64 = AtomicI64::new(0);
    /// 用户点击了反馈完成气泡，等待主线程打开对应反馈详情
    static PENDING_FEEDBACK_OPEN: AtomicI64 = AtomicI64::new(0);

    const WM_TRAY: u32 = WM_APP + 1;
    /// 再次启动 NiuDrop 时由第二个进程发给托盘窗口，让已有实例按当前鼠标所在屏幕唤出主窗口
    const WM_APP_SHOW_MAIN: u32 = WM_APP + 2;

    /// 单实例：命名互斥体已存在说明已有实例在跑
    pub fn already_running() -> bool {
        unsafe {
            let name = wide("Local\\NiuDropSingleInstance");
            let h = windows_sys::Win32::System::Threading::CreateMutexW(
                std::ptr::null(),
                1,
                name.as_ptr(),
            );
            if h.is_null() {
                return false;
            }
            windows_sys::Win32::Foundation::GetLastError()
                == windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS
        }
    }

    unsafe extern "system" fn find_main_proc(h: HWND, _l: LPARAM) -> i32 {
        unsafe {
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, cls.as_mut_ptr(), 64);
            if n > 0 && String::from_utf16_lossy(&cls[..n as usize]) == "Zed::Window" {
                let mut r =
                    windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetWindowRect(h, &mut r);
                if r.right - r.left > 300 && r.bottom - r.top > 500 {
                    FOUND.store(h as isize, Ordering::SeqCst);
                    return 0;
                }
            }
        }
        1
    }

    /// 再次启动时把已有主窗口从托盘唤出来
    pub fn activate_existing() {
        unsafe {
            // 优先把请求发给已有实例的托盘窗口，由它自己按当前显示器恢复并标记为已显示
            let cls = wide("NiuDropTrayWnd");
            let tray = FindWindowW(cls.as_ptr(), std::ptr::null());
            if !tray.is_null() {
                PostMessageW(tray, WM_APP_SHOW_MAIN, 0, 0);
                return;
            }
            FOUND.store(0, Ordering::SeqCst);
            EnumWindows(Some(find_main_proc), 0);
            let h = FOUND.load(Ordering::SeqCst);
            if h != 0 {
                let hw = h as HWND;
                let pt = cursor_point().unwrap_or(POINT { x: 0, y: 0 });
                // 主窗口隐藏时停在屏幕外，这里按当前鼠标所在显示器移回屏幕内
                move_main_to_monitor(hw, pt, false);
                if IsIconic(hw) != 0 {
                    ShowWindow(hw, SW_RESTORE);
                }
                SetForegroundWindow(hw);
            }
        }
    }

    fn cursor_point() -> Option<POINT> {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            (GetCursorPos(&mut pt) != 0).then_some(pt)
        }
    }

    /// 光标是否落在指定窗口的矩形内
    fn cursor_in_window(h: isize) -> bool {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) == 0 {
                return false;
            }
            let mut r = windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(h as HWND, &mut r) == 0 {
                return false;
            }
            pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
        }
    }

    pub fn set_main(hwnd: isize) {
        MAIN_HWND.store(hwnd, Ordering::SeqCst);
        // 主窗口创建时默认是可见的；若设置启动隐藏，随后会由 hide_main 移出屏幕
        MAIN_SHOWN.store(true, Ordering::SeqCst);
    }

    pub fn set_float(hwnd: isize) {
        FLOAT_HWND.store(hwnd, Ordering::SeqCst);
    }

    /// 当前有效的悬浮窗句柄；窗口不存在或已销毁时返回 0，供主循环按需重建
    pub fn float_hwnd() -> isize {
        let h = FLOAT_HWND.load(Ordering::SeqCst);
        if h != 0 && unsafe { IsWindow(h as HWND) } != 0 {
            h
        } else {
            0
        }
    }

    /// 有可用更新时切换红点图标，并把新版本信息写入托盘悬停提示
    pub fn set_update_available(tag: Option<&str>) {
        if let Ok(mut g) = UPDATE_TAG.lock() {
            *g = tag.map(str::to_string);
        }
        let h = TRAY_HWND.load(Ordering::SeqCst);
        if h != 0 {
            apply_tray_icon(h);
        }
    }

    /// 向资源管理器注册托盘图标；Explorer 重启后也用它重新添加。
    fn add_tray_icon(hwnd: HWND) -> bool {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = LoadImageW(
                hinst,
                2 as PCWSTR,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTCOLOR | LR_SHARED,
            );
            if nid.hIcon.is_null() {
                nid.hIcon = LoadIconW(std::ptr::null_mut(), 32512 as PCWSTR);
            }
            let tip = wide("NiuDrop");
            for (i, ch) in tip.iter().enumerate().take(127) {
                nid.szTip[i] = *ch;
            }
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                return false;
            }
            apply_tray_icon(hwnd as isize);
            true
        }
    }

    /// Explorer 刚重启或托盘暂时不可用时，隔一会儿补注册。
    fn retry_add_tray_icon(hwnd: isize) {
        std::thread::spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if QUITTING.load(Ordering::SeqCst) {
                    return;
                }
                if add_tray_icon(hwnd as HWND) {
                    return;
                }
            }
        });
    }

    fn apply_tray_icon(hwnd: isize) {
        let tag = UPDATE_TAG.lock().ok().and_then(|g| g.clone());
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let res_id = if tag.is_some() { 3 } else { 2 };
            let hicon = LoadImageW(
                hinst,
                res_id as PCWSTR,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTCOLOR | LR_SHARED,
            );
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd as HWND;
            nid.uID = 1;
            nid.uFlags = NIF_ICON | NIF_TIP;
            if !hicon.is_null() {
                nid.hIcon = hicon;
            }
            let tip = match tag {
                Some(t) => format!("NiuDrop · 发现新版本 {t}，点击查看"),
                None => "NiuDrop".to_string(),
            };
            let wtip = wide(&tip);
            for (i, ch) in wtip.iter().enumerate().take(127) {
                nid.szTip[i] = *ch;
            }
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn is_quitting() -> bool {
        QUITTING.load(Ordering::SeqCst)
    }

    /// 同步“关闭窗口动作”设置
    pub fn set_close_action(v: &str) {
        let n = match v {
            "ask" => 0,
            "exit" => 2,
            _ => 1,
        };
        CLOSE_ACTION.store(n, Ordering::SeqCst);
    }

    pub fn close_action() -> u8 {
        CLOSE_ACTION.load(Ordering::SeqCst)
    }

    /// 点击主窗口 × / Alt+F4 时直接隐藏到托盘，程序继续在后台运行。
    pub fn request_close() {
        hide_main();
    }

    pub fn main_hwnd() -> isize {
        MAIN_HWND.load(Ordering::SeqCst)
    }

    pub fn set_dialog_open(open: bool) {
        DIALOG_OPEN.store(open, Ordering::SeqCst);
    }

    pub fn dialog_open() -> bool {
        DIALOG_OPEN.load(Ordering::SeqCst)
    }

    /// 弹出托盘气泡提醒。点击气泡后由主线程打开对应反馈详情。
    fn show_feedback_balloon(id: i64, title: &str, body: &str) {
        BALLOON_FEEDBACK_ID.store(id, Ordering::SeqCst);
        let h = TRAY_HWND.load(Ordering::SeqCst);
        if h == 0 {
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = h as HWND;
            nid.uID = 1;
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_INFO;
            let wt = wide(title);
            for (i, ch) in wt.iter().enumerate().take(63) {
                nid.szInfoTitle[i] = *ch;
            }
            let wb = wide(body);
            for (i, ch) in wb.iter().enumerate().take(255) {
                nid.szInfo[i] = *ch;
            }
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    /// 反馈已处理完成的气泡提醒
    pub fn notify_feedback_resolved(id: i64, title: &str, body: &str) {
        show_feedback_balloon(id, title, body);
    }

    /// 开发者回复反馈的气泡提醒
    pub fn notify_feedback_reply(id: i64, title: &str, body: &str) {
        show_feedback_balloon(id, title, body);
    }

    /// 主线程取出“点击通知后待打开的反馈 id”
    pub fn take_pending_feedback_open() -> Option<i64> {
        let id = PENDING_FEEDBACK_OPEN.swap(0, Ordering::SeqCst);
        (id > 0).then_some(id)
    }

    pub fn main_visible() -> bool {
        if !MAIN_SHOWN.load(Ordering::SeqCst) {
            return false;
        }
        let h = MAIN_HWND.load(Ordering::SeqCst);
        h != 0 && unsafe { IsWindowVisible(h as HWND) != 0 && IsIconic(h as HWND) == 0 }
    }

    /// 把主窗口移到屏幕外停放，代替 ShowWindow(SW_HIDE)：
    /// GPUI 窗口被 SW_HIDE 后再显示不会正常重绘，点击导航只改状态看不到界面变化。
    unsafe fn park_main(hwnd: HWND) {
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                MAIN_PARK_X,
                MAIN_PARK_Y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// 点 × 时隐藏主窗口到托盘
    pub fn hide_main() {
        let h = MAIN_HWND.load(Ordering::SeqCst);
        if h != 0 {
            let hw = h as HWND;
            let was_shown = MAIN_SHOWN.swap(false, Ordering::SeqCst);
            unsafe {
                if was_shown {
                    // 移出屏幕前先记住当前显示位置与尺寸，下次打开原位恢复
                    let mut wr: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                    if GetWindowRect(hw, &mut wr) != 0 {
                        let w = wr.right - wr.left;
                        let ht = wr.bottom - wr.top;
                        if w >= 200 && ht >= 200 && wr.left > -20000 && wr.top > -20000 {
                            crate::dock::remember_window_layout_hwnd(
                                hw,
                                [wr.left, wr.top, w, ht],
                            );
                            crate::dock::persist_screen_layouts();
                        }
                    }
                }
                park_main(hw);
            }
        }
    }

    /// 失焦后延迟收回托盘：每 250ms 复核一次（最多 2 秒），
    /// 拖拽中（左键按住）、窗口回到前台、或光标还停在主窗口上时不隐藏。
    pub fn hide_main_auto() {
        let h = MAIN_HWND.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            for _ in 0..8 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                if QUITTING.load(Ordering::SeqCst) || DIALOG_OPEN.load(Ordering::SeqCst) || h == 0 {
                    return;
                }
                // 左键仍按住（文件还在拖拽）：这一轮先不收，继续等
                let held = unsafe { (GetAsyncKeyState(1) as u16 & 0x8000) != 0 };
                if held {
                    continue;
                }
                // 窗口重新回到前台：不隐藏
                let fg = unsafe { GetForegroundWindow() };
                if fg as isize == h {
                    return;
                }
                // 光标还停在主窗口里（刚把文件拖进来）：不隐藏
                if cursor_in_window(h) {
                    return;
                }
                if let Ok(mut t) = LAST_AUTOHIDE.lock() {
                    *t = Some(std::time::Instant::now());
                }
                // 与点击关闭一致：移出屏幕而不是 SW_HIDE，避免 GPUI 重显后不重绘
                hide_main();
                return;
            }
        });
    }

    /// 取本次点击位置（多显示器任务栏下鼠标所在屏幕即点击的托盘图标所在屏幕）；
    /// 鼠标位置不可用时退回托盘图标矩形中心。
    fn tray_click_point(hwnd: HWND) -> Option<POINT> {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) != 0 {
                return Some(pt);
            }
            let mut nii: NOTIFYICONIDENTIFIER = std::mem::zeroed();
            nii.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
            nii.hWnd = hwnd;
            nii.uID = 1;
            let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
            if Shell_NotifyIconGetRect(&nii, &mut rc) >= 0 {
                Some(POINT {
                    x: rc.left + (rc.right - rc.left) / 2,
                    y: rc.top + (rc.bottom - rc.top) / 2,
                })
            } else {
                None
            }
        }
    }

    /// 点击位置与窗口当前是否在同一显示器。
    fn point_on_window_monitor(hwnd: HWND, pt: POINT) -> bool {
        use windows_sys::Win32::Graphics::Gdi::{
            MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow,
        };
        unsafe {
            let target = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let current = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            target.is_null() || target == current
        }
    }

    /// 把主窗口切到点击位置所在显示器：每块屏幕独立记忆上次的位置与尺寸；
    /// 目标屏幕没有历史记录时才用默认逻辑尺寸（720×720 按目标屏 DPI 放大）停到右下角。
    fn move_main_to_monitor(hwnd: HWND, pt: POINT, remember_current: bool) {
        use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
        unsafe {
            let target = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if target.is_null() {
                return;
            }
            // 窗口在屏幕上时才把当前几何记到它所在屏幕（停在屏幕外时不能记录，否则会污染布局记忆）
            if remember_current {
                let mut wr0: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut wr0) != 0 {
                    let w0 = wr0.right - wr0.left;
                    let h0 = wr0.bottom - wr0.top;
                    if w0 >= 200 && h0 >= 200 && wr0.left > -20000 && wr0.top > -20000 {
                        crate::dock::remember_window_layout_hwnd(
                            hwnd,
                            [wr0.left, wr0.top, w0, h0],
                        );
                        crate::dock::persist_screen_layouts();
                    }
                }
            }
            let target_rect = crate::dock::remembered_screen_layout(target)
                .and_then(|layout| crate::dock::clamp_screen_layout(hwnd, layout, target))
                .or_else(|| crate::dock::default_rect_on_monitor(hwnd, target));
            let Some([x, y, w, h]) = target_rect else {
                return;
            };
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            // 跨屏移动可能触发 WM_DPICHANGED，由 GPUI 按目标屏 DPI 再调整一次；
            // 这里核对实际尺寸/位置后补一次，保证精确落在目标屏记忆的几何上。
            let mut wr2: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut wr2) != 0
                && (wr2.left != x
                    || wr2.top != y
                    || (wr2.right - wr2.left) != w
                    || (wr2.bottom - wr2.top) != h)
                {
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
        }
    }

    /// 从托盘打开主窗口；pt 为点击所在一侧的托盘图标位置，多屏时据此选择显示器。
    fn show_main_at(pt: Option<POINT>) {
        let h = MAIN_HWND.load(Ordering::SeqCst);
        if h != 0 {
            let hw = h as HWND;
            if let Ok(mut t) = LAST_AUTOHIDE.lock() {
                *t = None;
            }
            let was_shown = MAIN_SHOWN.swap(true, Ordering::SeqCst);
            // 从屏幕外唤回且没有指定点击点时，按当前鼠标所在显示器恢复
            let move_pt = match pt {
                Some(p) => Some(p),
                None if !was_shown => cursor_point(),
                None => None,
            };
            unsafe {
                if IsIconic(hw) != 0 {
                    ShowWindow(hw, SW_RESTORE);
                }
                if let Some(p) = move_pt {
                    move_main_to_monitor(hw, p, was_shown);
                }
                SetWindowPos(hw, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                SetWindowPos(hw, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                SetForegroundWindow(hw);
            }
        }
    }

    pub fn quit() {
        QUITTING.store(true, Ordering::SeqCst);
        unsafe {
            let m = MAIN_HWND.load(Ordering::SeqCst);
            if m != 0 {
                PostMessageW(m as HWND, WM_CLOSE, 0, 0);
            }
            let f = FLOAT_HWND.load(Ordering::SeqCst);
            if f != 0 {
                PostMessageW(f as HWND, WM_CLOSE, 0, 0);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            let taskbar_created = TASKBAR_CREATED.load(Ordering::SeqCst);
            if taskbar_created != 0 && msg == taskbar_created {
                if !add_tray_icon(hwnd) {
                    retry_add_tray_icon(hwnd as isize);
                }
                return 0;
            }
            match msg {
                WM_APP_SHOW_MAIN => {
                    show_main_at(cursor_point());
                    0
                }
                WM_TRAY => {
                    let ev = (lparam & 0xffff) as u32;
                    if ev == WM_LBUTTONUP {
                        let h = MAIN_HWND.load(Ordering::SeqCst);
                        if h != 0 {
                            let hw = h as HWND;
                            let pt = tray_click_point(hwnd);
                            if main_visible() {
                                // 可见时：点同一屏幕托盘图标就收起；点另一屏幕的托盘图标则把主窗口移过去
                                let same_monitor = pt
                                    .map(|p| point_on_window_monitor(hw, p))
                                    .unwrap_or(true);
                                if same_monitor {
                                    hide_main();
                                } else {
                                    show_main_at(pt);
                                }
                            } else {
                                // 点击托盘图标时窗口刚因失焦自动隐藏，这一下视为“关闭”而不是重新打开
                                let just_auto_hidden = LAST_AUTOHIDE
                                    .lock()
                                    .ok()
                                    .and_then(|t| *t)
                                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500));
                                if !just_auto_hidden {
                                    show_main_at(pt);
                                }
                            }
                        }
                    } else if ev == 0x0405 {
                        // NIN_BALLOONUSERCLICK：点击了反馈处理完成气泡，打开主窗口并进入该反馈详情
                        let id = BALLOON_FEEDBACK_ID.swap(0, Ordering::SeqCst);
                        if id > 0 {
                            PENDING_FEEDBACK_OPEN.store(id, Ordering::SeqCst);
                            show_main_at(None);
                        }
                    } else if ev == WM_RBUTTONUP {
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        let menu = CreatePopupMenu();
                        if !menu.is_null() {
                            let b = wide("退出");
                            let mut mii: MENUITEMINFOW = std::mem::zeroed();
                            mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
                            mii.fMask = MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE;
                            mii.fType = MFT_OWNERDRAW;
                            mii.fState = MFS_ENABLED;
                            mii.wID = 1;
                            mii.dwItemData = b.as_ptr() as usize;
                            InsertMenuItemW(menu, 0, 1, &mii);
                            SetForegroundWindow(hwnd);
                            // 菜单出现在托盘图标右上方，左下角对齐图标右上角
                            let mut wa: windows_sys::Win32::Foundation::RECT =
                                std::mem::zeroed();
                            let ok = SystemParametersInfoW(
                                SPI_GETWORKAREA,
                                0,
                                &mut wa as *mut _ as *mut core::ffi::c_void,
                                0,
                            );
                            let mut nii: NOTIFYICONIDENTIFIER = std::mem::zeroed();
                            nii.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
                            nii.hWnd = hwnd;
                            nii.uID = 1;
                            let mut icon_rc: windows_sys::Win32::Foundation::RECT =
                                std::mem::zeroed();
                            let got_rc = Shell_NotifyIconGetRect(&nii, &mut icon_rc) >= 0;
                            let anchor_x = if got_rc { icon_rc.right } else { pt.x };
                            let (mx, my) = if got_rc {
                                (anchor_x, icon_rc.top)
                            } else if ok != 0 {
                                (anchor_x, wa.bottom)
                            } else {
                                (anchor_x, pt.y)
                            };
                            let cmd = TrackPopupMenu(
                                menu,
                                TPM_RETURNCMD
                                    | TPM_NONOTIFY
                                    | TPM_RIGHTBUTTON
                                    | TPM_LEFTALIGN
                                    | TPM_BOTTOMALIGN,
                                mx,
                                my,
                                0,
                                hwnd,
                                std::ptr::null(),
                            );
                            DestroyMenu(menu);
                            if cmd == 1 {
                                quit();
                            }
                        }
                    }
                    0
                }
                WM_MEASUREITEM => {
                    let mis = &mut *(lparam as *mut MEASUREITEMSTRUCT);
                    mis.itemHeight = 50;
                    mis.itemWidth = 150;
                    1
                }
                WM_DRAWITEM => {
                    use windows_sys::Win32::Graphics::Gdi::{
                        CreateFontW, CreateSolidBrush, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
                        DeleteObject, DrawTextW, FillRect, SelectObject, SetBkMode, SetTextColor,
                        TRANSPARENT,
                    };
                    let dis = &*(lparam as *const DRAWITEMSTRUCT);
                    let hdc = dis.hDC;
                    let mut rc = dis.rcItem;
                    let hot = (dis.itemState & ODS_SELECTED) != 0;
                    let bg = CreateSolidBrush(if hot { 0x00E2E2E2 } else { 0x00F2F2F2 });
                    FillRect(hdc, &rc, bg);
                    DeleteObject(bg);
                    SetBkMode(hdc, TRANSPARENT as i32);
                    SetTextColor(hdc, 0x00332C2C);
                    let face = wide("Microsoft YaHei UI");
                    let hf = CreateFontW(-20, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
                    let old = if hf.is_null() {
                        std::ptr::null_mut()
                    } else {
                        SelectObject(hdc, hf)
                    };
                    let text = dis.itemData as *const u16;
                    if !text.is_null() {
                        DrawTextW(
                            hdc,
                            text,
                            -1,
                            &mut rc,
                            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                        );
                    }
                    if !hf.is_null() {
                        SelectObject(hdc, old);
                        DeleteObject(hf);
                    }
                    1
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }

    /// 启动托盘线程（隐藏消息窗口 + 任务栏托盘图标）
    pub fn start() {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::Builder::new()
            .name("niudrop-tray".into())
            .spawn(|| unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let tb = wide("TaskbarCreated");
                TASKBAR_CREATED.store(RegisterWindowMessageW(tb.as_ptr()), Ordering::SeqCst);
                let cls = wide("NiuDropTrayWnd");
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: cls.as_ptr(),
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    cls.as_ptr(),
                    cls.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null_mut(),
                );
                if hwnd.is_null() {
                    return;
                }
                TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);
                if !add_tray_icon(hwnd) {
                    retry_add_tray_icon(hwnd as isize);
                }

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            })
            .ok();
    }
