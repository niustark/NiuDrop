// SPDX-License-Identifier: GPL-3.0-only
//! Windows BLE：扫描手机广播（3333/3334）、作为中心发送、作为外设接收。
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc as tokio_mpsc;
use windows::core::{GUID, HSTRING};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisement, BluetoothLEAdvertisementPublisher, BluetoothLEAdvertisementReceivedEventArgs,
    BluetoothLEAdvertisementWatcher, BluetoothLEScanningMode,
};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattCharacteristicProperties, GattClientCharacteristicConfigurationDescriptorValue,
    GattCommunicationStatus, GattDeviceService, GattLocalCharacteristic, GattLocalCharacteristicParameters,
    GattProtectionLevel, GattReadRequestedEventArgs, GattServiceProvider,
    GattServiceProviderAdvertisingParameters, GattValueChangedEventArgs, GattWriteRequestedEventArgs,
};
use windows::Devices::Bluetooth::BluetoothLEDevice;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};

pub const SERVICE_UUID: u16 = 0x9999;
pub const ADV_SERVICE_UUID: u16 = 0x8881;
pub const CHAR_STATE_READ: u16 = 0x9898;
pub const CHAR_CONTROL_NOTIFY: u16 = 0x9895;
pub const CHAR_META_WRITE: u16 = 0x9896;
pub const CHAR_STATE_READ_CENTRAL: u16 = 0x9897;
pub const CHAR_OFFER_NOTIFY_CENTRAL: u16 = 0x9898;
pub const CHAR_CANCEL: u16 = 0x9894;
pub const CHAR_EXTRA_NOTIFY: u16 = 0x9984;
pub const CHAR_EXTRA_READ: u16 = 0x9998;

fn uuid16(short: u16) -> GUID {
    GUID {
        data1: short as u32,
        data2: 0,
        data3: 0x1000,
        data4: [0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b, 0x34, 0xfb],
    }
}

const MAX_LOG: u64 = 1024 * 1024;

struct RotatingLog {
    path: Option<PathBuf>,
    old: Option<PathBuf>,
    file: Option<std::fs::File>,
    written: u64,
}

impl RotatingLog {
    fn new(filename: &str) -> Self {
        let dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data")));
        let Some(dir) = dir else {
            return Self { path: None, old: None, file: None, written: 0 };
        };
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(filename);
        let old = dir.join(format!("{filename}.old"));
        let written = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut log = Self {
            path: Some(path),
            old: Some(old),
            file: None,
            written,
        };
        if log.written >= MAX_LOG {
            log.rotate();
        }
        log
    }

    fn rotate(&mut self) {
        self.file = None;
        let (Some(path), Some(old)) = (&self.path, &self.old) else {
            return;
        };
        let _ = std::fs::remove_file(old);
        if std::fs::rename(path, old).is_ok() {
            self.written = 0;
        } else if let Ok(f) = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
        {
            // 旧日志被占用时至少截断当前文件，避免无限增长。
            self.file = Some(f);
            self.written = 0;
        }
    }

    fn write_line(&mut self, line: &str) {
        use std::io::Write;
        if self.path.is_none() {
            return;
        }
        if self.written >= MAX_LOG {
            self.rotate();
        }
        if self.file.is_none() {
            let Some(path) = &self.path else { return };
            self.file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok();
            if self.file.is_none() {
                return;
            }
        }
        if let Some(f) = self.file.as_mut() {
            if f.write_all(line.as_bytes()).is_ok() {
                self.written += line.len() as u64;
            } else {
                self.file = None;
            }
        }
    }
}

pub fn olog(msg: impl AsRef<str>) {
    static LOG: std::sync::OnceLock<Mutex<RotatingLog>> = std::sync::OnceLock::new();
    let log = LOG.get_or_init(|| Mutex::new(RotatingLog::new("op-debug.log")));
    let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    log.write_line(&format!("{ms} {}\n", msg.as_ref()));
}

fn read_buffer(buf: &IBuffer) -> Result<Vec<u8>, String> {
    let len = buf.Length().map_err(|e| format!("读取缓冲区长度失败: {e}"))? as usize;
    if len == 0 || len > 4 * 1024 * 1024 {
        return Ok(Vec::new());
    }
    let reader = DataReader::FromBuffer(buf).map_err(|e| format!("读取缓冲区失败: {e}"))?;
    let mut out = vec![0u8; len];
    reader
        .ReadBytes(&mut out)
        .map_err(|e| format!("读取缓冲区内容失败: {e}"))?;
    Ok(out)
}

