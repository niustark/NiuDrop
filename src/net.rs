// SPDX-License-Identifier: Apache-2.0
//! 统一的 WinHTTP 请求与流式下载封装。
//! 反馈接口、更新清单读取和安装包下载共用这一套连接、TLS、超时与读取逻辑。

/// 解析后的 HTTP(S) 地址；明文 http 只允许本机回环（便于本地调试更新流程）
#[derive(Clone, Debug)]
pub(crate) struct UrlParts {
    pub(crate) secure: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) path: String,
}

pub(crate) fn parse_http_url(url: &str) -> Option<UrlParts> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host_port.is_empty() || host_port.contains('@') {
        return None;
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (host_port, if scheme == "https" { 443 } else { 80 }),
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host.contains(|c: char| c.is_whitespace()) {
        return None;
    }
    let loopback = host == "127.0.0.1" || host == "localhost" || host == "[::1]";
    let secure = scheme == "https";
    if !secure && !loopback {
        return None;
    }
    Some(UrlParts {
        secure,
        host,
        port,
        path: path.to_string(),
    })
}

/// 一次请求的分阶段超时（毫秒）
#[derive(Clone, Copy)]
pub(crate) struct Timeouts {
    resolve: i32,
    connect: i32,
    send: i32,
    receive: i32,
}

impl Timeouts {
    /// 反馈接口：短超时，避免阻塞后台同步线程
    pub(crate) const API: Self = Self {
        resolve: 5000,
        connect: 5000,
        send: 8000,
        receive: 12000,
    };
    /// 更新清单：快速失败，R2 失败后回退官网
    pub(crate) const UPDATE: Self = Self {
        resolve: 4000,
        connect: 4000,
        send: 4000,
        receive: 6000,
    };
    /// 安装包下载：允许较慢的移动网络
    pub(crate) const DOWNLOAD: Self = Self {
        resolve: 8000,
        connect: 8000,
        send: 15000,
        receive: 30000,
    };
}

#[cfg(windows)]
struct Handle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// 已经收到响应头的请求；正文由调用方按需循环读取（普通接口一次读完，下载边读边写盘）
pub(crate) struct ResponseStream {
    // 必须同时持有 session / connect / request 句柄：关闭父句柄会让请求句柄失效。
    // 字段按声明顺序析构：先关 request，再关 connect，最后关 session。
    #[cfg(windows)]
    request: Handle,
    #[cfg(windows)]
    _connect: Handle,
    #[cfg(windows)]
    _session: Handle,
    status: u32,
    content_length: Option<u64>,
}

impl ResponseStream {
    pub(crate) fn status(&self) -> u32 {
        self.status
    }

    pub(crate) fn content_length(&self) -> Option<u64> {
        self.content_length
    }

    /// 读取下一段正文；返回 `Ok(0)` 表示读取结束。
    pub(crate) fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Networking::WinHttp::WinHttpReadData;
            let mut got = 0u32;
            if unsafe {
                WinHttpReadData(
                    self.request.0,
                    buf.as_mut_ptr() as *mut core::ffi::c_void,
                    buf.len() as u32,
                    &mut got,
                )
            } == 0
            {
                return Err("读取响应失败".into());
            }
            Ok(got as usize)
        }
        #[cfg(not(windows))]
        {
            let _ = buf;
            Err("当前平台不支持".into())
        }
    }
}

#[cfg(windows)]
fn open_request(
    parts: &UrlParts,
    method: &str,
    headers: &str,
    body: Option<&[u8]>,
    timeouts: Timeouts,
) -> Result<ResponseStream, String> {
    use crate::win_util::wide;
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_SECURE_PROTOCOLS,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    };

    let agent = wide("NiuDrop");
    let host_w = wide(&parts.host);
    let path_w = wide(&parts.path);
    let verb = wide(method);
    let headers_w = wide(headers);
    let (body_ptr, body_len) = match body {
        Some(b) if !b.is_empty() => (
            b.as_ptr() as *const core::ffi::c_void,
            b.len() as u32,
        ),
        _ => (std::ptr::null(), 0),
    };
    let flags = if parts.secure { WINHTTP_FLAG_SECURE } else { 0 };

    unsafe {
        let session = Handle(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("无法初始化网络".into());
        }
        // 所有 HTTPS 请求统一只允许 TLS 1.2（与自动更新下载保持一致）
        if parts.secure {
            let mut tls: u32 = 0x0000_0800;
            let _ = WinHttpSetOption(
                session.0,
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                (&mut tls as *mut u32).cast(),
                4,
            );
        }
        let _ = WinHttpSetTimeouts(
            session.0,
            timeouts.resolve,
            timeouts.connect,
            timeouts.send,
            timeouts.receive,
        );
        let connect = Handle(WinHttpConnect(session.0, host_w.as_ptr(), parts.port, 0));
        if connect.0.is_null() {
            return Err("无法连接服务器".into());
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("无法创建请求".into());
        }
        if WinHttpSendRequest(
            request.0,
            headers_w.as_ptr(),
            headers_w.len().saturating_sub(1) as u32,
            body_ptr,
            body_len,
            body_len,
            0,
        ) == 0
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
        {
            return Err("请求失败，请检查网络后重试".into());
        }

        let mut status = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut _ as *mut core::ffi::c_void,
            &mut status_len,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err("无法读取响应状态".into());
        }

        let mut content_length = None;
        let mut cl = [0u16; 64];
        let mut cl_len = (cl.len() * 2) as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            std::ptr::null(),
            cl.as_mut_ptr().cast(),
            &mut cl_len,
            std::ptr::null_mut(),
        ) != 0
        {
            let chars = (cl_len as usize / 2).min(cl.len());
            let text = String::from_utf16_lossy(&cl[..chars]);
            if let Ok(n) = text.trim_end_matches('\0').trim().parse::<u64>()
                && n > 0
            {
                content_length = Some(n);
            }
        }

        Ok(ResponseStream {
            request,
            _connect: connect,
            _session: session,
            status,
            content_length,
        })
    }
}

/// 发起 GET 请求并返回可流式读取的响应。
pub(crate) fn open_stream(
    parts: &UrlParts,
    headers: &str,
    timeouts: Timeouts,
) -> Result<ResponseStream, String> {
    #[cfg(windows)]
    {
        open_request(parts, "GET", headers, None, timeouts)
    }
    #[cfg(not(windows))]
    {
        let _ = (parts, headers, timeouts);
        Err("当前平台不支持".into())
    }
}

/// 发起一次完整请求并读取正文，返回 `(HTTP 状态码, 正文)`。
/// 非 2xx 响应也会返回状态码和正文，由调用方决定错误提示。
pub(crate) fn request(
    parts: &UrlParts,
    method: &str,
    headers: &str,
    body: Option<&[u8]>,
    timeouts: Timeouts,
    max_response_bytes: usize,
) -> Result<(u32, Vec<u8>), String> {
    #[cfg(windows)]
    {
        let mut resp = open_request(parts, method, headers, body, timeouts)?;
        let status = resp.status;
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let got = resp.read(&mut buf)?;
            if got == 0 {
                break;
            }
            if out.len() + got > max_response_bytes {
                return Err("响应内容过大".into());
            }
            out.extend_from_slice(&buf[..got]);
        }
        Ok((status, out))
    }
    #[cfg(not(windows))]
    {
        let _ = (parts, method, headers, body, timeouts, max_response_bytes);
        Err("当前平台不支持".into())
    }
}