use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOGCONFIG_1,
    TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS, TASKDIALOG_FLAGS, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_CALLBACK_TIMER, TDF_POSITION_RELATIVE_TO_WINDOW, TDF_SHOW_PROGRESS_BAR,
    TDE_CONTENT, TDE_MAIN_INSTRUCTION, TDM_ENABLE_BUTTON,
    TDM_SET_ELEMENT_TEXT, TDM_SET_PROGRESS_BAR_POS, TDM_SET_PROGRESS_BAR_RANGE, TDN_BUTTON_CLICKED,
    TDN_CREATED, TDN_TIMER, TD_INFORMATION_ICON, TD_WARNING_ICON,
};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

use crate::fsops::Progress;

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

const BTN_OK: i32 = 1;
const BTN_CANCEL: i32 = 2;

pub fn confirm_uninstall(dir: &Path) -> bool {
    let title_w = wide("卸载 NiuDrop");
    let main_w = wide("卸载 NiuDrop");
    let content_w = wide(&format!(
        "将从电脑中移除 NiuDrop 及其组件，并删除账号与配置数据。\n\n安装目录：\n{}",
        dir.display()
    ));
    let b_uninstall = wide("卸载");
    let b_cancel = wide("取消");
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 100,
            pszButtonText: PCWSTR(b_uninstall.as_ptr()),
        },
        TASKDIALOG_BUTTON {
            nButtonID: BTN_CANCEL,
            pszButtonText: PCWSTR(b_cancel.as_ptr()),
        },
    ];
    let cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: HWND::default(),
        hInstance: HINSTANCE::default(),
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TASKDIALOG_COMMON_BUTTON_FLAGS(0),
        pszWindowTitle: PCWSTR(title_w.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: TD_WARNING_ICON,
        },
        pszMainInstruction: PCWSTR(main_w.as_ptr()),
        pszContent: PCWSTR(content_w.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: BTN_CANCEL,
        cRadioButtons: 0,
        pRadioButtons: std::ptr::null(),
        nDefaultRadioButton: 0,
        pszVerificationText: PCWSTR::null(),
        pszExpandedInformation: PCWSTR::null(),
        pszExpandedControlText: PCWSTR::null(),
        pszCollapsedControlText: PCWSTR::null(),
        Anonymous2: TASKDIALOGCONFIG_1 {
            pszFooterIcon: PCWSTR::null(),
        },
        pszFooter: PCWSTR::null(),
        pfCallback: None,
        lpCallbackData: 0,
        cxWidth: 0,
    };
    let mut button = 0i32;
    unsafe {
        match TaskDialogIndirect(&cfg, Some(&mut button), None, None) {
            Ok(()) => button == 100,
            Err(_) => false,
        }
    }
}

struct ProgressUiState {
    pct: Arc<AtomicU32>,
    stage: Arc<Mutex<String>>,
    done: AtomicBool,
    result: Mutex<Option<Result<(), String>>>,
    worker_started: AtomicBool,
    finished_shown: AtomicBool,
    success_main: String,
    success_content: String,
}

fn send_msg(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) {
    unsafe {
        let _ = SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
    }
}

unsafe extern "system" fn progress_callback(
    hwnd: HWND,
    msg: windows::Win32::UI::Controls::TASKDIALOG_NOTIFICATIONS,
    _wparam: WPARAM,
    _lparam: LPARAM,
    lprefdata: isize,
) -> HRESULT {
    if msg == TDN_CREATED {
        send_msg(
            hwnd,
            TDM_SET_PROGRESS_BAR_RANGE.0 as u32,
            0,
            ((100u32) << 16) as isize,
        );
        send_msg(hwnd, TDM_ENABLE_BUTTON.0 as u32, BTN_OK as usize, 0);
        if let Some(state) = (lprefdata as *const ProgressUiState).as_ref() {
            let _ = state.worker_started.swap(true, Ordering::SeqCst);
        }
        return HRESULT(0);
    }
    if msg == TDN_TIMER {
        let Some(state) = (lprefdata as *const ProgressUiState).as_ref() else {
            return HRESULT(0);
        };
        if state.done.load(Ordering::Acquire) {
            if !state.finished_shown.swap(true, Ordering::SeqCst) {
                let result = state
                    .result
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .unwrap_or_else(|| Err("未知错误".into()));
                let (main_text, content_text, icon_is_error) = match result {
                    Ok(()) => (
                        state.success_main.clone(),
                        state.success_content.clone(),
                        false,
                    ),
                    Err(e) => (
                        "操作失败".to_string(),
                        format!("{e}\n\n如果 NiuDrop 仍在运行，请关闭后重试。"),
                        true,
                    ),
                };
                let main_w = wide(&main_text);
                let content_w = wide(&content_text);
                send_msg(
                    hwnd,
                    TDM_SET_ELEMENT_TEXT.0 as u32,
                    TDE_MAIN_INSTRUCTION.0 as usize,
                    main_w.as_ptr() as isize,
                );
                send_msg(
                    hwnd,
                    TDM_SET_ELEMENT_TEXT.0 as u32,
                    TDE_CONTENT.0 as usize,
                    content_w.as_ptr() as isize,
                );
                let _ = icon_is_error;
                send_msg(
                    hwnd,
                    TDM_SET_PROGRESS_BAR_POS.0 as u32,
                    if result_is_ok(state) { 100 } else { 0 },
                    0,
                );
                send_msg(hwnd, TDM_ENABLE_BUTTON.0 as u32, BTN_OK as usize, 1);
            }
            return HRESULT(0);
        }
        let pct = state.pct.load(Ordering::Relaxed);
        send_msg(hwnd, TDM_SET_PROGRESS_BAR_POS.0 as u32, pct as usize, 0);
        if let Ok(g) = state.stage.lock() {
            let text_w = wide(&g);
            drop(g);
            send_msg(
                hwnd,
                TDM_SET_ELEMENT_TEXT.0 as u32,
                TDE_CONTENT.0 as usize,
                text_w.as_ptr() as isize,
            );
        }
        return HRESULT(0);
    }
    if msg == TDN_BUTTON_CLICKED {
        if let Some(state) = (lprefdata as *const ProgressUiState).as_ref() {
            if !state.done.load(Ordering::Acquire) {
                return HRESULT(1); // S_FALSE: ignore clicks while working
            }
        }
    }
    HRESULT(0)
}

