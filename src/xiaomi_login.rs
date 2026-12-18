//! 小米账号扫码登录 / 退出登录（Lyra miconnect 凭据与证书）
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL};
use base64::Engine;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::SigningKey;
use p256::elliptic_curve::rand_core::{OsRng, RngCore};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::pkcs8::EncodePrivateKey;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn current_gen() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

pub fn cancel_login() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

const SID: &str = "miconnect";
const LOGIN_URL: &str = "https://account.xiaomi.com/pass/serviceLogin";
const QR_URL: &str = "https://account.xiaomi.com/longPolling/loginUrl";
const IDM_ORIGIN: &str = "https://idm.api.io.mi.com";

pub fn base_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("nekodrop")
}

pub fn account_dir() -> PathBuf {
    base_dir().join("xiaomi-account")
}

pub fn receive_dir() -> PathBuf {
    base_dir().join("xiaomi-account-receive")
}

pub fn signed_in() -> bool {
    let d = account_dir();
    for file in [
        "credentials.json",
        "device.json",
        "device-key.pem",
        "cert2.pem",
        "cert3.pem",
    ] {
        if !d.join(file).is_file() {
            return false;
        }
    }
    let Ok(creds) = std::fs::read(d.join("credentials.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .ok_or(())
    else {
        return false;
    };
    let sid = creds["Sid"].as_str().unwrap_or("");
    let uid = scalar(&creds, "UserId");
    let security = creds["Security"].as_str().unwrap_or("");
    let token = creds["ServiceToken"].as_str().unwrap_or("");
    if sid != SID || uid.is_empty() || security.is_empty() || token.is_empty() {
        return false;
    }
    let Ok(device) = std::fs::read(d.join("device.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .ok_or(())
    else {
        return false;
    };
    let did = device["DeviceId"].as_str().unwrap_or("");
    let dtype = device["DeviceType"].as_i64().unwrap_or(0);
    !did.is_empty() && matches!(dtype, 4 | 21)
}

pub fn account_label() -> String {
    std::fs::read_to_string(account_dir().join("credentials.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            let uid = &v["UserId"];
            if let Some(n) = uid.as_u64() {
                Some(n.to_string())
            } else {
                uid.as_str().filter(|s| !s.is_empty()).map(String::from)
            }
        })
        .unwrap_or_else(|| "未登录".into())
}

/// 退出登录：停止服务后删除本机保存的小米账号凭据与证书
pub fn logout() -> Result<(), String> {
    let mut err: Option<String> = None;
    for dir in [account_dir(), receive_dir()] {
        if dir.exists() {
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                err = Some(format!("{}: {e}", dir.display()));
            }
        }
    }
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn strip_prefix(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"&&&START&&&").unwrap_or(bytes)
}

fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(strip_prefix(bytes)).map_err(|e| format!("解析响应失败: {e}"))
}

fn curl(args: &[&str]) -> Result<std::process::Output, String> {
    // CREATE_NO_WINDOW：避免每次请求 curl 都弹出黑色控制台窗口
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("curl.exe")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("启动 curl 失败: {e}"))?;
    Ok(out)
}

fn scalar(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn req_str(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| format!("小米响应缺少 {key}"))
}

fn cookie_value(jar: &Path, names: &[&str]) -> Option<String> {
    let text = std::fs::read_to_string(jar).ok()?;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || (line.starts_with('#') && !line.starts_with("#HttpOnly_")) {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 7 {
            let name = parts[5];
            let value = parts[6];
            if names.contains(&name) && !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn random_bytes(buf: &mut [u8]) {
    OsRng.fill_bytes(buf);
}

fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

fn lyra_encrypt(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("aes-gcm init: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    random_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(&Nonce::from(nonce_bytes), plaintext)
        .map_err(|_| "加密失败".to_string())?;
    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn lyra_decrypt(key: &[u8; 32], packet: &[u8]) -> Result<Vec<u8>, String> {
    if packet.len() < 28 {
        return Err("响应数据过短".into());
    }
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&packet[..12]);
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("aes-gcm init: {e}"))?;
    cipher
        .decrypt(&Nonce::from(nonce_bytes), &packet[12..])
        .map_err(|_| "响应解密失败".to_string())
}

struct Creds {
    user_id: String,
    c_user_id: String,
    security: String,
    service_token: String,
}

fn account_post(creds: &Creds, path: &str, payload: &[u8]) -> Result<Value, String> {
    let mut nonce = [0u8; 12];
    random_bytes(&mut nonce[..8]);
    let mins = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 60) as u32;
    nonce[8..12].copy_from_slice(&mins.to_be_bytes());
    let security = B64
        .decode(creds.security.as_bytes())
        .map_err(|e| format!("ssecurity 无效: {e}"))?;
    let mut key_input = Vec::with_capacity(security.len() + 12);
    key_input.extend_from_slice(&security);
    key_input.extend_from_slice(&nonce);
    let key: [u8; 32] = Sha256::digest(&key_input).into();
    let encrypted = b64(&lyra_encrypt(&key, payload)?);
    let mut hash_rand = [0u8; 8];
    random_bytes(&mut hash_rand);
    let hash = b64(&hash_rand);
    let key_b64 = b64(&key);
    let sig_src = format!("POST&{path}&data={encrypted}&rc4_hash__={hash}&{key_b64}");
    let signature = b64(&Sha256::digest(sig_src.as_bytes()));
    let nonce_b64 = b64(&nonce);
    let url = format!("{}/app{}", IDM_ORIGIN.trim_end_matches('/'), path);
    let cookie = format!(
        "serviceToken={}; cUserId={}",
        creds.service_token, creds.c_user_id
    );
    let nonce_arg = format!("_nonce={nonce_b64}");
    let data_arg = format!("data={encrypted}");
    let hash_arg = format!("rc4_hash__={hash}");
    let sig_arg = format!("signature={signature}");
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
        &nonce_arg,
        "--data-urlencode",
        &data_arg,
        "--data-urlencode",
        &hash_arg,
        "--data-urlencode",
        &sig_arg,
        &url,
    ])?;
    if !out.status.success() {
        return Err(format!(
            "小米证书请求失败 (curl {})",
            out.status.code().unwrap_or(-1)
        ));
    }
    let bytes = out.stdout;
    let clear = if bytes.first() == Some(&b'{') {
        bytes
    } else {
        let text = String::from_utf8_lossy(&bytes);
        let raw = B64
            .decode(text.trim().as_bytes())
            .map_err(|e| format!("证书响应 base64 无效: {e}"))?;
        lyra_decrypt(&key, &raw)?
    };
    let root: Value = serde_json::from_slice(&clear).map_err(|e| format!("证书响应解析失败: {e}"))?;
    if root.get("code").and_then(Value::as_i64).unwrap_or(-1) != 0 {
        return Err(format!(
            "小米账号证书申请被拒绝: {}",
            root.get("description").and_then(Value::as_str).unwrap_or("未知错误")
        ));
    }
    Ok(root.get("result").cloned().unwrap_or(Value::Null))
}

fn der_len(n: usize) -> Vec<u8> {
    if n < 128 {
        vec![n as u8]
    } else if n < 256 {
        vec![0x81, n as u8]
    } else {
        vec![0x82, (n >> 8) as u8, n as u8]
    }
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 3 + content.len());
    out.push(tag);
    out.extend_from_slice(&der_len(content.len()));
    out.extend_from_slice(content);
    out
}

