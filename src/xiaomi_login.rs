// SPDX-License-Identifier: Apache-2.0
//! 小米账号扫码登录与 Lyra 设备证书申领。
//!
//! 网络交互全部由系统自带的 `curl.exe` 完成，凭据文件为小米账号侧的磁盘格式。

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL};
use base64::Engine;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::SigningKey;
use p256::elliptic_curve::Generate;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::EncodePrivateKey;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const SERVICE_ID: &str = "miconnect";
const ACCOUNT_BASE: &str = "https://account.xiaomi.com";
const IDM_BASE: &str = "https://idm.api.io.mi.com";
const PC_DEVICE_KIND: i32 = 4;
const REQUIRED_FILES: [&str; 5] = [
    "credentials.json",
    "device.json",
    "device-key.pem",
    "cert2.pem",
    "cert3.pem",
];

static LOGIN_EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn current_gen() -> u64 {
    LOGIN_EPOCH.load(Ordering::SeqCst)
}

pub fn cancel_login() {
    LOGIN_EPOCH.fetch_add(1, Ordering::SeqCst);
}

pub fn base_dir() -> PathBuf {
    crate::data_dir()
}

pub fn account_dir() -> PathBuf {
    base_dir().join("xiaomi-account")
}

pub fn signed_in() -> bool {
    let dir = account_dir();
    if !REQUIRED_FILES.iter().all(|name| dir.join(name).is_file()) {
        return false;
    }
    let creds = read_json(&dir.join("credentials.json"));
    let device = read_json(&dir.join("device.json"));
    let (Some(creds), Some(device)) = (creds, device) else {
        return false;
    };
    text_for(&creds, "sid", "Sid") == SERVICE_ID
        && !text_for(&creds, "user_id", "UserId").is_empty()
        && !text_for(&creds, "security", "Security").is_empty()
        && !text_for(&creds, "service_token", "ServiceToken").is_empty()
        && !text_for(&device, "device_id", "DeviceId").is_empty()
        && device_type_for(&device) == Some(PC_DEVICE_KIND as i64)
}

pub fn account_label() -> String {
    let uid = read_json(&account_dir().join("credentials.json")).and_then(|value| {
        value
            .get("user_id")
            .or_else(|| value.get("UserId"))
            .cloned()
    });
    uid.and_then(|value| match value {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    })
    .unwrap_or_else(|| "未登录".into())
}

/// 清除本机保存的小米账号资料；调用方负责先停止小米 worker。
pub fn logout() -> Result<(), String> {
    let dir = account_dir();
    if !dir.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))
}

fn read_json(path: &Path) -> Option<Value> {
    fs::read(path).ok().and_then(|raw| serde_json::from_slice(&raw).ok())
}

fn text_field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

/// 凭据文件采用小米协议栈的 snake_case 字段；同时兼容旧版本写入的 PascalCase 文件。
fn text_for(value: &Value, canonical: &str, legacy: &str) -> String {
    let current = text_field(value, canonical);
    if current.is_empty() {
        text_field(value, legacy)
    } else {
        current
    }
}

fn device_type_for(device: &Value) -> Option<i64> {
    device
        .get("device_type")
        .or_else(|| device.get("DeviceType"))
        .and_then(Value::as_i64)
}

fn required_text(value: &Value, key: &str) -> Result<String, String> {
    match value.get(key).and_then(Value::as_str) {
        Some(text) if !text.is_empty() => Ok(text.to_owned()),
        _ => Err(format!("账号接口响应缺少字段 {key}")),
    }
}

const NO_CONSOLE: u32 = 0x0800_0000;

fn curl(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("curl.exe")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(NO_CONSOLE)
        .output()
        .map_err(|err| format!("无法启动 curl.exe: {err}"))
}

fn success_output(out: std::process::Output, label: &str) -> Result<Vec<u8>, String> {
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "{label}失败（curl 退出码 {}）",
            out.status.code().unwrap_or(-1)
        ))
    }
}

fn decode_account_json(bytes: &[u8]) -> Result<Value, String> {
    let body = bytes.strip_prefix(b"&&&START&&&").unwrap_or(bytes);
    serde_json::from_slice(body).map_err(|err| format!("账号接口返回了无法解析的 JSON: {err}"))
}

