// SPDX-License-Identifier: Apache-2.0
//! 协议标识与显示名的唯一来源。

pub(crate) const XIAOMI: &str = "xiaomi";
pub(crate) const HUAWEI: &str = "huawei";
pub(crate) const OPPO: &str = "oppo";
pub(crate) const QUICKSHARE: &str = "quickshare";

/// 协议标识与界面显示名；反馈分类、首页设备标签和设置页默认设备共用。
pub(crate) const PROTOCOLS: [(&str, &str); 4] = [
    (XIAOMI, "小米互传"),
    (HUAWEI, "华为分享"),
    (OPPO, "互传联盟"),
    (QUICKSHARE, "Quick Share"),
];

pub(crate) fn label(proto: &str) -> Option<&'static str> {
    PROTOCOLS
        .iter()
        .find(|(id, _)| *id == proto)
        .map(|(_, label)| *label)
}

/// 用于界面展示；未知协议不冒充成其他协议。
pub(crate) fn label_or_unknown(proto: &str) -> &'static str {
    label(proto).unwrap_or("未知协议")
}