fn result_is_ok(state: &ProgressUiState) -> bool {
    state
        .result
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .map(|r| r.is_ok())
        .unwrap_or(false)
}

/// Shows a modal progress dialog while `worker` runs on a background thread.
/// Returns the worker result; failures are also shown in the dialog.
pub fn run_progress<F>(
    window_title: &str,
    main_instruction: &str,
    initial_stage: &str,
    success_main: &str,
    success_content: &str,
    worker: F,
) -> Result<(), String>
where
    F: FnOnce(Progress) -> Result<(), String> + Send + 'static,
{
    let state = Arc::new(ProgressUiState {
        pct: Arc::new(AtomicU32::new(0)),
        stage: Arc::new(Mutex::new(initial_stage.to_string())),
        done: AtomicBool::new(false),
        result: Mutex::new(None),
        worker_started: AtomicBool::new(false),
        finished_shown: AtomicBool::new(false),
        success_main: success_main.to_string(),
        success_content: success_content.to_string(),
    });

    let title_w = wide(window_title);
    let main_w = wide(main_instruction);
    let content_w = wide(initial_stage);

    let worker_state = state.clone();
    let handle = thread::spawn(move || {
        let progress = Progress::from_parts(worker_state.pct.clone(), worker_state.stage.clone());
        let res = worker(progress);
        if let Ok(mut slot) = worker_state.result.lock() {
            *slot = Some(res);
        }
        worker_state.done.store(true, Ordering::Release);
    });

    let cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: HWND::default(),
        hInstance: HINSTANCE::default(),
        dwFlags: TASKDIALOG_FLAGS(
            TDF_SHOW_PROGRESS_BAR.0 | TDF_CALLBACK_TIMER.0 | TDF_POSITION_RELATIVE_TO_WINDOW.0,
        ),
        dwCommonButtons: TASKDIALOG_COMMON_BUTTON_FLAGS(1), // TDCBF_OK_BUTTON
        pszWindowTitle: PCWSTR(title_w.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: TD_INFORMATION_ICON,
        },
        pszMainInstruction: PCWSTR(main_w.as_ptr()),
        pszContent: PCWSTR(content_w.as_ptr()),
        cButtons: 0,
        pButtons: std::ptr::null(),
        nDefaultButton: 0,
        cRadioButtons: 0,
        pRadioButtons: std::ptr::null(),
        nDefaultRadioButton: 0,
        pszVerificationText: PCWSTR::null(),
        pszExpandedInformation: PCWSTR::null(),
        pszExpandedControlText: PCWSTR::null(),
        pszCollapsedControlText: PCWSTR::null(),
        Anonymous2: TASKDIALOGCONFIG_1 {
            pszFooterIcon: PCWSTR::null(),
        },
        pszFooter: PCWSTR::null(),
        pfCallback: Some(progress_callback),
        lpCallbackData: Arc::as_ptr(&state) as isize,
        cxWidth: 0,
    };

    let mut button = 0i32;
    let call_res = unsafe { TaskDialogIndirect(&cfg, Some(&mut button), None, None) };
    let _ = call_res;
    // Normally the thread has finished by the time OK becomes clickable.
    let _ = handle.join();
    let result = state
        .result
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_else(|| Err("操作被中断".into()));
    result
}