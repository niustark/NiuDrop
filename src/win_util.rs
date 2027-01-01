// SPDX-License-Identifier: Apache-2.0
//! 主程序内共用的 Win32 辅助函数。

/// 把 Rust 字符串编码成以 NUL 结尾的 UTF-16，供 Win32 `*W` API 使用。
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(pv_reserved: *const core::ffi::c_void, co_init: u32) -> i32;
    fn CoUninitialize();
}

/// 在后台线程里以 STA 初始化 COM，离开作用域时自动反初始化。
#[cfg(windows)]
pub(crate) struct ComSta(bool);

#[cfg(windows)]
impl ComSta {
    pub(crate) fn init() -> Self {
        let hr = unsafe { CoInitializeEx(std::ptr::null(), 0x2) };
        Self(hr >= 0)
    }
}

#[cfg(windows)]
impl Drop for ComSta {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}