// SPDX-License-Identifier: Apache-2.0
//! 主程序内共用的 Win32 辅助函数。

/// 把 Rust 字符串编码成以 NUL 结尾的 UTF-16，供 Win32 `*W` API 使用。
#[allow(dead_code)]
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}