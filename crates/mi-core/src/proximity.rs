//! Cross-platform proximity & Wi-Fi Direct capability definitions.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleDevice {
    pub address: String,
    pub name: String,
    pub short_id: String,
    pub account_prefix: Vec<u8>,
    pub device_type: u32,
}

/// Bitmask advertised in `PhysicalDevice.wifi_proto` (`lyra.proto WifiCapabilities.flags`).
///
/// Xiaomi HyperOS (CN) requires this field in `PhysicalSync` before it will even send
/// `ServiceRequest` on `pcmanager:miLyraShareTransfer`; omitting it causes an immediate
/// `LogicalClose(reason=36018)` right after authentication.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiCapabilities {
    pub flags: u32,
}

impl WifiCapabilities {
    pub const SUPPORT_P2P_STATION_COEXIST: u32 = 1 << 6;
    pub const SUPPORT_P2P: u32 = 1 << 11;
    pub const SUPPORT_BAND_5G: u32 = 1 << 12;
    pub const SUPPORT_GO: u32 = 1 << 21;
    pub const SUPPORT_GC: u32 = 1 << 22;

    /// Standard PC Wi-Fi client profile capable of joining a phone SoftAP/GO as GC
    /// alongside an existing station or Ethernet connection.
    pub fn gc_capable() -> Self {
        Self {
            flags: Self::SUPPORT_P2P_STATION_COEXIST
                | Self::SUPPORT_P2P
                | Self::SUPPORT_BAND_5G
                | Self::SUPPORT_GO
                | Self::SUPPORT_GC,
        }
    }

    pub fn physical_proto(self) -> Vec<u8> {
        use prost::Message as _;
        crate::protocol::wire::lyra::WifiCapabilities {
            flags: Some(self.flags),
        }
        .encode_to_vec()
    }

    pub fn supports_gc(self) -> bool {
        self.flags & Self::SUPPORT_GC != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message as _;

    #[test]
    fn wifi_capabilities_encodes_expected_flags() {
        let cap = WifiCapabilities::gc_capable();
        assert!(cap.supports_gc());
        let raw = cap.physical_proto();
        let decoded =
            crate::protocol::wire::lyra::WifiCapabilities::decode(raw.as_slice()).unwrap();
        assert_eq!(decoded.flags, Some(0x0060_1840));
    }
}
