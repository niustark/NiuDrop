// SPDX-License-Identifier: Apache-2.0
//! 安装、卸载和防火墙规则三个可执行文件共用的宽字符工具。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}