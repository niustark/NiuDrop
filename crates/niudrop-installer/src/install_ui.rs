// SPDX-License-Identifier: Apache-2.0
//! 安装流程专用向导对话框；仅 NiuDrop-Setup 引入。

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOGCONFIG_1,
    TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS, TASKDIALOG_FLAGS,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW,
    TDF_VERIFICATION_FLAG_CHECKED, TD_INFORMATION_ICON,
};

const BTN_CANCEL: i32 = 2;

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub enum InstallAction {
    Install { desktop: bool },
    ChangeDir,
    Cancel,
}

pub fn confirm_install(version: &str, dir: &Path) -> InstallAction {
    let title_w = wide("安装 NiuDrop");
    let main_w = wide(&format!("安装 NiuDrop {version}"));
    let content_w = wide(&format!(
        "即将安装到以下目录：\n{}\n\n升级安装会保留 data 目录中的账号与配置。",
        dir.display()
    ));
    let verify_w = wide("创建桌面快捷方式");
    let b_install = wide("开始安装");
    let b_change = wide("更改目录...");
    let b_cancel = wide("取消");
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 100,
            pszButtonText: PCWSTR(b_install.as_ptr()),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: PCWSTR(b_change.as_ptr()),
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
        dwFlags: TASKDIALOG_FLAGS(
            TDF_ALLOW_DIALOG_CANCELLATION.0
                | TDF_VERIFICATION_FLAG_CHECKED.0
                | TDF_POSITION_RELATIVE_TO_WINDOW.0,
        ),
        dwCommonButtons: TASKDIALOG_COMMON_BUTTON_FLAGS(0),
        pszWindowTitle: PCWSTR(title_w.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: TD_INFORMATION_ICON,
        },
        pszMainInstruction: PCWSTR(main_w.as_ptr()),
        pszContent: PCWSTR(content_w.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: 100,
        cRadioButtons: 0,
        pRadioButtons: std::ptr::null(),
        nDefaultRadioButton: 0,
        pszVerificationText: PCWSTR(verify_w.as_ptr()),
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
    let mut verified = BOOL(1);
    unsafe {
        match TaskDialogIndirect(
            &cfg,
            Some(&mut button),
            None,
            Some(&mut verified),
        ) {
            Ok(()) => {}
            Err(_) => return InstallAction::Cancel,
        }
    }
    match button {
        100 => InstallAction::Install {
            desktop: verified.as_bool(),
        },
        101 => InstallAction::ChangeDir,
        _ => InstallAction::Cancel,
    }
}