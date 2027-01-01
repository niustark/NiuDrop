// SPDX-License-Identifier: Apache-2.0
//! 版本比较、更新检查与安装包自动下载（R2 直链 + SHA-256 校验 + 静默安装）。

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc::Sender};
use crate::LANZOU_URL;
use crate::net::{self, Timeouts, parse_http_url};
use crate::win_util::wide;

/// R2 上的更新清单，优先使用；缺失或没有更新时回退到官网 version.json。
const MANIFEST_URL: &str = "https://dl-niudrop.9niu.top/latest.json";
const SITE_VERSION_URL: &str = "https://niudrop.9niu.top/version.json";
/// 安装包体积上限，超过即视为异常响应
const MAX_PACKAGE_BYTES: u64 = 160 * 1024 * 1024;
/// 安装包体积下限，挡住错误页/空响应
const MIN_PACKAGE_BYTES: u64 = 1024 * 1024;

/// 直链下载信息：地址、期望的 SHA-256 与体积
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DownloadTarget {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// 一次可用更新的全部信息
#[derive(Clone, Debug)]
pub(crate) struct UpdateInfo {
    /// 带 v 前缀的版本号，例如 v0.4.4
    pub tag: String,
    /// 发布页（蓝奏云），无直链时退回到这里手动下载
    pub page: String,
    pub prerelease: bool,
    /// 有直链且带校验和时才允许一键更新
    pub download: Option<DownloadTarget>,
}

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

/// 把 URL 末尾的文件名提取出来，只保留安全字符
fn file_name_from_url(url: &str) -> Option<String> {
    let name = url.split(['?', '#']).next()?.rsplit('/').next()?.trim();
    if name.is_empty() || name.len() > 120 {
        return None;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    name.to_ascii_lowercase()
        .ends_with(".exe")
        .then(|| name.to_string())
}

/// 解析清单或更新事件中的直链对象；缺地址、校验和不合法或不是 .exe 时返回 None（只能手动下载）
fn parse_download_value(d: &Value) -> Option<DownloadTarget> {
    let url = d.get("url").and_then(Value::as_str)?.trim().to_string();
    parse_http_url(&url)?;
    let sha = d
        .get("sha256")
        .and_then(Value::as_str)?
        .trim()
        .to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // 只有地址本身指向 .exe 时才当作直链，站点分享页不会误判
    file_name_from_url(&url)?;
    let size = d.get("size").and_then(Value::as_u64).unwrap_or(0);
    if size > MAX_PACKAGE_BYTES {
        return None;
    }
    Some(DownloadTarget { url, sha256: sha, size })
}

/// 解析清单里的直链信息；缺地址或缺 64 位校验和时返回 None（只能手动下载）
fn parse_download(v: &Value) -> Option<DownloadTarget> {
    let d = v.get("download").filter(|d| d.is_object()).unwrap_or(v);
    parse_download_value(d)
}

/// 把一份清单（R2 latest.json 或官网 version.json）解析成更新信息
fn parse_manifest(v: &Value, current: &str) -> Option<UpdateInfo> {
    let raw = v
        .get("version")
        .or_else(|| v.get("tag"))
        .and_then(Value::as_str)?
        .trim();
    if raw.is_empty() {
        return None;
    }
    let clean = raw.trim_start_matches(['v', 'V']);
    if !version_gt(clean, current) {
        return None;
    }
    let tag = if raw.starts_with(['v', 'V']) {
        raw.to_string()
    } else {
        format!("v{clean}")
    };
    let page = v
        .get("page")
        .or_else(|| v.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| u.starts_with("https://") && file_name_from_url(u).is_none())
        .unwrap_or(LANZOU_URL)
        .to_string();
    let prerelease = v
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(clean.contains('-'));
    Some(UpdateInfo {
        tag,
        page,
        prerelease,
        download: parse_download(v),
    })
}

fn fetch_manifest(url: &str) -> Result<Value, ()> {
    let parts = parse_http_url(url).ok_or(())?;
    let (status, body) = net::request(
        &parts,
        "GET",
        "User-Agent: NiuDrop\r\nAccept: application/json\r\nCache-Control: no-cache\r\n",
        None,
        Timeouts::UPDATE,
        4 * 1024 * 1024,
    )
    .map_err(|_| ())?;
    if status != 200 {
        return Err(());
    }
    let text = String::from_utf8(body).map_err(|_| ())?;
    serde_json::from_str(&text).map_err(|_| ())
}

/// 检查更新的清单地址：默认 R2 清单 + 官网 version.json，可用环境变量指向本机调试地址
fn manifest_urls() -> Vec<String> {
    if let Ok(custom) = std::env::var("NIUDROP_UPDATE_MANIFEST") {
        let custom = custom.trim().to_string();
        if parse_http_url(&custom).is_some() {
            return vec![custom];
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    vec![
        MANIFEST_URL.to_string(),
        format!("{SITE_VERSION_URL}?t={stamp}"),
    ]
}

/// 读取最新版本信息：优先 R2 清单，其次官网 version.json，取版本更高的那个。
pub(crate) fn fetch_latest_update() -> Result<Option<UpdateInfo>, ()> {
    let current = env!("CARGO_PKG_VERSION");
    let sources = manifest_urls();
    let mut best: Option<UpdateInfo> = None;
    let mut parsed = Vec::new();
    let mut any_ok = false;
    for url in &sources {
        let Ok(v) = fetch_manifest(url) else { continue };
        any_ok = true;
        let Some(info) = parse_manifest(&v, current) else { continue };
        let newer = best
            .as_ref()
            .map(|b| {
                version_gt(
                    info.tag.trim_start_matches(['v', 'V']),
                    b.tag.trim_start_matches(['v', 'V']),
                )
            })
            .unwrap_or(true);
        if newer {
            best = Some(info.clone());
        }
        parsed.push(info);
    }
    if best.is_none() && !any_ok {
        return Err(());
    }
    // 版本来自一处、直链来自另一处时合并起来；复用首轮已取回的清单，不再重复联网
    if let Some(info) = best.as_mut()
        && info.download.is_none()
            && let Some(download) = parsed
                .iter()
                .find(|other| other.tag == info.tag && other.download.is_some())
                .and_then(|other| other.download.clone())
            {
                info.download = Some(download);
            }
    Ok(best)
}

pub(crate) fn send_update_event(tx: &Sender<(u8, Value)>, info: &UpdateInfo, manual: bool) {
    let _ = tx.send((
        0,
        json!({
            "event": "update",
            "tag": info.tag,
            "page": info.page,
            "prerelease": info.prerelease,
            // 手动检查更新时，即使关掉了自动检查也要允许一键更新
            "manual": manual,
            "download": info.download.as_ref().map(|d| json!({
                "url": d.url,
                "sha256": d.sha256,
                "size": d.size,
            })),
        }),
    ));
}

/// 从 `update` 事件里还原更新信息
pub(crate) fn update_info_from_event(v: &Value) -> Option<UpdateInfo> {
    let tag = v.get("tag").and_then(Value::as_str)?.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let page = v
        .get("page")
        .or_else(|| v.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .unwrap_or(LANZOU_URL)
        .to_string();
    let download = v.get("download").and_then(parse_download_value);
    Some(UpdateInfo {
        tag,
        page,
        prerelease: v.get("prerelease").and_then(Value::as_bool).unwrap_or(false),
        download,
    })
}

pub(super) fn spawn_update_check(tx: Sender<(u8, Value)>, manual: bool) {
    std::thread::spawn(move || match fetch_latest_update() {
        Ok(Some(info)) => {
            send_update_event(&tx, &info, manual);
            if manual {
                let _ = tx.send((
                    0,
                    json!({"event": "update_result", "msg": format!("发现新版本 {}", info.tag)}),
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

// ---------- 安装包下载 ----------

fn download_dir() -> PathBuf {
    std::env::temp_dir().join("NiuDrop").join("update")
}

/// 流式下载到 dest，边下边通过事件上报百分比
fn download_to(
    url: &str,
    dest: &Path,
    expect: u64,
    cancel: &AtomicBool,
    tx: &Sender<(u8, Value)>,
) -> Result<(), String> {
    let parts = parse_http_url(url).ok_or_else(|| "下载地址无效".to_string())?;
    let mut stream = net::open_stream(
        &parts,
        "User-Agent: NiuDrop\r\nAccept: application/octet-stream\r\nCache-Control: no-cache\r\n",
        Timeouts::DOWNLOAD,
    )
    .map_err(|_| "下载请求失败，请检查网络".to_string())?;
    if stream.status() != 200 {
        return Err(format!(
            "更新服务器返回异常（HTTP {}）",
            stream.status()
        ));
    }
    let mut total = expect;
    if let Some(n) = stream.content_length()
        && n > 0 {
            total = n;
        }
    if total > MAX_PACKAGE_BYTES {
        return Err("安装包体积异常，已中止下载".into());
    }
    let mut file = std::fs::File::create(dest).map_err(|e| format!("无法写入临时文件：{e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut done: u64 = 0;
    let mut last_pct: i32 = -1;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(dest);
            return Err("canceled".into());
        }
        let got = match stream.read(&mut buf) {
            Ok(n) => n,
            Err(_) => {
                let _ = std::fs::remove_file(dest);
                return Err("下载中断，请稍后重试".into());
            }
        };
        if got == 0 {
            break;
        }
        file.write_all(&buf[..got])
            .map_err(|e| format!("写入安装包失败：{e}"))?;
        done += got as u64;
        if done > MAX_PACKAGE_BYTES {
            let _ = std::fs::remove_file(dest);
            return Err("安装包体积异常，已中止下载".into());
        }
        let pct = if total > 0 {
            done.min(total).saturating_mul(100).checked_div(total).unwrap_or(0) as i32
        } else {
            -1
        };
        if pct != last_pct {
            last_pct = pct;
            let _ = tx.send((
                0,
                json!({
                    "event": "update_progress",
                    "percent": pct.max(0),
                    "done": done,
                    "total": total.max(done),
                }),
            ));
        }
    }
    file.flush().map_err(|e| format!("写入安装包失败：{e}"))?;
    drop(file);
    if done < MIN_PACKAGE_BYTES {
        let _ = std::fs::remove_file(dest);
        return Err("安装包不完整，请重试".into());
    }
    if total > 0 && done < total {
        let _ = std::fs::remove_file(dest);
        return Err("安装包下载不完整，请重试".into());
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("读取安装包失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("读取安装包失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

/// 后台下载安装包：校验通过后发 `update_downloaded`，失败发 `update_failed`。
pub(crate) fn spawn_download(
    version: String,
    target: DownloadTarget,
    tx: Sender<(u8, Value)>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let dir = download_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            let _ = tx.send((0, json!({"event": "update_failed", "msg": "无法创建临时目录"})));
            return;
        }
        let name = file_name_from_url(&target.url)
            .unwrap_or_else(|| format!("NiuDrop-Setup-{}.exe", version.trim_start_matches(['v', 'V'])));
        let dest = dir.join(name);
        let _ = std::fs::remove_file(&dest);

        if let Err(error) = download_to(&target.url, &dest, target.size, &cancel, &tx) {
            if error == "canceled" || cancel.load(Ordering::Relaxed) {
                let _ = tx.send((0, json!({"event": "update_canceled"})));
            } else {
                let _ = tx.send((0, json!({"event": "update_failed", "msg": error})));
            }
            return;
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&dest);
            let _ = tx.send((0, json!({"event": "update_canceled"})));
            return;
        }
        match sha256_file(&dest) {
            Ok(hex) if hex.eq_ignore_ascii_case(&target.sha256) => {
                let _ = tx.send((
                    0,
                    json!({
                        "event": "update_downloaded",
                        "path": dest.to_string_lossy(),
                        "size": std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0),
                    }),
                ));
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&dest);
                let _ = tx.send((0, json!({
                    "event": "update_failed",
                    "msg": "安装包校验失败，已丢弃，请重试"
                })));
            }
            Err(error) => {
                let _ = std::fs::remove_file(&dest);
                let _ = tx.send((0, json!({"event": "update_failed", "msg": error})));
            }
        }
    });
}

// ---------- 静默安装 ----------

/// 以管理员身份静默运行安装包：装完由安装器按 `--launch` 拉起新版本。
#[cfg(windows)]
pub(crate) fn run_installer(setup: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    const SW_SHOWNORMAL: i32 = 1;
    /// 用户在 UAC 弹窗上点了“否”
    const ERROR_CANCELLED: isize = 1223;

    if !setup.is_file() {
        return Err("安装包不存在，请重新下载".into());
    }
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or_else(|| "无法确定安装目录".to_string())?;
    // 只在真正的安装目录里静默安装；开发调试时别把构建目录当安装目录写进注册表
    if !(dir.join("Uninstall.exe").is_file() || dir.join("NiuDropUninstall.exe").is_file()) {
        return Err(format!(
            "当前不是安装版目录，已跳过安装；安装包已保存在 {}",
            setup.display()
        ));
    }
    let op = wide("runas");
    let file = wide(&setup.to_string_lossy());
    let params = wide(&format!(
        "--silent --upgrade --launch --dir \"{}\"",
        dir.display()
    ));
    let work_dir = wide(&dir.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            work_dir.as_ptr(),
            SW_SHOWNORMAL,
        )
    };
    let code = result as isize;
    if code > 32 {
        Ok(())
    } else if code == ERROR_CANCELLED {
        Err("已取消管理员授权，安装包已保留，可在关于页重试".into())
    } else {
        Err(format!("无法启动安装程序（错误码 {code}）"))
    }
}

#[cfg(not(windows))]
pub(crate) fn run_installer(_setup: &Path) -> Result<(), String> {
    Err("当前平台不支持自动更新".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_handles_prefixes_and_prerelease() {
        assert!(version_gt("0.4.4", "0.4.3"));
        assert!(version_gt("v0.5.0", "0.4.99"));
        assert!(!version_gt("0.4.3", "0.4.3"));
        assert!(!version_gt("0.4.2", "0.4.3"));
        assert!(version_gt("1.0.0-beta.1", "0.9.9"));
    }

    #[test]
    fn url_parsing_rejects_plain_http_and_userinfo() {
        let parts = parse_http_url("https://dl.niudrop.9niu.top/a/b.exe?x=1").expect("valid");
        assert!(parts.secure);
        assert_eq!(parts.host, "dl.niudrop.9niu.top");
        assert_eq!(parts.port, 443);
        assert_eq!(parts.path, "/a/b.exe?x=1");
        assert!(parse_http_url("http://dl.niudrop.9niu.top/a.exe").is_none());
        assert!(parse_http_url("https://user@dl.niudrop.9niu.top/a.exe").is_none());
        // 本机回环允许明文，便于本地调试更新流程
        let local = parse_http_url("http://127.0.0.1:8899/latest.json").expect("loopback");
        assert!(!local.secure);
        assert_eq!(local.port, 8899);
    }

    #[test]
    fn download_target_needs_https_exe_url_and_checksum() {
        let ok = json!({
            "download": {
                "url": "https://dl.niudrop.9niu.top/NiuDrop-Setup-0.4.4.exe",
                "sha256": "a".repeat(64),
                "size": 6612345
            }
        });
        assert!(parse_download(&ok).is_some());

        let no_sha = json!({"download": {"url": "https://dl.niudrop.9niu.top/x.exe"}});
        assert!(parse_download(&no_sha).is_none());

        let share_page = json!({
            "url": "https://niustark.lanzoue.com/b00b65kdvi",
            "sha256": "a".repeat(64)
        });
        assert!(parse_download(&share_page).is_none());
    }

    #[test]
    fn manifest_parsing_filters_older_versions_and_keeps_page() {
        let v = json!({
            "version": "0.4.4",
            "url": "https://niustark.lanzoue.com/b00b65kdvi",
            "notes": "- 测试",
            "download": {
                "url": "https://dl.niudrop.9niu.top/NiuDrop-Setup-0.4.4.exe",
                "sha256": "b".repeat(64),
                "size": 6612345
            }
        });
        let info = parse_manifest(&v, "0.4.3").expect("should be newer");
        assert_eq!(info.tag, "v0.4.4");
        assert!(info.download.is_some());
        assert!(info.page.contains("lanzoue"));
        assert!(parse_manifest(&v, "0.4.4").is_none());
    }

    /// 走真实下载链路（需要本地 HTTP 服务，默认跳过）：
    /// NIU_TEST_MANIFEST=http://127.0.0.1:8899/latest.json cargo test -- --ignored
    #[test]
    #[ignore]
    fn download_roundtrip_against_local_manifest() {
        let manifest = std::env::var("NIU_TEST_MANIFEST").expect("NIU_TEST_MANIFEST 未设置");
        let value = fetch_manifest(&manifest).expect("清单读取失败");
        let target = parse_download(&value).expect("清单里没有可用直链");
        let dest = download_dir().join("roundtrip-test.exe");
        std::fs::create_dir_all(download_dir()).expect("创建下载目录失败");
        let _ = std::fs::remove_file(&dest);
        let cancel = AtomicBool::new(false);
        let (tx, rx) = std::sync::mpsc::channel();
        download_to(&target.url, &dest, target.size, &cancel, &tx).expect("下载失败");
        let mut events = 0;
        while let Ok((_, v)) = rx.try_recv() {
            if v["event"] == "update_progress" {
                events += 1;
            }
        }
        assert!(events > 0, "下载过程应有进度事件");
        let digest = sha256_file(&dest).expect("计算摘要失败");
        assert_eq!(digest, target.sha256, "SHA-256 与清单不一致");
        let size = std::fs::metadata(&dest).expect("读取文件失败").len();
        assert!(size >= MIN_PACKAGE_BYTES);
        let _ = std::fs::remove_file(&dest);
    }
}
