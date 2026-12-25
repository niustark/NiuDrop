// SPDX-License-Identifier: Apache-2.0
//! 版本比较与官网 version.json 更新检查。

use serde_json::{json, Value};
use std::sync::mpsc::Sender;
use crate::LANZOU_URL;

/// 比较版本号 a 是否大于 b（取前三段数字，忽略 v 前缀和预发布后缀）
pub(crate) fn version_gt(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|x| !x.is_empty())
            .take(3)
            .map(|x| x.parse().unwrap_or(0))
            .collect()
    };
    let (pa, pb) = (parse(a), parse(b));
    for i in 0..3 {
        let x = *pa.get(i).unwrap_or(&0);
        let y = *pb.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 使用系统自带 WinHTTP 发起 HTTPS GET，不再依赖外部 curl.exe 子进程。
#[cfg(windows)]
fn https_get(host: &str, path: &str, headers: &str) -> Result<String, ()> {
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts,
    };
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let agent = wide("NiuDrop");
    let host_w = wide(host);
    let path_w = wide(path);
    let verb = wide("GET");
    let headers_w = wide(headers);
    unsafe {
        let session = Handle(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err(());
        }
        let _ = WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 6000);
        let connect = Handle(WinHttpConnect(session.0, host_w.as_ptr(), 443, 0));
        if connect.0.is_null() {
            return Err(());
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err(());
        }
        let ok = WinHttpSendRequest(
            request.0,
            headers_w.as_ptr(),
            headers_w.len() as u32 - 1,
            std::ptr::null(),
            0,
            0,
            0,
        );
        if ok == 0 || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err(());
        }
        let mut status = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut _ as *mut core::ffi::c_void,
            &mut len,
            std::ptr::null_mut(),
        ) == 0
            || status != 200
        {
            return Err(());
        }
        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut got = 0u32;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                &mut got,
            ) == 0
            {
                return Err(());
            }
            if got == 0 {
                break;
            }
            body.extend_from_slice(&buf[..got as usize]);
            if body.len() > 4 * 1024 * 1024 {
                return Err(());
            }
        }
        String::from_utf8(body).map_err(|_| ())
    }
}

#[cfg(not(windows))]
fn https_get(_host: &str, _path: &str, _headers: &str) -> Result<String, ()> {
    Err(())
}

/// 请求官网 version.json，返回最新可用版本（tag、下载地址、是否预览版）
pub(crate) fn fetch_latest_update() -> Result<Option<(String, String, bool)>, ()> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = format!("/version.json?t={stamp}");
    let text = https_get(
        "niudrop.9niu.top",
        &path,
        "User-Agent: NiuDrop\r\nAccept: application/json\r\nCache-Control: no-cache\r\n",
    )?;
    let v: Value = serde_json::from_str(&text).map_err(|_| ())?;
    let raw = v
        .get("version")
        .or_else(|| v.get("tag"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        return Err(());
    }
    let clean = raw.trim_start_matches(['v', 'V']);
    let cur = env!("CARGO_PKG_VERSION");
    if !version_gt(clean, cur) {
        return Ok(None);
    }
    let tag = if raw.starts_with(['v', 'V']) {
        raw.to_string()
    } else {
        format!("v{clean}")
    };
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .unwrap_or(LANZOU_URL)
        .to_string();
    let pre = v
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(clean.contains('-'));
    Ok(Some((tag, url, pre)))
}

pub(crate) fn send_update_event(
    tx: &Sender<(u8, Value)>,
    tag: String,
    url: String,
    pre: bool,
) {
    let _ = tx.send((
        0,
        json!({
            "event": "update",
            "tag": tag,
            "url": url,
            "prerelease": pre
        }),
    ));
}

pub(super) fn spawn_update_check(tx: Sender<(u8, Value)>, manual: bool) {
    std::thread::spawn(move || match fetch_latest_update() {
        Ok(Some((tag, url, pre))) => {
            send_update_event(&tx, tag.clone(), url, pre);
            if manual {
                let _ = tx.send((
                    0,
                    json!({"event": "update_result", "msg": format!("发现新版本 {tag}")}),
                ));
            }
        }
        Ok(None) => {
            if manual {
                let cur = env!("CARGO_PKG_VERSION");
                let _ = tx.send((
                    0,
                    json!({"event": "update_result", "msg": format!("当前已是最新版本 v{cur}")}),
                ));
            }
        }
        Err(()) => {
            if manual {
                let _ = tx.send((
                    0,
                    json!({"event": "update_result", "msg": "检查更新失败，请检查网络后重试"}),
                ));
            }
        }
    });
}

