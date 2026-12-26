//! Pure wire formats and frozen `prost` schemas. Protocol modules never perform I/O.
//! 稳定基线：与 mi-core 一同固定在 mi-hyperconnect-lite v2.3.2，禁止整体升级上游。
pub type Result<T> = anyhow::Result<T>;

pub mod capabilities;
pub mod messages;
pub mod wire;

/// MessageCenter Networking module-1 envelope wrapper.
pub mod message_center {
    use crate::wire::lyra::{MessageCenterBody, MessageCenterNetworkingFrame};
    use prost::Message as _;

    /// Wrap a MessageCenter payload in the Networking module-1 envelope.
    pub fn networking_frame(body: &[u8]) -> Vec<u8> {
        MessageCenterNetworkingFrame {
            kind: Some(4),
            body: Some(MessageCenterBody {
                raw: Some(body.to_vec()),
            }),
        }
        .encode_to_vec()
    }
}

/// Lyra service names and trust levels.
pub mod service {
    pub const NETWORKING: &str = "00150323";
    pub const CAST: &str = "com.xiaomi.mirror:cast";
    pub const CAMERA_METADATA: &str = "com.milink.service:distributedHardware";
    pub const CAMERA_COMMAND: &str = "com.milink.service:cameraCommand";
    pub const CAMERA_P2P: &str = "com.milink.service:cameraP2P";
    pub const CLIPBOARD_PHONE: &str = "com.milink.service:universalClipboard";
    pub const CLIPBOARD_LOCAL: &str = "pcmanager:universalClipboard";
    pub const RECENT_APPS: &str = "com.xiaomi.mirror:RecentApps";
    pub const MISHARE_BASIC: &str = "com.miui.mishare.connectivity:miShareBasic";
    pub const MISHARE_TRANSFER: &str = "com.miui.mishare.connectivity:miLyraShareTransfer";
    pub const PC_MISHARE_BASIC: &str = "pcmanager:miShareBasic";
    pub const PC_MISHARE_TRANSFER: &str = "pcmanager:miLyraShareTransfer";

    pub const TRUST_PAIR: u32 = 16;
    pub const TRUST_MISHARE: u32 = 48;
}

pub(crate) fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn aes_encrypt(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    use aes_gcm::{
        Aes256Gcm, Nonce,
        aead::{Aead, KeyInit},
    };
    use rand::RngCore;
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("invalid AES-256-GCM key length"))?;
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    #[allow(deprecated)]
    let ct_and_tag = cipher
        .encrypt(Nonce::from_slice(&iv), data)
        .map_err(|_| anyhow::anyhow!("AES-256-GCM encryption failed"))?;
    let mut out = Vec::with_capacity(12 + ct_and_tag.len());
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ct_and_tag);
    Ok(out)
}
