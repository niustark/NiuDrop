//! Camera hardware metadata envelopes backed by `features.proto`.
use crate::Result;
use crate::epoch_ms;
pub use crate::wire::features::{CameraBody, CameraEnvelope, HardwareInfo};
use anyhow::Context;
use prost::Message as _;

pub const METADATA_CATEGORY: &str = "CATEG:com.xiaomi.dist.hardware.service:hardware_service:cmd";

pub fn metadata_request(own_id: &str, device_type: u64) -> Vec<u8> {
    CameraEnvelope {
        version: Some(1),
        own_id: Some(own_id.to_owned()),
        timestamp: Some(epoch_ms()),
        category: Some(METADATA_CATEGORY.to_owned()),
        seq_id: Some(1),
        packet_type: Some(1),
        response_code: None,
        body: Some(CameraBody {
            code: Some(3000011),
            action: Some(3),
            device_type: Some(device_type),
            service_name: Some("HardwareService".to_owned()),
            ..Default::default()
        }),
    }
    .encode_to_vec()
}

pub fn hardware_message(
    own_id: &str,
    hardware: &HardwareInfo,
    device_type: u64,
    action: u64,
) -> Vec<u8> {
    // SET_DEFAULT/RESET_DEFAULT are one-way MESSAGE packets (packet_type = 0).
    let mut normalized = hardware.clone();
    normalized.kind.get_or_insert(0);
    normalized.device_type.get_or_insert(0);
    CameraEnvelope {
        version: Some(1),
        own_id: Some(own_id.to_owned()),
        timestamp: Some(epoch_ms()),
        category: Some(METADATA_CATEGORY.to_owned()),
        seq_id: None,
        packet_type: Some(0),
        response_code: None,
        body: Some(CameraBody {
            code: Some(3000011),
            action: Some(action),
            sub_action: (action == 5).then_some(1),
            device_type: Some(device_type),
            service_name: Some("HardwareService".to_owned()),
            flag: Some(1),
            hardware: vec![normalized],
            status: None,
        }),
    }
    .encode_to_vec()
}

/// Empty hardware metadata response sent by the PC peer.
pub fn metadata_response(
    own_id: &str,
    seq_id: u64,
    device_type: u64,
    action: u64,
    status: u64,
) -> Vec<u8> {
    CameraEnvelope {
        version: Some(1),
        own_id: Some(own_id.to_owned()),
        timestamp: Some(epoch_ms()),
        category: Some(METADATA_CATEGORY.to_owned()),
        seq_id: (seq_id != 0).then_some(seq_id),
        packet_type: Some(2),
        response_code: Some(1),
        body: Some(CameraBody {
            code: Some(3000011),
            action: Some(action),
            device_type: Some(device_type),
            service_name: Some("HardwareService".to_owned()),
            status: (status != 0).then_some(status),
            ..Default::default()
        }),
    }
    .encode_to_vec()
}

pub fn hardware_from_envelope(env: &CameraEnvelope, index: usize) -> Result<HardwareInfo> {
    let body = env.body.as_ref().context("Camera envelope missing body")?;
    let mut hardware = body
        .hardware
        .get(index)
        .cloned()
        .context("Phone did not expose the selected camera hardware")?;
    if hardware.device_id().is_empty() && !env.own_id().is_empty() {
        hardware.device_id = env.own_id.clone();
    }
    if hardware.device_type() == 0 && body.device_type() != 0 {
        hardware.device_type = body.device_type;
    }
    Ok(hardware)
}
