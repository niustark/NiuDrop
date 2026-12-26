// SPDX-License-Identifier: Apache-2.0
//! 拖拽文件时的 OLE 探测窗。
//!
//! 不判断拖拽来源窗口类：在左键拖动开始时临时显示一个覆盖虚拟屏幕的不可见置顶窗，
//! 注册 `IDropTarget` 后通过 `CF_HDROP` 判断拖动对象是否为文件/文件夹；
//! 一旦确认（或排除）就立即隐藏探测窗，避免拦截后续拖放。悬浮窗仍由主窗口逻辑按停靠边显示。

#[cfg(not(windows))]
pub(crate) fn sync(_enabled: bool, _edge: &str) {}
#[cfg(not(windows))]
pub(crate) fn is_file_drag_active() -> bool {
    false
}
#[cfg(not(windows))]
pub(crate) fn take_dropped_files() -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    use windows::core::{Ref, Result, implement, w};
    use windows::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, POINTL, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
    use windows::Win32::System::Com::{
        DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Ole::{
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
        OleInitialize, RegisterDragDrop, ReleaseStgMedium,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics,
        HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE, RegisterClassW, SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WNDCLASSW,
        WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const CLASS_NAME: windows::core::PCWSTR = w!("NiuDropDragProbe");
    /// 左键移动超过该逻辑像素才认为开始拖动
    const DRAG_START_LOGICAL: f32 = 6.0;

    static FILE_DRAG_ACTIVE: AtomicBool = AtomicBool::new(false);
    /// 本轮左键拖动中探测窗是否已经收到过 OLE DragEnter；收到后隐藏，不再重复拦截
    static PROBE_USED: AtomicBool = AtomicBool::new(false);
    static DROPPED_FILES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

    fn dropped_files() -> &'static Mutex<Vec<String>> {
        DROPPED_FILES.get_or_init(|| Mutex::new(Vec::new()))
    }

    fn has_hdrop(data: &IDataObject) -> bool {
        let fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        unsafe { data.QueryGetData(&fmt) }.is_ok()
    }

    fn extract_hdrop_paths(data: &IDataObject) -> Vec<String> {
        let fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        if unsafe { data.QueryGetData(&fmt) }.is_err() {
            return Vec::new();
        }
        let mut medium = match unsafe { data.GetData(&fmt) } {
            Ok(m) => m,
            Err(_) => return Vec::new(),
        };
        let hglobal = unsafe { medium.u.hGlobal };
        let hdrop = HDROP(hglobal.0);
        let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = unsafe { DragQueryFileW(hdrop, i, None) } as usize;
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len + 1];
            let got = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf[..len + 1])) };
            if got > 0 {
                paths.push(String::from_utf16_lossy(&buf[..got as usize]));
            }
        }
        unsafe { ReleaseStgMedium(&mut medium) };
        paths
    }

    #[implement(IDropTarget)]
    struct DragProbeTarget;

    impl IDropTarget_Impl for DragProbeTarget_Impl {
        fn DragEnter(
            &self,
            pdataobj: Ref<IDataObject>,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> Result<()> {
            // 无论是不是文件拖拽，本轮都只探测一次，随即让出拖放目标
            PROBE_USED.store(true, Ordering::SeqCst);
            let ok = pdataobj.ok().is_ok_and(|data| has_hdrop(data));
            let effect = if ok {
                FILE_DRAG_ACTIVE.store(true, Ordering::SeqCst);
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
            if !pdweffect.is_null() {
                unsafe { *pdweffect = effect };
            }
            Ok(())
        }

        fn DragOver(
            &self,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> Result<()> {
            if !pdweffect.is_null() {
                let effect = if FILE_DRAG_ACTIVE.load(Ordering::SeqCst) {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
                unsafe { *pdweffect = effect };
            }
            Ok(())
        }

        fn DragLeave(&self) -> Result<()> {
            Ok(())
        }

        fn Drop(
            &self,
            pdataobj: Ref<IDataObject>,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> Result<()> {
            PROBE_USED.store(true, Ordering::SeqCst);
            let paths = pdataobj
                .ok()
                .map(extract_hdrop_paths)
                .unwrap_or_default();
            let effect = if paths.is_empty() {
                DROPEFFECT_NONE
            } else {
                if let Ok(mut q) = dropped_files().lock() {
                    q.extend(paths);
                }
                FILE_DRAG_ACTIVE.store(false, Ordering::SeqCst);
                DROPEFFECT_COPY
            };
            if !pdweffect.is_null() {
                unsafe { *pdweffect = effect };
            }
            Ok(())
        }
    }

    unsafe extern "system" fn probe_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                // 分层窗口必须成对调用 BeginPaint/EndPaint 清掉更新区域；
                // 只 ValidateRect 会让系统持续重投 WM_PAINT，消息泵空转占满一个 CPU 核。
                unsafe {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    struct ProbeState {
        hwnd: Option<HWND>,
        _target: Option<IDropTarget>,
        visible: bool,
        was_down: bool,
        press: (i32, i32),
        armed: bool,
    }

    impl ProbeState {
        const fn new() -> Self {
            Self {
                hwnd: None,
                _target: None,
                visible: false,
                was_down: false,
                press: (0, 0),
                armed: false,
            }
        }

        fn ensure_probe(&mut self) {
            if self.hwnd.is_some() {
                return;
            }
            let _ = unsafe { OleInitialize(None) };
            let hinst = unsafe { GetModuleHandleW(None) }
                .map(|h| HINSTANCE(h.0))
                .unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(probe_wnd_proc),
                hInstance: hinst,
                lpszClassName: CLASS_NAME,
                ..unsafe { std::mem::zeroed() }
            };
            unsafe {
                RegisterClassW(&wc);
            }
            let Ok(hwnd) = (unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                    CLASS_NAME,
                    CLASS_NAME,
                    WS_POPUP,
                    0,
                    0,
                    16,
                    16,
                    None,
                    None,
                    Some(hinst),
                    None,
                )
            }) else {
                return;
            };
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
            }
            let target: IDropTarget = DragProbeTarget.into();
            if unsafe { RegisterDragDrop(hwnd, &target) }.is_err() {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return;
            }
            self._target = Some(target);
            self.hwnd = Some(hwnd);
        }

        fn show(&mut self) {
            let Some(hwnd) = self.hwnd else { return };
            let (x, y, w, h) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            if w <= 0 || h <= 0 {
                return;
            }
            // 覆盖整个虚拟屏幕的临时探测窗，光标在哪里拖都能被 OLE 命中；
            // 收到 DragEnter 后会立即隐藏，不会挡住真正的拖放目标。
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            self.visible = true;
        }

        fn hide(&mut self) {
            if let Some(hwnd) = self.hwnd {
                if self.visible {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    self.visible = false;
                }
            }
        }
    }

    thread_local! {
        static PROBE: RefCell<ProbeState> = const { RefCell::new(ProbeState::new()) };
    }

    pub(crate) fn sync(enabled: bool, _edge: &str) {
        PROBE.with(|cell| {
            let mut st = cell.borrow_mut();
            if !enabled {
                st.hide();
                st.was_down = false;
                st.armed = false;
                FILE_DRAG_ACTIVE.store(false, Ordering::SeqCst);
                return;
            }
            st.ensure_probe();
            let down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
            if !down {
                st.was_down = false;
                st.armed = false;
                st.hide();
                PROBE_USED.store(false, Ordering::SeqCst);
                FILE_DRAG_ACTIVE.store(false, Ordering::SeqCst);
                return;
            }
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) }.is_err() {
                return;
            }
            if !st.was_down {
                st.was_down = true;
                st.press = (cursor.x, cursor.y);
                st.armed = false;
                PROBE_USED.store(false, Ordering::SeqCst);
            }
            if !st.armed {
                let dx = cursor.x - st.press.0;
                let dy = cursor.y - st.press.1;
                let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() };
                let scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
                let start = ((DRAG_START_LOGICAL * scale).round() as i32).max(6);
                if dx * dx + dy * dy >= start * start {
                    st.armed = true;
                }
            }
            if st.armed && !PROBE_USED.load(Ordering::SeqCst) {
                st.show();
            } else {
                st.hide();
            }
        });
    }

    pub(crate) fn is_file_drag_active() -> bool {
        FILE_DRAG_ACTIVE.load(Ordering::SeqCst)
    }

    pub(crate) fn take_dropped_files() -> Vec<String> {
        dropped_files()
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

#[cfg(windows)]
pub(crate) use imp::{is_file_drag_active, sync, take_dropped_files};