fn jar_cookie(jar: &Path, wanted: &[&str]) -> Option<String> {
    let raw = fs::read_to_string(jar).ok()?;
    for line in raw.lines().map(|s| s.trim_end_matches('\r')) {
        if line.is_empty() || (line.starts_with('#') && !line.starts_with("#HttpOnly_")) {
            continue;
        }
        let columns: Vec<&str> = line.split('\t').collect();
        if columns.len() < 7 {
            continue;
        }
        if wanted.contains(&columns[5]) && !columns[6].is_empty() {
            return Some(columns[6].to_owned());
        }
    }
    None
}

fn random_fill(buf: &mut [u8]) {
    use aes_gcm::aead::rand_core::{OsRng, RngCore};
    OsRng.fill_bytes(buf);
}

fn seal_box(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|err| format!("AES-256-GCM 密钥无效: {err}"))?;
    let mut iv = [0u8; 12];
    random_fill(&mut iv);
    let sealed = cipher
        .encrypt(&Nonce::from(iv), plain)
        .map_err(|_| "载荷加密失败".to_string())?;
    let mut packet = Vec::with_capacity(iv.len() + sealed.len());
    packet.extend_from_slice(&iv);
    packet.extend_from_slice(&sealed);
    Ok(packet)
}

fn open_box(key: &[u8; 32], packet: &[u8]) -> Result<Vec<u8>, String> {
    let (iv, body) = packet
        .split_at_checked(12)
        .ok_or_else(|| "加密响应不完整：缺少 12 字节 IV".to_string())?;
    if body.len() < 16 {
        return Err("加密响应不完整：认证标签缺失".into());
    }
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|err| format!("AES-256-GCM 密钥无效: {err}"))?;
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(iv);
    cipher
        .decrypt(&Nonce::from(nonce), body)
        .map_err(|_| "加密响应校验失败".to_string())
}

#[derive(Clone)]
struct SessionCreds {
    user: String,
    c_user: String,
    security: String,
    token: String,
}

impl SessionCreds {
    fn from_credentials_json(value: &Value) -> Self {
        let mut creds = Self {
            user: String::new(),
            c_user: String::new(),
            security: String::new(),
            token: String::new(),
        };
        creds.user = text_for(value, "user_id", "UserId");
        creds.c_user = text_for(value, "c_user_id", "CUserId");
        creds.security = text_for(value, "security", "Security");
        creds.token = text_for(value, "service_token", "ServiceToken");
        creds
    }

    fn complete(&self) -> bool {
        !self.user.is_empty() && !self.security.is_empty() && !self.token.is_empty()
    }

    fn security_bytes(&self) -> Result<Vec<u8>, String> {
        B64.decode(self.security.as_bytes())
            .map_err(|err| format!("Security 字段不是有效的 Base64: {err}"))
    }

    fn cookie_header(&self) -> String {
        format!("serviceToken={}; cUserId={}", self.token, self.c_user)
    }
}

