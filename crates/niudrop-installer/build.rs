use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::write::DeflateEncoder;
use flate2::Compression;

const PAYLOAD_MAGIC: &[u8; 8] = b"NIUPAY1\0";

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("crate must live under <repo>/crates")
        .to_path_buf();
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    // Version comes from the root package's Cargo.toml ([package] section).
    let root_toml = fs::read_to_string(repo_root.join("Cargo.toml")).expect("read root Cargo.toml");
    let version = package_version(&root_toml).expect("version in root Cargo.toml");
    println!("cargo:rustc-env=NIU_APP_VERSION={version}");
    println!("cargo:rerun-if-changed={}", repo_root.join("Cargo.toml").display());

    // Locate built binaries. Prefer explicit override, then the release dir that
    // owns this build's OUT_DIR, then the historical fixed target dir.
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = env::var("NIU_PAYLOAD_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    if let Some(profile_dir) = out_dir.ancestors().nth(3) {
        candidates.push(profile_dir.to_path_buf());
    }
    candidates.push(PathBuf::from(
        r"D:\Backup\Downloads\temp\niudrop-target\release",
    ));
    let payload_dir = candidates
        .into_iter()
        .find(|dir| dir.join("NiuDrop.exe").is_file())
        .unwrap_or_else(|| {
            panic!(
                "NiuDrop.exe not found; build the workspace release binaries first \
                 or set NIU_PAYLOAD_DIR"
            )
        });

    let mut files: Vec<(String, PathBuf)> = vec![
        ("NiuDrop.exe".into(), payload_dir.join("NiuDrop.exe")),
        ("XiaoMiShare.exe".into(), payload_dir.join("XiaoMiShare.exe")),
        ("HuaweiShare.exe".into(), payload_dir.join("HuaweiShare.exe")),
        ("OPPOshare.exe".into(), payload_dir.join("OPPOshare.exe")),
        ("QuickShare.exe".into(), payload_dir.join("QuickShare.exe")),
        ("licenses/LICENSE".into(), repo_root.join("licenses/LICENSE")),
        ("licenses/LICENSE-GPL-3.0.txt".into(), repo_root.join("licenses/LICENSE-GPL-3.0.txt")),
        ("licenses/LICENSE.hyperclix.txt".into(), repo_root.join("licenses/LICENSE.hyperclix.txt")),
        ("licenses/LICENSE-MIT-MI-HYPERCONNECT-LITE.txt".into(), repo_root.join("licenses/LICENSE-MIT-MI-HYPERCONNECT-LITE.txt")),
        ("licenses/LICENSE-MIT-KCP.txt".into(), repo_root.join("licenses/LICENSE-MIT-KCP.txt")),
        ("licenses/THIRD-PARTY-NOTICES.txt".into(), repo_root.join("licenses/THIRD-PARTY-NOTICES.txt")),
        ("licenses/SOURCE.txt".into(), repo_root.join("licenses/SOURCE.txt")),
    ];
    // 独立的小卸载程序：先编译 Uninstall 二进制再打包安装器；缺失时安装器退回复制自身。
    let uninstaller = payload_dir.join("Uninstall.exe");
    println!("cargo:rerun-if-changed={}", uninstaller.display());
    if uninstaller.is_file() {
        files.push(("Uninstall.exe".into(), uninstaller));
    }
    for (name, path) in &files {
        if !path.is_file() {
            panic!("missing installer payload file {name}: {}", path.display());
        }
        println!("cargo:rerun-if-changed={}", path.display());
    }

    // Pack compressed payload into OUT_DIR/payload.bin.
    let payload_path = out_dir.join("payload.bin");
    let mut payload = Vec::new();
    payload.extend_from_slice(PAYLOAD_MAGIC);
    payload.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (name, path) in &files {
        let raw = fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&raw).unwrap();
        let compressed = enc.finish().unwrap();
        let name_bytes = name.as_bytes();
        payload.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(name_bytes);
        payload.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        payload.extend_from_slice(&(compressed.len() as u64).to_le_bytes());
        payload.extend_from_slice(&compressed);
    }
    fs::write(&payload_path, &payload).unwrap();

    // Embed icon + manifest resource.
    let icon = repo_root.join("assets").join("niu.ico");
    let manifest_path = out_dir.join("app.manifest");
    fs::write(&manifest_path, MANIFEST).unwrap();
    let rc_path = out_dir.join("installer.rc");
    let manifest_rc = manifest_path
        .display()
        .to_string()
        .replace('\\', "/");
    let icon_rc = icon.display().to_string().replace('\\', "/");
    fs::write(
        &rc_path,
        format!("1 24 \"{manifest_rc}\"\n1 ICON \"{icon_rc}\"\n"),
    )
    .unwrap();

    let windres = find_windres().expect("windres.exe not found");
    let res_obj = out_dir.join("installer.res.o");
    let status = Command::new(&windres)
        .arg("-I")
        .arg(&out_dir)
        .arg("-i")
        .arg(&rc_path)
        .arg("-o")
        .arg(&res_obj)
        .arg("-O")
        .arg("coff")
        .status()
        .expect("run windres");
    if !status.success() {
        panic!("windres failed with {status}");
    }
    println!("cargo:rustc-link-arg={}", res_obj.display());
    println!("cargo:rerun-if-changed={}", icon.display());
}

fn package_version(toml: &str) -> Option<String> {
    let mut in_package = false;
    for line in toml.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_package = t == "[package]";
            continue;
        }
        if in_package {
            if let Some(rest) = t.strip_prefix("version") {
                let rest = rest.trim_start().strip_prefix('=')?.trim();
                if let Some(v) = rest.strip_prefix('"').and_then(|s| s.split('"').next()) {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

fn find_windres() -> Option<PathBuf> {
    if let Ok(p) = env::var("NIU_WINDRES") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    for cand in [
        r"D:\Program Files\mingw-binutils\mingw64\bin\windres.exe",
        r"C:\msys64\mingw64\bin\windres.exe",
        r"C:\mingw64\bin\windres.exe",
    ] {
        let p = Path::new(cand);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Ok(path) = env::var("PATH") {
        for dir in env::split_paths(&path) {
            let p = dir.join("windres.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="amd64" name="NiuDrop.Setup" type="win32"/>
  <description>NiuDrop Setup</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="amd64" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
    </application>
  </compatibility>
</assembly>
"#;