fn der_oid(bytes: &[u8]) -> Vec<u8> {
    der_tlv(0x06, bytes)
}

fn to_pem(label: &str, der: &[u8]) -> String {
    let b = b64(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn make_csr(subject_cn: &str, signing: &SigningKey, public_uncompressed: &[u8]) -> Result<String, String> {
    // Subject: CN=...
    let cn_attr = der_tlv(
        0x30,
        &[
            der_oid(&[0x55, 0x04, 0x03]),
            der_tlv(0x0c, subject_cn.as_bytes()),
        ]
        .concat(),
    );
    let subject = der_tlv(0x30, &der_tlv(0x31, &cn_attr));
    // SubjectPublicKeyInfo: ecPublicKey + prime256v1
    let alg = der_tlv(
        0x30,
        &[
            der_oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]),
            der_oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]),
        ]
        .concat(),
    );
    let mut point_bits = vec![0u8];
    point_bits.extend_from_slice(public_uncompressed);
    let spki = der_tlv(0x30, &[alg.clone(), der_tlv(0x03, &point_bits)].concat());
    // CertificationRequestInfo
    let version = der_tlv(0x02, &[0x00]);
    let attributes = der_tlv(0xa0, &[]);
    let cri = der_tlv(
        0x30,
        &[version, subject, spki, attributes].concat(),
    );
    let sig: p256::ecdsa::Signature = signing.sign(&cri);
    let sig_der = sig.to_der();
    let mut sig_bits = vec![0u8];
    sig_bits.extend_from_slice(sig_der.as_bytes());
    let sig_alg = der_tlv(0x30, &der_oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02]));
    let csr = der_tlv(
        0x30,
        &[cri, sig_alg, der_tlv(0x03, &sig_bits)].concat(),
    );
    Ok(to_pem("CERTIFICATE REQUEST", &csr))
}