/// 带 `_nonce` / `data` / `rc4_hash__` / `signature` 的加密表单请求。
fn signed_form_post(
    creds: &SessionCreds,
    route: &str,
    plain: &[u8],
) -> Result<Value, String> {
    let mut nonce = [0u8; 12];
    random_fill(&mut nonce[..8]);
    let minutes = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 60) as u32;
    nonce[8..].copy_from_slice(&minutes.to_be_bytes());

    let security = creds.security_bytes()?;
    let mut material = Vec::with_capacity(security.len() + nonce.len());
    material.extend_from_slice(&security);
    material.extend_from_slice(&nonce);
    let key: [u8; 32] = Sha256::digest(&material).into();

    let data = B64.encode(seal_box(&key, plain)?);
    let mut salt = [0u8; 8];
    random_fill(&mut salt);
    let rc4_hash = B64.encode(salt);
    let key_b64 = B64.encode(key);
    let canonical = format!("POST&{route}&data={data}&rc4_hash__={rc4_hash}&{key_b64}");
    let signature = B64.encode(Sha256::digest(canonical.as_bytes()));

    let nonce_form = format!("_nonce={}", B64.encode(nonce));
    let data_form = format!("data={data}");
    let hash_form = format!("rc4_hash__={rc4_hash}");
    let sig_form = format!("signature={signature}");
    let cookie = creds.cookie_header();
    let url = format!("{}/app{}", IDM_BASE.trim_end_matches('/'), route);
    let out = curl(&[
        "-sS",
        "--ssl-no-revoke",
        "-m",
        "40",
        "-X",
        "POST",
        "-H",
        "User-Agent: IDM",
        "-H",
        "X-XIAOMI-PROTOCAL-FLAG: PROTOCAL-HTTPS",
        "-H",
        "MIOT-ENCRYPT-ALGORITHM: ENCRYPT-AES",
        "-H",
        "SHA-ALGORITHM: HASH-SHA256",
        "-H",
        "Content-Type: application/x-www-form-urlencoded",
        "-H",
        &format!("Cookie: {cookie}"),
        "--data-urlencode",
        &nonce_form,
        "--data-urlencode",
        &data_form,
        "--data-urlencode",
        &hash_form,
        "--data-urlencode",
        &sig_form,
        &url,
    ])?;
    let bytes = success_output(out, "证书接口请求")?;
    let response = if bytes.first() == Some(&b'{') {
        bytes
    } else {
        let text = String::from_utf8_lossy(&bytes);
        let packed = B64
            .decode(text.trim().as_bytes())
            .map_err(|err| format!("证书接口返回的 Base64 无法解码: {err}"))?;
        open_box(&key, &packed)?
    };
    let root: Value = serde_json::from_slice(&response)
        .map_err(|err| format!("证书接口 JSON 无法解析: {err}"))?;
    if root.get("code").and_then(Value::as_i64).unwrap_or(-1) != 0 {
        return Err(format!(
            "证书接口拒绝请求: {}",
            root.get("description")
                .and_then(Value::as_str)
                .unwrap_or("没有说明")
        ));
    }
    Ok(root.get("result").cloned().unwrap_or(Value::Null))
}

fn cert_from_result(result: &Value) -> Result<String, String> {
    required_text(result, "cert")
}

// ---- 最小 DER 编码器，用于生成 PKCS#10 证书请求 ----

fn der_length(length: usize) -> Vec<u8> {
    if length < 0x80 {
        vec![length as u8]
    } else if length <= 0xff {
        vec![0x81, length as u8]
    } else {
        vec![0x82, (length >> 8) as u8, length as u8]
    }
}

fn der_wrap(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::with_capacity(body.len() + 4);
    encoded.push(tag);
    encoded.extend_from_slice(&der_length(body.len()));
    encoded.extend_from_slice(body);
    encoded
}

fn der_concat(parts: &[Vec<u8>]) -> Vec<u8> {
    let total: usize = parts.iter().map(Vec::len).sum();
    let mut joined = Vec::with_capacity(total);
    for part in parts {
        joined.extend_from_slice(part);
    }
    joined
}

fn der_utf8_string(text: &str) -> Vec<u8> {
    der_wrap(0x0c, text.as_bytes())
}

fn der_object_id(bytes: &[u8]) -> Vec<u8> {
    der_wrap(0x06, bytes)
}