fn to_buffer(bytes: &[u8]) -> Result<IBuffer, String> {
    let w = DataWriter::new().map_err(|e| format!("DataWriter 创建失败: {e}"))?;
    w.WriteBytes(bytes).map_err(|e| format!("DataWriter 写入失败: {e}"))?;
    w.DetachBuffer().map_err(|e| format!("DataWriter 取缓冲区失败: {e}"))
}

// ---------------- 扫描 ----------------

#[derive(Debug, Clone)]
pub struct BleAdvertisement {
    pub address: u64,
    pub identity: String,
    pub name: String,
}

fn parse_advertisement(args: &BluetoothLEAdvertisementReceivedEventArgs) -> Option<BleAdvertisement> {
    let address = args.BluetoothAddress().ok()?;
    let adv = args.Advertisement().ok()?;
    let mut id = String::new();
    let mut name = String::new();
    if let Ok(sections) = adv.DataSections() {
        let n = sections.Size().ok();
        for i in 0..n.unwrap_or(0) {
            let Ok(sec) = sections.GetAt(i) else { continue };
            let (Ok(dt), Ok(buf)) = (sec.DataType(), sec.Data()) else { continue };
            let Ok(data) = read_buffer(&buf) else { continue };
            match dt {
                0x16 if data.len() >= 2 => {
                    let u = u16::from_le_bytes([data[0], data[1]]);
                    if u == 0x3333 {
                        id = String::from_utf8_lossy(&data[2..]).into_owned();
                    } else if u == 0x3334 {
                        name = String::from_utf8_lossy(&data[2..]).trim_matches('\0').to_string();
                    }
                }
                0x20 if data.len() >= 4 => {
                    let u = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    if u == 0x3333 {
                        id = String::from_utf8_lossy(&data[4..]).into_owned();
                    } else if u == 0x3334 {
                        name = String::from_utf8_lossy(&data[4..]).trim_matches('\0').to_string();
                    }
                }
                _ => {}
            }
        }
    }
    if id.is_empty() {
        return None;
    }
    if name.is_empty() {
        name = adv.LocalName().ok().map(|s| s.to_string_lossy()).unwrap_or_default();
    }
    Some(BleAdvertisement {
        address,
        identity: id,
        name,
    })
}

pub fn start_scan(tx: tokio_mpsc::UnboundedSender<BleAdvertisement>) -> Result<(), String> {
    let watcher = BluetoothLEAdvertisementWatcher::new().map_err(|e| format!("创建 BLE 扫描器失败: {e}"))?;
    watcher
        .SetScanningMode(BluetoothLEScanningMode::Active)
        .map_err(|e| format!("配置 BLE 扫描失败: {e}"))?;
    watcher
        .Received(&TypedEventHandler::new(move |_sender, args: windows::core::Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
            if let Some(args) = args.as_ref() {
                if let Some(ad) = parse_advertisement(args) {
                    let _ = tx.send(ad);
                }
            }
            Ok(())
        }))
        .map_err(|e| format!("注册 BLE 扫描回调失败: {e}"))?;
    watcher.Start().map_err(|e| format!("启动 BLE 扫描失败: {e}"))?;
    // watcher 必须持续存活
    std::mem::forget(watcher);
    Ok(())
}

// ---------------- 外设（接收） ----------------

#[derive(Debug)]
pub enum BleServerEvent {
    Write(Vec<u8>),
    Subscribed,
}

pub struct BleServerHandle {
    notify_char: GattLocalCharacteristic,
    state_json: Arc<Mutex<String>>,
    busy: Arc<AtomicBool>,
}

impl BleServerHandle {
    pub fn set_busy(&self, busy: bool) {
        self.busy.store(busy, Ordering::SeqCst);
    }

    pub fn set_state_json(&self, state: String) {
        *self.state_json.lock().unwrap() = state;
    }