fn device_subject(uid: &str, device_id: &str, device_type: i32) -> String {
    let device = B64URL.encode(Sha256::digest(device_id.as_bytes()));
    let account = B64URL.encode(Sha256::digest(format!("{device}{uid}").as_bytes()));
    format!("lyra.{account}.{device}.{device_type}")
}

fn register_into(
    creds: &Creds,
    dir: &Path,
    device_type: i32,
    device_prefix: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let cred_json = json!({
        "Sid": SID,
        "UserId": creds.user_id,
        "CUserId": creds.c_user_id,
        "Security": creds.security,
        "ServiceToken": creds.service_token,
    });
    std::fs::write(
        dir.join("credentials.json"),
        serde_json::to_vec(&cred_json).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("写入凭据失败: {e}"))?;

    let cert2 = account_post(
        creds,
        "/appgateway/miot/miconnect_server/MiconnectService/common/lv2Cert",
        b"{}",
    )?;
    let cert2_pem = req_str(&cert2, "cert")?;
    std::fs::write(dir.join("cert2.pem"), cert2_pem.as_bytes())
        .map_err(|e| format!("写入 cert2 失败: {e}"))?;

    let device_id = format!("{device_prefix}-{}", Uuid::new_v4().simple());
    let created_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let device_json = json!({
        "DeviceId": device_id,
        "DeviceType": device_type,
        "CreatedEpoch": created_epoch,
    });
    std::fs::write(
        dir.join("device.json"),
        serde_json::to_vec(&device_json).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("写入设备信息失败: {e}"))?;

    let secret = p256::SecretKey::random(&mut OsRng);
    let key_der = secret
        .to_pkcs8_der()
        .map_err(|e| format!("生成设备密钥失败: {e}"))?;
    let key_pem = to_pem("PRIVATE KEY", key_der.as_bytes());
    std::fs::write(dir.join("device-key.pem"), key_pem.as_bytes())
        .map_err(|e| format!("写入设备密钥失败: {e}"))?;

    let signing = SigningKey::from(&secret);
    let public = secret.public_key().to_encoded_point(false);
    let subject = device_subject(&creds.user_id, &device_id, device_type);
    let csr_pem = make_csr(&subject, &signing, public.as_bytes())?;
    std::fs::write(dir.join("device.csr.pem"), csr_pem.as_bytes())
        .map_err(|e| format!("写入证书请求失败: {e}"))?;

    let mut payload = serde_json::to_vec(&json!({
        "did": B64URL.encode(Sha256::digest(device_id.as_bytes())),
        "deviceType": device_type,
        "csr": csr_pem,
    }))
    .map_err(|e| e.to_string())?;
    payload.push(b'\n');
    let cert3 = account_post(
        creds,
        "/appgateway/miot/miconnect_server/MiconnectService/common/lyra/getCert",
        &payload,
    )?;
    let cert3_pem = req_str(&cert3, "cert")?;
    std::fs::write(dir.join("cert3.pem"), cert3_pem.as_bytes())
        .map_err(|e| format!("写入 cert3 失败: {e}"))?;
    Ok(())
}

