//! P2P Wi-Fi Direct medium negotiation messages backed by `crates/hyperclix-proto/proto/lyra.proto`.
use crate::Result;
use crate::wire::lyra as pb;
use anyhow::{Context, ensure};
use prost::Message as _;
use std::net::Ipv4Addr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeMedium {
    P2p,
    Lan,
}

impl UpgradeMedium {
    pub fn value(self) -> u64 {
        match self {
            Self::P2p => 32,
            Self::Lan => 0x80,
        }
    }

    pub fn is_p2p(self) -> bool {
        self == Self::P2p
    }
}

#[derive(Clone, Debug)]
pub struct WifiInfo {
    pub ssid: String,
    pub password: String,
    pub channel: u32,
    pub kcp_ip: Ipv4Addr,
    pub kcp_port: u16,
    pub client_ip: Option<Ipv4Addr>,
    pub server_mac: String,
}

#[derive(Clone, Debug)]
pub struct UpgradeOffer {
    pub server_id: Vec<u8>,
    pub medium: UpgradeMedium,
    /// Value selected by the phone from the offered `p2p_role_pair` list.
    pub role_pair: Option<u32>,
    pub wifi: WifiInfo,
}

impl UpgradeOffer {
    pub fn decode(data: &[u8]) -> Result<Option<Self>> {
        let frame = pb::LinkUpgradeFrame::decode(data)?;
        if frame.upgrade_type() != UpgradeFrameKind::ServerAvailable as u64 {
            return Ok(None);
        }
        let available = frame.server_available.unwrap_or_default();
        let config = available.config.unwrap_or_default();
        let medium = match config.medium() {
            32 => UpgradeMedium::P2p,
            0x80 | 0x100 => UpgradeMedium::Lan,
            other => anyhow::bail!("phone returned unsupported upgrade medium={other}"),
        };
        let (wifi, kcp) = if medium.is_p2p() {
            let wifi = config.wifi.unwrap_or_default();
            let kcp = wifi.kcp.clone().unwrap_or_default();
            (Some(wifi), kcp)
        } else {
            (None, config.lan_kcp.unwrap_or_default())
        };
        let kcp_ip: Ipv4Addr = kcp
            .ip()
            .parse()
            .context("phone returned invalid KCP IPv4")?;
        let kcp_port: u16 = kcp.port().try_into().context("invalid KCP port")?;
        ensure!(
            !kcp_ip.is_unspecified() && kcp_port != 0,
            "phone did not return KCP endpoint"
        );
        let role_pair = if medium.is_p2p()
            && let Some(roles) = &available.roles
        {
            let value = roles
                .entries
                .first()
                .map(|entry| entry.role_pair_type())
                .unwrap_or(0);
            ensure!(value != 0, "phone did not return P2P role pair type");
            Some(value as u32)
        } else {
            None
        };
        let (ssid, password, channel, client_ip, server_mac) = if let Some(wifi) = wifi {
            let ssid = wifi.ssid.unwrap_or_default();
            let password = wifi.password.unwrap_or_default();
            ensure!(
                !ssid.is_empty() && !password.is_empty(),
                "phone did not return P2P join credentials"
            );
            let client_ip = match wifi.client_ip.unwrap_or_default() {
                value if value.is_empty() => None,
                value => Some(
                    value
                        .parse()
                        .context("phone returned invalid static client IPv4")?,
                ),
            };
            let server_mac = wifi.server_mac.unwrap_or_default();
            ensure!(
                !server_mac.is_empty(),
                "phone auth config missing P2P server MAC"
            );
            (
                ssid,
                password,
                wifi.channel.unwrap_or(0),
                client_ip,
                server_mac,
            )
        } else {
            (String::new(), String::new(), 0, None, String::new())
        };
        Ok(Some(Self {
            server_id: available.server_id.unwrap_or_default(),
            medium,
            role_pair,
            wifi: WifiInfo {
                ssid,
                password,
                channel,
                kcp_ip,
                kcp_port,
                client_ip,
                server_mac,
            },
        }))
    }
}

/// Link upgrade frame discriminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeFrameKind {
    ServerAvailable = 1,
    ServerQuery = 2,
    ClientIntroduction = 3,
    ClientIntroductionAck = 4,
}

impl UpgradeFrameKind {
    pub fn from_u64(value: u64) -> Option<Self> {
        match value {
            1 => Some(Self::ServerAvailable),
            2 => Some(Self::ServerQuery),
            3 => Some(Self::ClientIntroduction),
            4 => Some(Self::ClientIntroductionAck),
            _ => None,
        }
    }
}

/// True when `data` is a client-introduction acknowledgement frame.
pub fn is_client_introduction_ack(data: &[u8]) -> Result<bool> {
    let frame = pb::LinkUpgradeFrame::decode(data)?;
    Ok(frame.upgrade_type() == UpgradeFrameKind::ClientIntroductionAck as u64)
}

/// Extract requested medium from an incoming `ServerQuery` frame, if present.
pub fn query_medium(data: &[u8]) -> Option<u64> {
    let frame = pb::LinkUpgradeFrame::decode(data).ok()?;
    let medium = frame.server_query?.config?.medium();
    (medium != 0).then_some(medium)
}

fn client_config(address: &str, medium: UpgradeMedium) -> pb::ClientConfig {
    pb::ClientConfig {
        medium: Some(medium.value()),
        address: Some(address.to_owned()),
    }
}

