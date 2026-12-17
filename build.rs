fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/niu.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out.join("app_icon.o");
    let status = std::process::Command::new("windres")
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
}