    pub fn notify(&self, data: &[u8]) {
        let char = self.notify_char.clone();
        let payload = data.to_vec();
        std::thread::spawn(move || {
            if let Ok(buf) = to_buffer(&payload) {
                if let Ok(op) = char.NotifyValueAsync(&buf) {
                    let _ = op.join();
                }
            }
        });
    }
}

pub fn start_server(
    advertised_name: &str,
    initial_state: &str,
    tx: tokio_mpsc::UnboundedSender<BleServerEvent>,
) -> Result<BleServerHandle, String> {
    let state_json = Arc::new(Mutex::new(initial_state.to_string()));
    let busy = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<GattLocalCharacteristic, String>>();
    let advertised_name = advertised_name.to_string();
    let initial_state_owned = initial_state.to_string();
    let state_for_thread = state_json.clone();
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let result = (|| -> Result<GattLocalCharacteristic, String> {
            let res = GattServiceProvider::CreateAsync(uuid16(SERVICE_UUID))
                .map_err(|e| format!("创建 GATT 服务失败: {e}"))?
                .join()
                .map_err(|e| format!("创建 GATT 服务失败: {e}"))?;
            let provider = res.ServiceProvider().map_err(|e| format!("获取 GATT 服务失败: {e}"))?;
            let service = provider.Service().map_err(|e| format!("获取本地服务失败: {e}"))?;

            // 9898 读：状态 JSON
            let p_read = GattLocalCharacteristicParameters::new().map_err(|e| e.to_string())?;
            p_read
                .SetCharacteristicProperties(GattCharacteristicProperties::Read)
                .map_err(|e| e.to_string())?;
            p_read
                .SetReadProtectionLevel(GattProtectionLevel::Plain)
                .map_err(|e| e.to_string())?;
            p_read
                .SetStaticValue(&to_buffer(initial_state_owned.as_bytes())?)
                .map_err(|e| e.to_string())?;
            let c_read = service
                .CreateCharacteristicAsync(uuid16(CHAR_STATE_READ), &p_read)
                .map_err(|e| format!("创建 9898 特征失败: {e}"))?
                .join()
                .map_err(|e| format!("创建 9898 特征失败: {e}"))?
                .Characteristic()
                .map_err(|e| format!("获取 9898 特征失败: {e}"))?;
            let state_cb = state_for_thread.clone();
            c_read
                .ReadRequested(&TypedEventHandler::new(
                    move |_sender, args: windows::core::Ref<GattReadRequestedEventArgs>| {
                        let request = args.unwrap().GetRequestAsync()?.join()?;
                        let data = state_cb.lock().unwrap().clone().into_bytes();
                        if let Ok(buf) = to_buffer(&data) {
                            request.RespondWithValue(&buf)?;
                        } else {
                            request.RespondWithProtocolError(0x01)?;
                        }
                        Ok(())
                    },
                ))
                .map_err(|e| format!("注册 9898 读回调失败: {e}"))?;

            // 9896 写：初始请求与网络地址
            let p_write = GattLocalCharacteristicParameters::new().map_err(|e| e.to_string())?;
            p_write
                .SetCharacteristicProperties(
                    GattCharacteristicProperties::Write | GattCharacteristicProperties::WriteWithoutResponse,
                )
                .map_err(|e| e.to_string())?;
            p_write
                .SetWriteProtectionLevel(GattProtectionLevel::Plain)
                .map_err(|e| e.to_string())?;
            let c_write = service
                .CreateCharacteristicAsync(uuid16(CHAR_META_WRITE), &p_write)
                .map_err(|e| format!("创建 9896 特征失败: {e}"))?
                .join()
                .map_err(|e| format!("创建 9896 特征失败: {e}"))?
                .Characteristic()
                .map_err(|e| format!("获取 9896 特征失败: {e}"))?;
            let pending = Arc::new(Mutex::new(Vec::<u8>::new()));
            let tx_write = tx.clone();
            c_write
                .WriteRequested(&TypedEventHandler::new(
                    move |_sender, args: windows::core::Ref<GattWriteRequestedEventArgs>| {
                        let request = args.unwrap().GetRequestAsync()?.join()?;
                        let offset = request.Offset().unwrap_or(0) as usize;
                        let bytes = read_buffer(&request.Value()?).unwrap_or_default();
                        let mut buf = pending.lock().unwrap();
                        if offset == 0 {
                            buf.clear();
                        }
                        if buf.len() + bytes.len() <= 65536 {
                            buf.extend_from_slice(&bytes);
                            let valid = serde_json::from_slice::<serde_json::Value>(&buf).is_ok();
                            if valid {
                                let out = std::mem::take(&mut *buf);
                                let _ = tx_write.send(BleServerEvent::Write(out));
                            }
                        } else {
                            buf.clear();
                        }
                        drop(buf);
                        request.Respond()?;
                        Ok(())
                    },
                ))
                .map_err(|e| format!("注册 9896 写回调失败: {e}"))?;

            // 9895 通知：协商与 ready
            let p_notify = GattLocalCharacteristicParameters::new().map_err(|e| e.to_string())?;
            p_notify
                .SetCharacteristicProperties(GattCharacteristicProperties::Notify)
                .map_err(|e| e.to_string())?;
            let c_notify = service
                .CreateCharacteristicAsync(uuid16(CHAR_CONTROL_NOTIFY), &p_notify)
                .map_err(|e| format!("创建 9895 特征失败: {e}"))?
                .join()
                .map_err(|e| format!("创建 9895 特征失败: {e}"))?
                .Characteristic()
                .map_err(|e| format!("获取 9895 特征失败: {e}"))?;
            let tx_sub = tx.clone();
            c_notify
                .SubscribedClientsChanged(&TypedEventHandler::new(
                    move |_sender, _args: windows::core::Ref<windows::core::IInspectable>| {
                        let _ = tx_sub.send(BleServerEvent::Subscribed);
                        Ok(())
                    },
                ))
                .map_err(|e| format!("注册 9895 订阅回调失败: {e}"))?;

            // 9984 通知 / 9998 读（保留特征，保持与记录一致）
            let p_extra_n = GattLocalCharacteristicParameters::new().map_err(|e| e.to_string())?;
            p_extra_n
                .SetCharacteristicProperties(GattCharacteristicProperties::Notify)
                .map_err(|e| e.to_string())?;
            let _ = service
                .CreateCharacteristicAsync(uuid16(CHAR_EXTRA_NOTIFY), &p_extra_n)
                .and_then(|op| op.join())
                .and_then(|r| r.Characteristic());
            let p_extra_r = GattLocalCharacteristicParameters::new().map_err(|e| e.to_string())?;
            p_extra_r
                .SetCharacteristicProperties(GattCharacteristicProperties::Read)
                .map_err(|e| e.to_string())?;
            p_extra_r
                .SetStaticValue(&to_buffer(&[])?)
                .map_err(|e| e.to_string())?;
            let _ = service
                .CreateCharacteristicAsync(uuid16(CHAR_EXTRA_READ), &p_extra_r)
                .and_then(|op| op.join())
                .and_then(|r| r.Characteristic());

            let adv_params = GattServiceProviderAdvertisingParameters::new().map_err(|e| e.to_string())?;
            adv_params.SetIsConnectable(true).map_err(|e| e.to_string())?;
            adv_params.SetIsDiscoverable(true).map_err(|e| e.to_string())?;
            provider
                .StartAdvertisingWithParameters(&adv_params)
                .map_err(|e| format!("启动 GATT 广播失败: {e}"))?;

            // Windows 的 GattServiceProvider 只能广播自身服务 UUID（9999）；
            // 额外注册一个 8881 服务并广播，让 ColorOS 把电脑识别为互传设备。
            let adv_provider = (|| -> Result<GattServiceProvider, String> {
                let r = GattServiceProvider::CreateAsync(uuid16(ADV_SERVICE_UUID))
                    .map_err(|e| e.to_string())?
                    .join()
                    .map_err(|e| e.to_string())?;
                let p = r.ServiceProvider().map_err(|e| e.to_string())?;
                let svc = p.Service().map_err(|e| e.to_string())?;
                let cp = GattLocalCharacteristicParameters::new().map_err(|e| e.to_string())?;
                cp.SetCharacteristicProperties(GattCharacteristicProperties::Read).map_err(|e| e.to_string())?;
                cp.SetReadProtectionLevel(GattProtectionLevel::Plain).map_err(|e| e.to_string())?;
                cp.SetStaticValue(&to_buffer(&[])?).map_err(|e| e.to_string())?;
                let _ = svc.CreateCharacteristicAsync(uuid16(0x8882), &cp).and_then(|op| op.join());
                let ap = GattServiceProviderAdvertisingParameters::new().map_err(|e| e.to_string())?;
                ap.SetIsConnectable(true).map_err(|e| e.to_string())?;
                ap.SetIsDiscoverable(true).map_err(|e| e.to_string())?;
                p.StartAdvertisingWithParameters(&ap).map_err(|e| e.to_string())?;
                Ok(p)
            })();
            match &adv_provider {
                Ok(_) => olog("BLE 8881 服务广播已启动"),
                Err(e) => olog(format!("BLE 8881 服务广播失败: {e}")),
            }

            // 手机通过 8881 + 本地名发现电脑；Windows GATT 服务本身只广播 9999。
            // 独立 BluetoothLEAdvertisementPublisher 在 GATT 广播已启动时可能被
            // Windows 拒绝（0x80070057），这里只做一次尽力尝试，失败继续使用 GATT。
            let computer_name = std::env::var("COMPUTERNAME").unwrap_or_default();
            let pc_len = computer_name.trim().chars().count();
            if pc_len > 0 && pc_len < 8 {
                olog(format!(
                    "警告: Windows 电脑名 {computer_name:?} 只有 {pc_len} 个字符（< 8），OPPO/一加/真我手机可能丢弃 0x8881 广播，请将电脑重命名为至少 8 个字符"
                ));
            }
            let adv_name = if advertised_name.trim().is_empty() {
                "NiuDrop-PC"
            } else {
                advertised_name.trim()
            };
            let publisher = match (|| -> Result<BluetoothLEAdvertisementPublisher, String> {
                let adv = BluetoothLEAdvertisement::new().map_err(|e| e.to_string())?;
                adv.SetLocalName(&HSTRING::from(adv_name))
                    .map_err(|e| e.to_string())?;
                adv.ServiceUuids()
                    .and_then(|v| v.Append(uuid16(ADV_SERVICE_UUID)))
                    .map_err(|e| e.to_string())?;
                let p = BluetoothLEAdvertisementPublisher::Create(&adv).map_err(|e| e.to_string())?;
                let _ = p.SetUseExtendedAdvertisement(false);
                p.Start().map_err(|e| e.to_string())?;
                Ok(p)
            })() {
                Ok(p) => {
                    olog(format!("BLE 8881 本地名广播已启动: {adv_name}"));
                    Some(p)
                }
                Err(e) => {
                    olog(format!("BLE 8881 本地名广播未启动（系统返回 {e}，仅使用 9999/8881 GATT 广播）"));
                    None
                }
            };

            let _keep = (provider, adv_provider, publisher);
            let _ = ready_tx.send(Ok(c_notify.clone()));
            loop {
                std::thread::park();
                let _ = &_keep;
            }
        })();
        if let Err(e) = result {
            olog(format!("BLE 接收服务启动失败: {e}"));
            let _ = ready_tx.send(Err(e));
        }
    });
    match ready_rx.recv_timeout(std::time::Duration::from_secs(8)) {
        Ok(Ok(notify_char)) => Ok(BleServerHandle {
            notify_char,
            state_json,
            busy,
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("启动 BLE 接收服务超时".into()),
    }
}

// ---------------- 中心（发送） ----------------

pub struct BleConnection {
    _device: BluetoothLEDevice,
    _service: GattDeviceService,
    read_state: GattCharacteristic,
    write_meta: GattCharacteristic,
    notify_offer: GattCharacteristic,
    cancel_char: GattCharacteristic,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
}

fn get_char(svc: &GattDeviceService, short: u16) -> Result<GattCharacteristic, String> {
    let res = svc
        .GetCharacteristicsForUuidAsync(uuid16(short))
        .map_err(|e| format!("查询特征 {short:04x} 失败: {e}"))?
        .join()
        .map_err(|e| format!("查询特征 {short:04x} 失败: {e}"))?;
    if res.Status().map_err(|e| e.to_string())? != GattCommunicationStatus::Success {
        return Err(format!("未找到特征 {short:04x}"));
    }
    let list = res.Characteristics().map_err(|e| e.to_string())?;
    if list.Size().unwrap_or(0) == 0 {
        return Err(format!("未找到特征 {short:04x}"));
    }
    list.GetAt(0).map_err(|e| format!("获取特征 {short:04x} 失败: {e}"))
}

pub fn connect(address: u64) -> Result<BleConnection, String> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let device = BluetoothLEDevice::FromBluetoothAddressAsync(address)
        .map_err(|e| format!("连接蓝牙设备失败: {e}"))?
        .join()
        .map_err(|e| format!("连接蓝牙设备失败: {e}"))?;
    let result = device
        .GetGattServicesForUuidAsync(uuid16(SERVICE_UUID))
        .map_err(|e| format!("查询 GATT 服务失败: {e}"))?
        .join()
        .map_err(|e| format!("查询 GATT 服务失败: {e}"))?;
    if result.Status().map_err(|e| e.to_string())? != GattCommunicationStatus::Success {
        return Err("对方未提供 9999 GATT 服务".into());
    }
    let services = result.Services().map_err(|e| e.to_string())?;
    if services.Size().unwrap_or(0) == 0 {
        return Err("对方未提供 9999 GATT 服务".into());
    }
    let service = services.GetAt(0).map_err(|e| format!("获取 GATT 服务失败: {e}"))?;
    let read_state = get_char(&service, CHAR_STATE_READ_CENTRAL)?;
    let write_meta = get_char(&service, CHAR_META_WRITE)?;
    let notify_offer = get_char(&service, CHAR_OFFER_NOTIFY_CENTRAL)?;
    let cancel_char = get_char(&service, CHAR_CANCEL)?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let tx_cb = tx.clone();
    notify_offer
        .ValueChanged(&TypedEventHandler::new(
            move |_sender, args: windows::core::Ref<GattValueChangedEventArgs>| {
                if let Ok(buf) = args.unwrap().CharacteristicValue() {
                    if let Ok(bytes) = read_buffer(&buf) {
                        let _ = tx_cb.send(bytes);
                    }
                }
                Ok(())
            },
        ))
        .map_err(|e| format!("注册通知回调失败: {e}"))?;
    Ok(BleConnection {
        _device: device,
        _service: service,
        read_state,
        write_meta,
        notify_offer,
        cancel_char,
        rx,
    })
}

