// SPDX-License-Identifier: GPL-3.0-only
//! 发布 Quick Share 唤醒广播，让 Android 端在「接收」界面开始 mDNS 广播。
//! 广播内容参考 NearDrop PROTOCOL.md：
//! Service UUID 0xFE2C，Service Data 前缀 fc 12 8e 01 42 + 9 字节 0，再追加 10 字节随机数。

// BLE 传统广播仅 31 字节：flags(3) + Service Data(1+1+2+24=28) 刚好占满，
// 因此不再额外写 LocalName / ServiceUuids 列表，UUID 0xFE2C 已包含在 0x16 数据段开头。
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisement, BluetoothLEAdvertisementDataSection,
    BluetoothLEAdvertisementPublisher,
};
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

fn start_inner(_device_name: &str) -> Result<BluetoothLEAdvertisementPublisher, String> {
    let mut bytes = Vec::with_capacity(26);
    // Service Data AD 结构：前 2 字节为 16-bit UUID（小端），随后是厂商广播数据
    bytes.extend_from_slice(&0xFE2Cu16.to_le_bytes());
    bytes.extend_from_slice(&[0xfc, 0x12, 0x8e, 0x01, 0x42, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut rnd = [0u8; 10];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut rnd);
    bytes.extend_from_slice(&rnd);

    let writer = DataWriter::new().map_err(|e| format!("创建 BLE 数据缓冲失败: {e}"))?;
    writer
        .WriteBytes(&bytes)
        .map_err(|e| format!("写入 BLE 数据失败: {e}"))?;
    let ibuf = writer
        .DetachBuffer()
        .map_err(|e| format!("导出 BLE 数据缓冲失败: {e}"))?;
    let section = BluetoothLEAdvertisementDataSection::Create(0x16, &ibuf)
        .map_err(|e| format!("创建 BLE 广播段失败: {e}"))?;

    let adv = BluetoothLEAdvertisement::new().map_err(|e| format!("创建 BLE 广播失败: {e}"))?;
    adv.DataSections()
        .and_then(|v| v.Append(&section))
        .map_err(|e| format!("添加 BLE 广播段失败: {e}"))?;

    let publisher =
        BluetoothLEAdvertisementPublisher::Create(&adv).map_err(|e| format!("创建 BLE 发布器失败: {e}"))?;
    publisher
        .Start()
        .map_err(|e| format!("启动 BLE 广播失败: {e}"))?;
    Ok(publisher)
}

/// 后台线程持续持有发布器；失败只记录日志，不影响 mDNS 主流程。
pub fn start(device_name: String) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let keep = match start_inner(&device_name) {
            Ok(p) => {
                eprintln!("Quick Share BLE 唤醒广播已启动");
                Some(p)
            }
            Err(e) => {
                eprintln!("Quick Share BLE 唤醒广播未启动（仅使用局域网 mDNS）: {e}");
                None
            }
        };
        loop {
            std::thread::park();
            let _ = &keep;
        }
    });
}