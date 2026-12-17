# NiuDrop

小米手机 / 华为平板 与 Windows 电脑之间的 Wi-Fi 直传工具（Rust + GPUI），移动端无需安装 App，直接走系统原生分享。

- 小米：小米互传 / 小米澎湃 OS 互联（复用 NekoDrop 登录的小米账号）
- 华为：华为分享（局域网 UDP 5684）
- 界面参考 [NekoDrop](https://nekodrop.studiozhe.com)

## 构建

```powershell
$env:RUSTUP_HOME='D:\Program Files\rustup'; $env:CARGO_HOME='D:\Program Files\cargo'
$env:GPUI_SHADERS_DIR="$PWD\prebuilt-shaders"
$env:PATH='D:\Program Files\mingw-binutils\wrap;D:\Program Files\mingw-binutils\mingw64\bin;D:\Program Files\cargo\bin;' + $env:PATH
cargo +nightly build -p niudrop -p nekodrop-huaweishare -p nekodrop-xiaomi
```

## 许可

GNU Affero 通用公共许可证第 3 版（AGPL-3.0），见 [LICENSE](LICENSE)。
