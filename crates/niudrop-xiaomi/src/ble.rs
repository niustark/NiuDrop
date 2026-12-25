// SPDX-License-Identifier: MIT
//! HyperOS 2 MiShare 的 BLE 广播（Windows WinRT）。
//!
//! HyperOS 2 的 `PCBleManager` 扫描小米公司 ID `0x038F` 的厂商数据，
//! 并使用 `PCManufacturePacket` 解析出设备昵称与设备 ID；这里按该布局
//! 持续广播，并在发布器异常退出时自动重启。

use base64::Engine as _;
use std::sync::Mutex;
use std::time::Duration;
use windows::core::{Error, Result};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisement, BluetoothLEAdvertisementDataSection,
    BluetoothLEAdvertisementPublisher, BluetoothLEAdvertisementPublisherStatus,
    BluetoothLEManufacturerData,
};
use windows::Storage::Streams::{DataWriter, IBuffer};

const XIAOMI_COMPANY_ID: u16 = 0x038F;
static ACTIVE: Mutex<Option<BluetoothLEAdvertisementPublisher>> = Mutex::new(None);

fn step<T>(r: Result<T>, what: &str) -> std::result::Result<T, String> {
    r.map_err(|e: Error| format!("{what}: {e}"))
}

/// 由 Lyra 短 ID（8 位十六进制）得到 16 位 BLE 设备号。
fn derive_device_id(short_hex: &str) -> [u8; 2] {
    let bytes = hex::decode(short_hex).unwrap_or_default();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let b = encoded.as_bytes();
    if b.len() < 4 {
        return [0, 0];
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => c & 0x0f,
    };
    let hi = (nibble(b[0]) << 4) | nibble(b[1]);
    [hi, 0]
}

/// 构造 `PCManufacturePacket` 负载。
fn packet(nickname: &str, device_id: u16) -> Vec<u8> {
    let mut out = vec![0x0d, 0x11, 0x10, 0x11];
    let nick = nickname.as_bytes();
    let n = nick.len().min(15);
    out.push(((n as u8) << 4) | 0x03);
    out.extend_from_slice(&nick[..n]);
    out.push(0x24); // TLV type 4，长度 2：设备 ID（小端）
    out.extend_from_slice(&device_id.to_le_bytes());
    // TLV type 8：app0 能力块（状态=1，feature=1，vendor=0）
    out.extend_from_slice(&[0x38, 0x50, 0x01, 0x00]);
    out
}

fn as_buffer(bytes: &[u8]) -> std::result::Result<IBuffer, String> {
    let writer = step(DataWriter::new(), "DataWriter::new")?;
    step(writer.WriteBytes(bytes), "WriteBytes")?;
    step(writer.DetachBuffer(), "DetachBuffer")
}

fn publish(short_hex: &str, nickname: &str) -> std::result::Result<(), String> {
    let id = derive_device_id(short_hex);
    let device_id = u16::from_le_bytes(id);
    let name = if nickname.trim().is_empty() {
        "NiuDrop"
    } else {
        nickname
    };
    let payload = packet(name, device_id);

    let build = |raw_section: bool| -> std::result::Result<BluetoothLEAdvertisementPublisher, String> {
        let adv = step(BluetoothLEAdvertisement::new(), "Advertisement::new")?;
        if raw_section {
            let mut frame = Vec::with_capacity(payload.len() + 2);
            frame.extend_from_slice(&XIAOMI_COMPANY_ID.to_le_bytes());
            frame.extend_from_slice(&payload);
            let section =
                step(BluetoothLEAdvertisementDataSection::new(), "DataSection::new")?;
            step(section.SetDataType(0xFF), "SetDataType")?;
            step(section.SetData(&as_buffer(&frame)?), "SetData")?;
            step(adv.DataSections().and_then(|v| v.Append(&section)), "DataSections.Append")?;
        } else {
            let manufacturer = step(BluetoothLEManufacturerData::new(), "ManufacturerData::new")?;
            step(manufacturer.SetCompanyId(XIAOMI_COMPANY_ID), "SetCompanyId")?;
            step(manufacturer.SetData(&as_buffer(&payload)?), "SetData")?;
            step(
                adv.ManufacturerData().and_then(|v| v.Append(&manufacturer)),
                "ManufacturerData.Append",
            )?;
        }
        let publisher =
            step(BluetoothLEAdvertisementPublisher::Create(&adv), "Publisher::Create")?;
        step(publisher.SetUseExtendedAdvertisement(false), "SetUseExtendedAdvertisement")?;
        let _ = publisher.SetIsAnonymous(false);
        let _ = publisher.SetIncludeTransmitPowerLevel(false);
        step(publisher.Start(), "Start")?;
        Ok(publisher)
    };

    let publisher = match build(false) {
        Ok(p) => p,
        Err(first) => build(true).map_err(|second| format!("{first}; raw section: {second}"))?,
    };
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(publisher);
    Ok(())
}

/// 启动后台广播线程；线程存活期间持续保持广播。
pub fn advertise(short_hex: String, nickname: String) {
    std::thread::Builder::new()
        .name("mi-ble".into())
        .spawn(move || loop {
            if let Err(err) = publish(&short_hex, &nickname) {
                eprintln!("[xiaomi-ble] publish failed: {err}");
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let status = ACTIVE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .and_then(|p| p.Status().ok());
                let alive = matches!(
                    status,
                    Some(BluetoothLEAdvertisementPublisherStatus::Started)
                        | Some(BluetoothLEAdvertisementPublisherStatus::Waiting)
                );
                if alive {
                    continue;
                }
                if let Some(old) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = old.Stop();
                }
                break;
            }
        })
        .ok();
}