fn is_current(gen_id: u64) -> bool {
    GENERATION.load(Ordering::SeqCst) == gen_id
}

fn send_login_event(tx: &Sender<(u8, Value)>, gen_id: u64, v: Value) {
    if is_current(gen_id) {
        let _ = tx.send((0, v));
    }
}

fn run_login(tx: &Sender<(u8, Value)>, gen_id: u64) -> Result<String, String> {
    let dir = account_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建账号目录失败: {e}"))?;
    let jar = dir.join("login-cookies.txt");
    let _ = std::fs::remove_file(&jar);
    let jar_s = jar.to_string_lossy().to_string();
    let initial_url = format!("{LOGIN_URL}?sid={SID}&_json=true");
    let out = curl(&[
        "-sS",
        "-L",
        "--ssl-no-revoke",
        "-m",
        "30",
        "-c",
        &jar_s,
        &initial_url,
    ])?;
    if !out.status.success() {
        return Err(format!("获取小米登录信息失败 (curl {})", out.status.code().unwrap_or(-1)));
    }
    let initial = parse_json(&out.stdout)?;
    let sid = req_str(&initial, "sid")?;
    let qs = req_str(&initial, "qs")?;
    let callback = req_str(&initial, "callback")?;
    let service_param = req_str(&initial, "serviceParam")?;
    let sign = req_str(&initial, "_sign")?;
    let sid_arg = format!("sid={sid}");
    let qs_arg = format!("qs={qs}");
    let cb_arg = format!("callback={callback}");
    let sp_arg = format!("serviceParam={service_param}");
    let sign_arg = format!("_sign={sign}");
    let qr_out = curl(&[
        "-sS",
        "-L",
        "--ssl-no-revoke",
        "-m",
        "45",
        "-b",
        &jar_s,
        "-c",
        &jar_s,
        "--get",
        QR_URL,
        "--data-urlencode",
        &sid_arg,
        "--data-urlencode",
        &qs_arg,
        "--data-urlencode",
        &cb_arg,
        "--data-urlencode",
        &sp_arg,
        "--data-urlencode",
        &sign_arg,
        "--data-urlencode",
        "_qrsize=400",
        "--data-urlencode",
        "_locale=zh_CN",
        "--data-urlencode",
        "_hasLogo=false",
    ])?;
    if !qr_out.status.success() {
        return Err(format!("获取登录二维码失败 (curl {})", qr_out.status.code().unwrap_or(-1)));
    }
    let qr_json = parse_json(&qr_out.stdout)?;
    if qr_json.get("code").and_then(Value::as_i64).unwrap_or(0) != 0 {
        return Err("小米登录二维码初始化被拒绝".into());
    }
    let qr_endpoint = req_str(&qr_json, "qr")?;
    let lp = req_str(&qr_json, "lp")?;
    let timeout_secs = qr_json
        .get("timeout")
        .and_then(Value::as_i64)
        .unwrap_or(180)
        .clamp(30, 600) as u64;
    let img_path = dir.join("qr.png");
    let img_s = img_path.to_string_lossy().to_string();
    let img_out = curl(&[
        "-sS",
        "-L",
        "--ssl-no-revoke",
        "-m",
        "45",
        "-b",
        &jar_s,
        "-c",
        &jar_s,
        "-o",
        &img_s,
        &qr_endpoint,
    ])?;
    if !img_out.status.success() || !img_path.is_file() {
        return Err("下载登录二维码失败".into());
    }
    if !is_current(gen_id) {
        return Err("已取消扫码".into());
    }
    send_login_event(
        tx,
        gen_id,
        json!({"event": "mi_login_qr", "path": img_s, "gen": gen_id}),
    );

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut authorized: Option<Value> = None;
    while Instant::now() < deadline {
        if !is_current(gen_id) {
            return Err("已取消扫码".into());
        }
        let remaining = deadline.saturating_duration_since(Instant::now()).as_secs();
        if remaining == 0 {
            break;
        }
        let max_time = remaining.min(50).max(1).to_string();
        let out = curl(&[
            "-sS",
            "-L",
            "--ssl-no-revoke",
            "--max-time",
            &max_time,
            "-b",
            &jar_s,
            "-c",
            &jar_s,
            &lp,
        ])?;
        if !out.status.success() {
            let code = out.status.code().unwrap_or(-1);
            // curl 28 = 长轮询本轮超时，继续下一轮直到二维码过期
            if code == 28 {
                continue;
            }
            return Err(format!("扫码状态轮询失败 (curl {code})"));
        }
        if out.stdout.is_empty() {
            continue;
        }
        let v = parse_json(&out.stdout)?;
        if let Some(code) = v.get("code").and_then(Value::as_i64) {
            if code != 0 {
                return Err("小米账号未授权登录".into());
            }
        }
        authorized = Some(v);
        break;
    }
    let Some(auth) = authorized else {
        return Err("登录二维码已过期，请重新点击扫码登录".into());
    };
    if let Some(code) = auth.get("code").and_then(Value::as_i64) {
        if code != 0 {
            return Err("小米账号未授权登录".into());
        }
    }
    let location = req_str(&auth, "location")?;
    let cb_out = curl(&[
        "-sS",
        "-L",
        "--ssl-no-revoke",
        "-m",
        "30",
        "-b",
        &jar_s,
        "-c",
        &jar_s,
        &location,
    ])?;
    if !cb_out.status.success() {
        return Err("小米登录回调失败".into());
    }
    let service_token = cookie_value(&jar, &["miconnect_serviceToken"])
        .or_else(|| cookie_value(&jar, &["serviceToken"]))
        .ok_or_else(|| "登录未返回 serviceToken".to_string())?;
    let creds = Creds {
        user_id: scalar(&auth, "userId"),
        c_user_id: scalar(&auth, "cUserId"),
        security: scalar(&auth, "ssecurity"),
        service_token,
    };
    if creds.user_id.is_empty() || creds.security.is_empty() || creds.service_token.is_empty() {
        return Err("登录返回的账号信息不完整".into());
    }
    let uid = creds.user_id.clone();
    // 注册发送端身份（电脑）
    register_into(&creds, &account_dir(), 4, "windows")?;
    // 注册接收端身份（手机→电脑），失败不阻塞发送端
    let _ = register_into(&creds, &receive_dir(), 21, "windows-receiver");
    let _ = std::fs::remove_file(&jar);
    Ok(uid)
}