/// One GC-only P2P role-pair entry (`can_be_client = 1`, `can_be_server = 0`)
/// so role negotiation selects `Phone = GO, PC = GC` in both directions.
fn gc_only_role_frame() -> pb::P2pRolePairs {
    pb::P2pRolePairs {
        medium: Some(0x20),
        role_pair_types: Some(1),
        entries: vec![pb::P2pRolePairInfo {
            role_pair_type: Some(1),
            can_be_server: None,
            can_be_client: Some(1),
            c_link_client_type: Some(0x20),
            c_link_server_type: Some(1),
            s_link_client_type: Some(0x20),
            s_link_server_type: Some(1),
        }],
    }
}

/// Build a GC-only `ServerQuery` (`can_be_server = false`, `can_be_client = true`).
pub fn query(address: &str, medium: UpgradeMedium) -> Vec<u8> {
    pb::LinkUpgradeFrame {
        upgrade_type: Some(UpgradeFrameKind::ServerQuery as u64),
        server_query: Some(pb::ServerQuery {
            config: Some(client_config(address, medium)),
            can_be_server: None,
            can_be_client: Some(1),
            flag4: medium.is_p2p().then_some(1),
            roles: medium.is_p2p().then(gc_only_role_frame),
        }),
        ..Default::default()
    }
    .encode_to_vec()
}

/// One GO-capable P2P role-pair entry (`can_be_server = 1`) so role negotiation
/// selects `PC = GO, Phone = GC`; the phone joins the SoftAP hosted by the PC.
fn go_role_frame() -> pb::P2pRolePairs {
    pb::P2pRolePairs {
        medium: Some(0x20),
        role_pair_types: Some(1),
        entries: vec![pb::P2pRolePairInfo {
            role_pair_type: Some(1),
            can_be_server: Some(1),
            can_be_client: None,
            c_link_client_type: Some(0x20),
            c_link_server_type: Some(1),
            s_link_client_type: Some(0x20),
            s_link_server_type: Some(1),
        }],
    }
}

/// Build a GO-capable `ServerQuery` (`can_be_server = true`) asking the phone to
/// act as P2P GC client and wait for the PC's `ServerAvailable`.
pub fn query_go(address: &str, medium: UpgradeMedium) -> Vec<u8> {
    pb::LinkUpgradeFrame {
        upgrade_type: Some(UpgradeFrameKind::ServerQuery as u64),
        server_query: Some(pb::ServerQuery {
            config: Some(client_config(address, medium)),
            can_be_server: Some(1),
            can_be_client: None,
            flag4: medium.is_p2p().then_some(1),
            roles: medium.is_p2p().then(go_role_frame),
        }),
        ..Default::default()
    }
    .encode_to_vec()
}

/// Credentials + KCP endpoint of a PC-hosted Wi-Fi Direct GO.
#[derive(Clone, Debug)]
pub struct GoOffer {
    pub ssid: String,
    pub passphrase: String,
    pub channel: Option<u32>,
    pub kcp_ip: Ipv4Addr,
    pub kcp_port: u16,
    pub client_ip: Ipv4Addr,
    pub server_mac: String,
}

/// Build a `ServerAvailable` frame advertising the PC-hosted GO to the phone GC.
pub fn server_available(offer: &GoOffer, server_id: &[u8]) -> Vec<u8> {
    pb::LinkUpgradeFrame {
        upgrade_type: Some(UpgradeFrameKind::ServerAvailable as u64),
        server_available: Some(pb::ServerAvailable {
            config: Some(pb::MediumConfig {
                medium: Some(UpgradeMedium::P2p.value()),
                lan_kcp: None,
                wifi: Some(pb::WifiGroupConfig {
                    ssid: Some(offer.ssid.clone()),
                    password: Some(offer.passphrase.clone()),
                    channel: offer.channel,
                    kcp: Some(pb::KcpEndpoint {
                        ip: Some(offer.kcp_ip.to_string()),
                        port: Some(u32::from(offer.kcp_port)),
                    }),
                    client_ip: Some(offer.client_ip.to_string()),
                    server_mac: Some(offer.server_mac.clone()),
                }),
            }),
            server_id: Some(server_id.to_vec()),
            roles: Some(go_role_frame()),
        }),
        ..Default::default()
    }
    .encode_to_vec()
}

pub fn client_introduction_ack() -> Vec<u8> {
    pb::LinkUpgradeFrame {
        upgrade_type: Some(UpgradeFrameKind::ClientIntroductionAck as u64),
        client_introduction_ack: Some(pb::ClientIntroductionAck {}),
        ..Default::default()
    }
    .encode_to_vec()
}

/// True when `data` is a `ClientIntroduction` frame (upgrade sub-type 3).
pub fn is_client_introduction(data: &[u8]) -> Result<bool> {
    let frame = pb::LinkUpgradeFrame::decode(data)?;
    Ok(frame.upgrade_type() == UpgradeFrameKind::ClientIntroduction as u64)
}

pub fn introduction(
    device_id: &[u8],
    server_id: &[u8],
    address: &str,
    medium: UpgradeMedium,
) -> Vec<u8> {
    pb::LinkUpgradeFrame {
        upgrade_type: Some(UpgradeFrameKind::ClientIntroduction as u64),
        client_introduction: Some(pb::ClientIntroduction {
            device_id: Some(device_id.to_vec()),
            server_id: Some(server_id.to_vec()),
            version: Some(1),
            address: Some(address.to_owned()),
            config: Some(client_config(address, medium)),
        }),
        ..Default::default()
    }
    .encode_to_vec()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeFrame {
    pub kind: u64,
}

impl UpgradeFrame {
    pub fn decode(data: &[u8]) -> Result<Self> {
        Ok(Self {
            kind: pb::LinkUpgradeFrame::decode(data)?.upgrade_type(),
        })
    }

    pub fn kind_enum(&self) -> Option<UpgradeFrameKind> {
        UpgradeFrameKind::from_u64(self.kind)
    }
}
