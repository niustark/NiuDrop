// SPDX-License-Identifier: Apache-2.0
//! Setup 与独立卸载程序共用的命令行参数解析。

pub(crate) fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

pub(crate) fn has_flag(args: &[String], key: &str) -> bool {
    args.iter().any(|a| a == key)
}