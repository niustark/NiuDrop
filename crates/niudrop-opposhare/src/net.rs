// SPDX-License-Identifier: GPL-3.0-only
//! 局域网 HTTPS：自签证书 TLS、极简 HTTP/1.1 与 WebSocket 帧。
use base64::Engine as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, ServerConfig, SignatureScheme};
use sha1::{Digest as _, Sha1};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::TlsConnector;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

#[allow(deprecated)] // ring provider lacks post-quantum KX,但不影响局域网自签 TLS
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn make_server_config() -> Result<Arc<ServerConfig>, String> {
    let rcgen::CertifiedKey { cert, key_pair } =
        rcgen::generate_simple_self_signed(vec!["NiuDrop".to_string()])
            .map_err(|e| format!("生成 TLS 证书失败: {e}"))?;
    let cert_der: CertificateDer<'static> = cert.der().clone();
    let key_der = PrivatePkcs8KeyDer::from(key_pair.serialize_der());
    let cfg = ServerConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("创建 TLS 协议版本失败: {e}"))?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der.into())
        .map_err(|e| format!("创建 TLS 服务配置失败: {e}"))?;
    Ok(Arc::new(cfg))
}

#[derive(Debug)]
struct NoVerify;

impl ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ED25519,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
        ]
    }
}

