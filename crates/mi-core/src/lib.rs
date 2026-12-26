//! Cross-platform pure-Rust Xiaomi HyperConnect / Lyra LAN core.
//! Zero proprietary Xiaomi binaries, zero OpenSSL, zero FFmpeg.
//!
//! 稳定基线：mi-hyperconnect-lite v2.3.2（NiuDrop 定制版）。
//! 禁止整体升级上游；只按需合并纯局域网相关修复，详见 `../UPSTREAM.md`。
pub mod common;
pub mod config;
pub mod features;
pub mod identity;
pub mod paths;
pub mod proximity;
pub mod session;
pub mod transport;

pub const DEFAULT_DEVICE_NAME: &str = "MiHyperConnect";
pub use common::{Error, Result};
pub use config::AppConfig;
pub use features::{clipboard, mishare};
pub use identity::{
    Account, AccountRecord, AccountStore, Credentials, DeviceProfile, QrLogin, ServiceRegion,
};
pub use mi_proto as protocol;
pub use proximity::{BleDevice, WifiCapabilities};
pub use session::{ConnectOptions, LinkKind, Session};
pub use transport::discovery;