pub fn self_test_register() -> Result<String, String> {
    let dir = account_dir();
    let text = std::fs::read_to_string(dir.join("credentials.json"))
        .map_err(|e| format!("read credentials: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("parse credentials: {e}"))?;
    let creds = Creds {
        user_id: scalar(&v, "UserId"),
        c_user_id: scalar(&v, "CUserId"),
        security: scalar(&v, "Security"),
        service_token: scalar(&v, "ServiceToken"),
    };
    let tmp = std::env::temp_dir().join("niudrop_reg_test");
    let _ = std::fs::remove_dir_all(&tmp);
    register_into(&creds, &tmp, 4, "windows")?;
    let cert3 = std::fs::read_to_string(tmp.join("cert3.pem")).map_err(|e| e.to_string())?;
    Ok(format!("ok cert3_len={} csr_len={}", cert3.len(), std::fs::metadata(tmp.join("device.csr.pem")).map(|m| m.len()).unwrap_or(0)))
}

pub fn spawn_login(tx: Sender<(u8, Value)>) {
    let gen_id = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || match run_login(&tx, gen_id) {
        Ok(uid) => send_login_event(
            &tx,
            gen_id,
            json!({"event": "mi_login_ok", "uid": uid, "gen": gen_id}),
        ),
        Err(msg) => {
            if is_current(gen_id) && msg != "已取消扫码" {
                let _ = tx.send((0, json!({"event": "mi_login_err", "msg": msg, "gen": gen_id})));
            }
        }
    });
}