const OID_COMMON_NAME: [u8; 3] = [0x55, 0x04, 0x03];
const OID_EC_PUBLIC_KEY: [u8; 7] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_PRIME256V1: [u8; 8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_ECDSA_SHA256: [u8; 8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];

fn pem_wrap(label: &str, der: &[u8]) -> String {
    let encoded = B64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn build_csr(common_name: &str, signing: &SigningKey, public_point: &[u8]) -> String {
    let name_entry = der_wrap(
        0x30,
        &der_concat(&[
            der_object_id(&OID_COMMON_NAME),
            der_utf8_string(common_name),
        ]),
    );
    let subject = der_wrap(0x30, &der_wrap(0x31, &name_entry));

    let algorithm = der_wrap(
        0x30,
        &der_concat(&[
            der_object_id(&OID_EC_PUBLIC_KEY),
            der_object_id(&OID_PRIME256V1),
        ]),
    );
    let mut point = vec![0u8];
    point.extend_from_slice(public_point);
    let spki = der_wrap(
        0x30,
        &der_concat(&[algorithm, der_wrap(0x03, &point)]),
    );

    let request_info = der_wrap(
        0x30,
        &der_concat(&[
            der_wrap(0x02, &[0x00]),
            subject,
            spki,
            der_wrap(0xa0, &[]),
        ]),
    );
    let signature: p256::ecdsa::Signature = signing.sign(&request_info);
    let mut signature_bits = vec![0u8];
    signature_bits.extend_from_slice(signature.to_der().as_bytes());
    let signature_algorithm = der_wrap(0x30, &der_object_id(&OID_ECDSA_SHA256));
    let csr = der_wrap(
        0x30,
        &der_concat(&[
            request_info,
            signature_algorithm,
            der_wrap(0x03, &signature_bits),
        ]),
    );
    pem_wrap("CERTIFICATE REQUEST", &csr)
}

fn device_cn(user: &str, device_id: &str, device_type: i32) -> String {
    let did_hash = B64URL.encode(Sha256::digest(device_id.as_bytes()));
    let account_input = format!("{did_hash}{user}");
    let account_hash = B64URL.encode(Sha256::digest(account_input.as_bytes()));
    format!("lyra.{account_hash}.{did_hash}.{device_type}")
}

fn write_text(path: &Path, content: &str, what: &str) -> Result<(), String> {
    fs::write(path, content.as_bytes()).map_err(|err| format!("无法写入{what}: {err}"))
}

fn provision_device(
    creds: &SessionCreds,
    dir: &Path,
    device_type: i32,
    prefix: &str,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|err| format!("无法创建账号目录: {err}"))?;

    let credentials_doc = json!({
        "sid": SERVICE_ID,
        "user_id": creds.user,
        "c_user_id": creds.c_user,
        "security": creds.security,
        "service_token": creds.token,
    });
    write_text(
        &dir.join("credentials.json"),
        &serde_json::to_string(&credentials_doc).map_err(|err| err.to_string())?,
        "账号凭据",
    )?;

    let level2 = signed_form_post(
        creds,
        "/appgateway/miot/miconnect_server/MiconnectService/common/lv2Cert",
        b"{}",
    )?;
    write_text(&dir.join("cert2.pem"), &cert_from_result(&level2)?, "二级证书")?;

    let device_id = format!("{prefix}-{}", Uuid::new_v4().simple());
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let device_doc = json!({
        "device_id": device_id,
        "device_type": device_type,
        "created_epoch": created,
    });
    write_text(
        &dir.join("device.json"),
        &serde_json::to_string(&device_doc).map_err(|err| err.to_string())?,
        "设备信息",
    )?;

    let secret = p256::SecretKey::generate();
    let private_der = secret
        .to_pkcs8_der()
        .map_err(|err| format!("无法导出设备私钥: {err}"))?;
    write_text(
        &dir.join("device-key.pem"),
        &pem_wrap("PRIVATE KEY", private_der.as_bytes()),
        "设备私钥",
    )?;

    let signing = SigningKey::from(&secret);
    let public = secret.public_key().to_sec1_point(false);
    let csr = build_csr(
        &device_cn(&creds.user, &device_id, device_type),
        &signing,
        public.as_bytes(),
    );
    write_text(&dir.join("device.csr.pem"), &csr, "证书请求")?;

    let did_digest = B64URL.encode(Sha256::digest(device_id.as_bytes()));
    let mut request_body = serde_json::to_vec(&json!({
        "did": did_digest,
        "deviceType": device_type,
        "csr": csr,
    }))
    .map_err(|err| err.to_string())?;
    request_body.push(b'\n');
    let level3 = signed_form_post(
        creds,
        "/appgateway/miot/miconnect_server/MiconnectService/common/lyra/getCert",
        &request_body,
    )?;
    write_text(&dir.join("cert3.pem"), &cert_from_result(&level3)?, "设备证书")?;
    Ok(())
}

fn epoch_matches(epoch: u64) -> bool {
    current_gen() == epoch
}

fn emit(tx: &Sender<(u8, Value)>, epoch: u64, payload: Value) {
    if epoch_matches(epoch) {
        let _ = tx.send((0, payload));
    }
}

fn curl_login_step(label: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = curl(args)?;
    success_output(out, label)
}

fn acquire_qr_handle(jar: &Path) -> Result<(String, String, PathBuf, u64), String> {
    let jar_path = jar.to_string_lossy().to_string();
    let entry = format!("{ACCOUNT_BASE}/pass/serviceLogin?sid={SERVICE_ID}&_json=true");
    let body = curl_login_step(
        "读取登录入口",
        &["-sS", "-L", "--ssl-no-revoke", "-m", "30", "-c", &jar_path, &entry],
    )?;
    let initial = decode_account_json(&body)?;

    let sid = required_text(&initial, "sid")?;
    let qs = required_text(&initial, "qs")?;
    let callback = required_text(&initial, "callback")?;
    let service_param = required_text(&initial, "serviceParam")?;
    let sign = required_text(&initial, "_sign")?;
    let sid_arg = format!("sid={sid}");
    let qs_arg = format!("qs={qs}");
    let callback_arg = format!("callback={callback}");
    let service_arg = format!("serviceParam={service_param}");
    let sign_arg = format!("_sign={sign}");

    let qr_body = curl_login_step(
        "申请二维码参数",
        &[
            "-sS",
            "-L",
            "--ssl-no-revoke",
            "-m",
            "45",
            "-b",
            &jar_path,
            "-c",
            &jar_path,
            "--get",
            &format!("{ACCOUNT_BASE}/longPolling/loginUrl"),
            "--data-urlencode",
            &sid_arg,
            "--data-urlencode",
            &qs_arg,
            "--data-urlencode",
            &callback_arg,
            "--data-urlencode",
            &service_arg,
            "--data-urlencode",
            &sign_arg,
            "--data-urlencode",
            "_qrsize=400",
            "--data-urlencode",
            "_locale=zh_CN",
            "--data-urlencode",
            "_hasLogo=false",
        ],
    )?;
    let ticket = decode_account_json(&qr_body)?;
    if ticket.get("code").and_then(Value::as_i64).unwrap_or(0) != 0 {
        return Err("小米服务拒绝了二维码初始化请求".into());
    }
    let qr_url = required_text(&ticket, "qr")?;
    let poll_url = required_text(&ticket, "lp")?;
    let lifetime = ticket
        .get("timeout")
        .and_then(Value::as_i64)
        .unwrap_or(180)
        .clamp(30, 600) as u64;
    Ok((qr_url, poll_url, jar.to_path_buf(), lifetime))
}

fn download_qr_image(qr_url: &str, jar: &Path, target: &Path) -> Result<(), String> {
    let jar_path = jar.to_string_lossy().to_string();
    let target_path = target.to_string_lossy().to_string();
    let _ = curl_login_step(
        "下载二维码图片",
        &[
            "-sS",
            "-L",
            "--ssl-no-revoke",
            "-m",
            "45",
            "-b",
            &jar_path,
            "-c",
            &jar_path,
            "-o",
            &target_path,
            qr_url,
        ],
    )?;
    if target.is_file() {
        Ok(())
    } else {
        Err("二维码图片未写入磁盘".into())
    }
}

fn wait_for_scan(
    jar: &Path,
    poll_url: &str,
    lifetime: u64,
    epoch: u64,
) -> Result<Value, String> {
    let jar_path = jar.to_string_lossy().to_string();
    let deadline = Instant::now() + Duration::from_secs(lifetime);
    loop {
        if !epoch_matches(epoch) {
            return Err("已取消扫码".into());
        }
        let left = deadline.saturating_duration_since(Instant::now()).as_secs();
        if left == 0 {
            return Err("登录二维码已过期，请重新点击扫码登录".into());
        }
        let budget = left.min(50).max(1).to_string();
        let out = curl(&[
            "-sS",
            "-L",
            "--ssl-no-revoke",
            "--max-time",
            &budget,
            "-b",
            &jar_path,
            "-c",
            &jar_path,
            poll_url,
        ])?;
        if !out.status.success() {
            // 28 表示本轮长轮询到期，继续等待下一轮。
            if out.status.code() == Some(28) {
                continue;
            }
            return Err(format!(
                "等待扫码时网络请求失败（curl 退出码 {}）",
                out.status.code().unwrap_or(-1)
            ));
        }
        if out.stdout.is_empty() {
            continue;
        }
        let answer = decode_account_json(&out.stdout)?;
        if answer.get("code").and_then(Value::as_i64).is_some_and(|code| code != 0) {
            return Err("手机端未同意登录".into());
        }
        return Ok(answer);
    }
}

fn complete_callback(jar: &Path, target: &str) -> Result<(), String> {
    let jar_path = jar.to_string_lossy().to_string();
    let _ = curl_login_step(
        "完成登录回调",
        &[
            "-sS",
            "-L",
            "--ssl-no-revoke",
            "-m",
            "30",
            "-b",
            &jar_path,
            "-c",
            &jar_path,
            target,
        ],
    )?;
    Ok(())
}

fn sign_in_session(
    tx: &Sender<(u8, Value)>,
    epoch: u64,
) -> Result<String, String> {
    let dir = account_dir();
    fs::create_dir_all(&dir).map_err(|err| format!("无法创建账号缓存目录: {err}"))?;
    let jar = dir.join("login-cookies.txt");
    let _ = fs::remove_file(&jar);

    let (qr_url, poll_url, _, lifetime) = acquire_qr_handle(&jar)?;
    let qr_png = dir.join("qr.png");
    download_qr_image(&qr_url, &jar, &qr_png)?;
    if !epoch_matches(epoch) {
        return Err("已取消扫码".into());
    }
    emit(
        tx,
        epoch,
        json!({"event": "mi_login_qr", "path": qr_png.to_string_lossy(), "gen": epoch}),
    );

    let approved = wait_for_scan(&jar, &poll_url, lifetime, epoch)?;
    if let Some(code) = approved.get("code").and_then(Value::as_i64) {
        if code != 0 {
            return Err("手机端未同意登录".into());
        }
    }
    let location = required_text(&approved, "location")?;
    complete_callback(&jar, &location)?;

    let token = jar_cookie(&jar, &["miconnect_serviceToken", "serviceToken"])
        .ok_or_else(|| "登录完成后未找到 serviceToken Cookie".to_string())?;
    let creds = SessionCreds {
        user: text_field(&approved, "userId"),
        c_user: text_field(&approved, "cUserId"),
        security: text_field(&approved, "ssecurity"),
        token,
    };
    if !creds.complete() {
        return Err("账号登录结果缺少必要凭据".into());
    }
    provision_device(&creds, &dir, PC_DEVICE_KIND, "windows")?;
    let _ = fs::remove_file(&jar);
    Ok(creds.user)
}

pub fn self_test_register() -> Result<String, String> {
    let path = account_dir().join("credentials.json");
    let raw = fs::read_to_string(&path).map_err(|err| format!("读取凭据失败: {err}"))?;
    let parsed: Value =
        serde_json::from_str(&raw).map_err(|err| format!("凭据 JSON 无法解析: {err}"))?;
    let creds = SessionCreds::from_credentials_json(&parsed);
    let scratch = std::env::temp_dir().join("niudrop_reg_test");
    let _ = fs::remove_dir_all(&scratch);
    provision_device(&creds, &scratch, PC_DEVICE_KIND, "windows")?;
    let cert_len = fs::metadata(scratch.join("cert3.pem"))
        .map(|m| m.len())
        .unwrap_or(0);
    let csr_len = fs::metadata(scratch.join("device.csr.pem"))
        .map(|m| m.len())
        .unwrap_or(0);
    Ok(format!("ok cert3_len={cert_len} csr_len={csr_len}"))
}

pub fn spawn_login(tx: Sender<(u8, Value)>) {
    let epoch = LOGIN_EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || match sign_in_session(&tx, epoch) {
        Ok(uid) => emit(
            &tx,
            epoch,
            json!({"event": "mi_login_ok", "uid": uid, "gen": epoch}),
        ),
        Err(message) => {
            if epoch_matches(epoch) && message != "已取消扫码" {
                let _ = tx.send((0, json!({"event": "mi_login_err", "msg": message, "gen": epoch})));
            }
        }
    });
}