impl BleConnection {
    pub fn read_state(&self) -> Result<String, String> {
        let res = self
            .read_state
            .ReadValueAsync()
            .map_err(|e| format!("读取对方状态失败: {e}"))?
            .join()
            .map_err(|e| format!("读取对方状态失败: {e}"))?;
        if res.Status().map_err(|e| e.to_string())? != GattCommunicationStatus::Success {
            return Err("读取对方状态失败".into());
        }
        let buf = res.Value().map_err(|e| e.to_string())?;
        let bytes = read_buffer(&buf)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn subscribe(&self) -> Result<(), String> {
        let status = self
            .notify_offer
            .WriteClientCharacteristicConfigurationDescriptorAsync(
                GattClientCharacteristicConfigurationDescriptorValue::Notify,
            )
            .map_err(|e| format!("订阅通知失败: {e}"))?
            .join()
            .map_err(|e| format!("订阅通知失败: {e}"))?;
        if status != GattCommunicationStatus::Success {
            olog(format!("CCCD 订阅返回 {status:?}（继续）"));
        }
        Ok(())
    }

    pub fn write(&self, data: &[u8]) -> Result<(), String> {
        let buf = to_buffer(data)?;
        let res = self
            .write_meta
            .WriteValueWithResultAsync(&buf)
            .map_err(|e| format!("写入 BLE 失败: {e}"))?
            .join()
            .map_err(|e| format!("写入 BLE 失败: {e}"))?;
        if res.Status().map_err(|e| e.to_string())? != GattCommunicationStatus::Success {
            return Err("写入 BLE 未成功".into());
        }
        Ok(())
    }

    pub fn send_cancel(&self) {
        if let Ok(buf) = to_buffer(b"cancel") {
            if let Ok(op) = self.cancel_char.WriteValueWithResultAsync(&buf) {
                let _ = op.join();
            }
        }
    }

    pub fn recv_timeout(&self, dur: std::time::Duration) -> Option<Vec<u8>> {
        self.rx.recv_timeout(dur).ok()
    }
}