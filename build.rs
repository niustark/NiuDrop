fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/niu.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out.join("app_icon.o");
    // 优先找真实的 mingw windres；PATH 里的封装器可能在工具链搬家后失效
    let windres = std::env::var_os("NIU_WINDRES")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            [
                r"D:\Program Files\mingw-binutils\mingw64\bin\windres.exe",
                r"D:\Tools\mingw-binutils\mingw64\bin\windres.exe",
            ]
            .iter()
            .map(std::path::PathBuf::from)
            .find(|p| p.exists())
        })
        .unwrap_or_else(|| std::path::PathBuf::from("windres"));
    let status = std::process::Command::new(&windres)
        .args(["assets/app.rc", "-O", "coff", "-o"])
        .arg(&obj)
        .status();
    match status {
        Ok(st) if st.success() => {
            println!("cargo:rustc-link-arg={}", obj.display());
        }
        Ok(st) => println!("cargo:warning=windres failed: {st}"),
        Err(e) => println!("cargo:warning=windres not found: {e}"),
    }

    // 把两个 worker 内嵌进主程序，保证 NiuDrop.exe 可以单文件独立运行
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".into());
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| manifest.join("target"));
    for (name, env_key) in [
        ("nekodrop-huaweishare.exe", "NIU_EMBED_HW"),
        ("nekodrop-xiaomi.exe", "NIU_EMBED_XM"),
    ] {
        let candidates = [
            target_dir.join(&profile).join(name),
            target_dir.join("debug").join(name),
        ];
        let src = candidates.iter().find(|p| p.exists());
        match src {
            Some(p) => {
                let dst = out.join(name);
                std::fs::copy(p, &dst).unwrap_or_else(|e| panic!("copy worker failed: {e}"));
                println!("cargo:rerun-if-changed={}", p.display());
                println!("cargo:rustc-env={}={}", env_key, dst.display());
            }
            None => panic!(
                "缺少 {}：请先编译 nekodrop-huaweishare 与 nekodrop-xiaomi 再编译 niudrop（示例：cargo build -p nekodrop-huaweishare -p nekodrop-xiaomi）",
                name
            ),
        }
    }
}