pub fn make_client_config() -> Result<Arc<ClientConfig>, String> {
    let cfg = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("创建 TLS 协议版本失败: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoVerify))
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

pub async fn tls_connect(
    host: &str,
    port: u16,
    cfg: Arc<ClientConfig>,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    let tcp = tokio::net::TcpStream::connect((host, port))
        .await
        .map_err(|e| format!("连接对方失败: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let connector = TlsConnector::from(cfg);
    let name = ServerName::try_from("NiuDrop").map_err(|e| format!("TLS 名称无效: {e}"))?;
    connector
        .connect(name, tcp)
        .await
        .map_err(|e| format!("建立安全连接失败: {e}"))
}

pub fn ws_accept(key: &str) -> String {
    let mut h = Sha1::new();
    h.update(key.as_bytes());
    h.update(WS_GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(h.finalize())
}

pub async fn read_http_head<S: AsyncRead + Unpin>(
    stream: &mut S,
    max: usize,
) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(1024);
    let mut b = [0u8; 1];
    loop {
        let n = stream.read(&mut b).await.map_err(|e| format!("读取 HTTP 头失败: {e}"))?;
        if n == 0 {
            return Err("连接已关闭".into());
        }
        buf.push(b[0]);
        if buf.len() > max {
            return Err("HTTP 头过长".into());
        }
        if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
            return Ok(buf);
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn query_value(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_http_head(head: &[u8]) -> Result<HttpRequest, String> {
    let text = std::str::from_utf8(head).map_err(|_| "HTTP 头不是 UTF-8".to_string())?;
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or("空 HTTP 请求")?;
    let mut it = first.split_whitespace();
    let _method = it.next().ok_or("缺少 HTTP 方法")?;
    let target = it.next().ok_or("缺少 HTTP 路径")?;
    let (path, qs) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q),
        None => (target.to_string(), ""),
    };
    let query = qs
        .split('&')
        .filter(|x| !x.is_empty())
        .map(|kv| match kv.split_once('=') {
            Some((k, v)) => (pct_decode(k), pct_decode(v)),
            None => (pct_decode(kv), String::new()),
        })
        .collect();
    let mut headers = Vec::new();
    for l in lines {
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Ok(HttpRequest {
        path,
        query,
        headers,
    })
}

#[derive(Debug)]
pub enum WsFrame {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

async fn read_exact<S: AsyncRead + Unpin>(s: &mut S, buf: &mut [u8]) -> Result<(), String> {
    s.read_exact(buf).await.map_err(|e| format!("WebSocket 读取失败: {e}"))?;
    Ok(())
}

/// 读取一个完整 WebSocket 消息；自动应答 ping 并合并分片。返回 None 表示连接关闭。
pub async fn read_ws_message<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    expect_masked: bool,
    max_len: usize,
) -> Result<Option<WsFrame>, String> {
    let mut accumulated: Option<(u8, Vec<u8>)> = None;
    loop {
        let mut h = [0u8; 2];
        read_exact(stream, &mut h).await?;
        let fin = h[0] & 0x80 != 0;
        let opcode = h[0] & 0x0f;
        let masked = h[1] & 0x80 != 0;
        let mut len = (h[1] & 0x7f) as u64;
        if masked != expect_masked {
            return Err("WebSocket 掩码方向错误".into());
        }
        if len == 126 {
            let mut b = [0u8; 2];
            read_exact(stream, &mut b).await?;
            len = u16::from_be_bytes(b) as u64;
        } else if len == 127 {
            let mut b = [0u8; 8];
            read_exact(stream, &mut b).await?;
            len = u64::from_be_bytes(b);
        }
        if len > max_len as u64 {
            return Err("WebSocket 消息过长".into());
        }
        let mut mask = [0u8; 4];
        if masked {
            read_exact(stream, &mut mask).await?;
        }
        let mut payload = vec![0u8; len as usize];
        read_exact(stream, &mut payload).await?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        match opcode {
            0x8 => return Ok(Some(WsFrame::Close)),
            0x9 => {
                write_ws_frame(stream, 0xA, &payload, !expect_masked).await?;
                continue;
            }
            0xA => continue,
            0x0 => {
                let Some((orig, buf)) = accumulated.as_mut() else {
                    return Err("意外的 WebSocket 延续帧".into());
                };
                if buf.len() + payload.len() > max_len {
                    return Err("WebSocket 消息过长".into());
                }
                buf.extend_from_slice(&payload);
                if fin {
                    let op = *orig;
                    let data = accumulated.take().unwrap().1;
                    return match op {
                        0x1 => Ok(Some(WsFrame::Text(String::from_utf8_lossy(&data).into_owned()))),
                        _ => Ok(Some(WsFrame::Binary(data))),
                    };
                }
            }
            0x1 | 0x2 => {
                if fin {
                    if opcode == 0x1 {
                        return Ok(Some(WsFrame::Text(String::from_utf8_lossy(&payload).into_owned())));
                    }
                    return Ok(Some(WsFrame::Binary(payload)));
                }
                accumulated = Some((opcode, payload));
            }
            _ => return Err("未知 WebSocket 操作码".into()),
        }
    }
}

pub async fn write_ws_frame<S: AsyncWrite + Unpin>(
    stream: &mut S,
    opcode: u8,
    payload: &[u8],
    masked: bool,
) -> Result<(), String> {
    let mut head = Vec::with_capacity(14);
    head.push(0x80 | (opcode & 0x0f));
    let mask_bit = if masked { 0x80 } else { 0 };
    if payload.len() < 126 {
        head.push(mask_bit | payload.len() as u8);
    } else if payload.len() <= 0xFFFF {
        head.push(mask_bit | 126);
        head.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        head.push(mask_bit | 127);
        head.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    if masked {
        let mask = [0x37u8, 0xfa, 0x21, 0x3d];
        head.extend_from_slice(&mask);
        let mut body = payload.to_vec();
        for (i, b) in body.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
        stream.write_all(&head).await.map_err(|e| e.to_string())?;
        stream.write_all(&body).await.map_err(|e| e.to_string())?;
    } else {
        stream.write_all(&head).await.map_err(|e| e.to_string())?;
        stream.write_all(payload).await.map_err(|e| e.to_string())?;
    }
    stream.flush().await.map_err(|e| e.to_string())
}

pub async fn write_ws_text<S: AsyncWrite + Unpin>(
    stream: &mut S,
    text: &str,
    masked: bool,
) -> Result<(), String> {
    write_ws_frame(stream, 0x1, text.as_bytes(), masked).await
}

pub async fn ws_connect_client<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    host: &str,
    port: u16,
) -> Result<(), String> {
    let key_raw: [u8; 16] = rand::random();
    let key = base64::engine::general_purpose::STANDARD.encode(key_raw);
    let req = format!(
        "GET /websocket HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    let head = read_http_head(stream, 16 * 1024).await?;
    let first_line = std::str::from_utf8(&head)
        .ok()
        .and_then(|s| s.lines().next())
        .unwrap_or("");
    if !first_line.contains(" 101 ") {
        return Err(format!("控制通道握手失败: {first_line}"));
    }
    Ok(())
}