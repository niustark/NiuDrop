//! Lyra mDNS discovery on an explicitly chosen local IPv4 interface via `mdns-sd` + `if-addrs`.
use crate::Result;
use anyhow::Context;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    time::Duration,
};

const SERVICE: &str = "_lyra-mdns._udp.local.";
const MAX_DISCOVERED_DEVICES: usize = 128;
const MAX_WATCHER_EVENTS_PER_SEC: u32 = 64;
const WATCHER_INSTANCE_TTL: Duration = Duration::from_secs(300);
const WATCHER_UPSERT_DEDUP: Duration = Duration::from_millis(250);

/// Peer IPv4 check for mDNS discovery: rejects public/non-private targets (blocking spoofed
/// redirection to public hosts) while permitting RFC 1918 LAN addresses and `198.18.0.0/15`
/// transparent-proxy fake-IP pools (e.g. Clash/Mihomo/sing-box). Excludes `192.168.49.0/24`
/// reserved for temporary Wi-Fi Direct upgrades.
fn is_allowed_discovered_peer_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, ..] = ip.octets();
    if a == 192 && b == 168 && c == 49 {
        return false;
    }
    if a == 198 && (b == 18 || b == 19) {
        return true;
    }
    ip.is_private()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceEndpoint {
    pub local_ip: Ipv4Addr,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub name: String,
    pub device_type: u32,
    pub instance: String,
}

impl DeviceEndpoint {
    pub fn new(local_ip: Ipv4Addr, ip: Ipv4Addr, port: u16) -> Self {
        Self {
            local_ip,
            ip,
            port,
            name: ip.to_string(),
            device_type: 1,
            instance: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetworkInterface {
    pub name: String,
    pub address: Ipv4Addr,
}

fn is_excluded_lan_interface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    is_virtual_wifi_name(&lower)
        || lower.starts_with("docker")
        || lower.starts_with("br-")
        || lower.starts_with("virbr")
        || lower.starts_with("veth")
        || lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("wg")
        || lower.starts_with("tailscale")
        || lower.starts_with("zt")
        || lower.starts_with("cni")
        || lower.starts_with("flannel")
        || lower.starts_with("podman")
        || lower.contains("clash")
        || lower.contains("mihomo")
        || lower.contains("wintun")
        || lower.contains("wireguard")
        || lower.contains("zerotier")
        || lower.contains("vethernet")
        || lower.contains("vmware")
        || lower.contains("virtualbox")
        || lower.contains("hyper-v")
        || lower.contains("npcap")
        || lower.contains("bluetooth")
        || lower.contains("sing-box")
        || lower.contains("singbox")
        || lower.contains("flclash")
        || lower.contains("v2ray")
        || lower.contains("verge")
        || lower.contains("shadowsocks")
        || lower.contains("surge")
        || lower.contains("hiddify")
        || lower.contains("openvpn")
        || lower.contains("anyconnect")
        || lower.contains("outline")
        || lower.contains("mullvad")
        || lower.contains("proton")
        || lower.contains("warp")
        || lower == "meta"
        || lower.starts_with("meta ")
        || lower.contains("vpn")
}

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
    {
        return false;
    }
    // RFC 2544 benchmarking / proxy TUN fake-IP pool (198.18.0.0/15, e.g. Clash/Mihomo/sing-box).
    let [a, b, c, ..] = ip.octets();
    if a == 198 && (b == 18 || b == 19) {
        return false;
    }
    // Temporary Wi-Fi Direct / P2P SoftAP subnet (192.168.49.0/24) used only during MiShare upgrades.
    !(a == 192 && b == 168 && c == 49)
}

fn is_safe_sysfs_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

fn is_interface_usable_in(name: &str, net_root: &Path) -> bool {
    if is_excluded_lan_interface_name(name) {
        return false;
    }
    if is_safe_sysfs_name(name) {
        let dir = net_root.join(name);
        // Any Linux kernel TUN/TAP device exposes `tun_flags` regardless of interface name.
        if dir.join("tun_flags").exists() {
            return false;
        }
        // Require ARPHRD_ETHER (1) when sysfs exposes `type`; excludes ARPHRD_NONE (65534)
        // TUN/WireGuard/mesh VPN interfaces, loopback (772), and monitor-mode (803).
        if let Ok(kind) = std::fs::read_to_string(dir.join("type"))
            && kind.trim() != "1"
        {
            return false;
        }
        if let Ok(state) = std::fs::read_to_string(dir.join("operstate"))
            && state.trim().eq_ignore_ascii_case("down")
        {
            return false;
        }
    }
    true
}

fn is_physical_interface_in(name: &str, net_root: &Path) -> bool {
    is_safe_sysfs_name(name) && net_root.join(name).join("device").exists()
}

fn raw_ipv4_interfaces() -> Result<Vec<(String, Ipv4Addr, Ipv4Addr)>> {
    let mut out = Vec::new();
    for iface in if_addrs::get_if_addrs().context("failed to read local network interfaces")? {
        if let if_addrs::IfAddr::V4(v4) = iface.addr {
            out.push((iface.name, v4.ip, v4.netmask));
        }
    }
    Ok(out)
}

fn filter_lan_candidates(
    raw: Vec<(String, Ipv4Addr, Ipv4Addr)>,
    net_root: &Path,
) -> Vec<(String, Ipv4Addr, Ipv4Addr)> {
    let mut candidates: Vec<_> = raw
        .into_iter()
        .filter(|(name, ip, _)| {
            is_usable_lan_ipv4(*ip)
                && is_interface_usable_in(name, net_root)
                && !crate::transport::net_bypass::is_tunnel_or_virtual_adapter_ip(*ip)
        })
        .collect();
    // Physical hardware NICs (sysfs `device` symlink present) always sort before virtual Ethernet.
    candidates.sort_by(|a, b| {
        let a_virtual = !is_physical_interface_in(&a.0, net_root);
        let b_virtual = !is_physical_interface_in(&b.0, net_root);
        a_virtual
            .cmp(&b_virtual)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    candidates
}

pub fn interfaces() -> Result<Vec<NetworkInterface>> {
    let candidates = filter_lan_candidates(raw_ipv4_interfaces()?, Path::new("/sys/class/net"));
    Ok(candidates
        .into_iter()
        .map(|(name, address, _)| NetworkInterface { name, address })
        .collect())
}

/// Returns `true` when `local_ip` and `peer_ip` share the same IPv4 subnet under `netmask`.
/// Rejects zero netmasks, loopback, and unspecified addresses.
pub fn same_ipv4_subnet(local_ip: Ipv4Addr, netmask: Ipv4Addr, peer_ip: Ipv4Addr) -> bool {
    let mask = u32::from(netmask);
    if mask == 0
        || local_ip.is_loopback()
        || local_ip.is_unspecified()
        || peer_ip.is_loopback()
        || peer_ip.is_unspecified()
    {
        return false;
    }
    (u32::from(local_ip) & mask) == (u32::from(peer_ip) & mask)
}

fn select_local_ip_for_peer(
    peer_ip: Ipv4Addr,
    preferred_local_ip: Option<Ipv4Addr>,
    candidates: &[(Ipv4Addr, Ipv4Addr)],
) -> Option<Ipv4Addr> {
    let mut best: Option<(Ipv4Addr, u32)> = None;
    for &(local_ip, netmask) in candidates {
        if !same_ipv4_subnet(local_ip, netmask, peer_ip) {
            continue;
        }
        if preferred_local_ip == Some(local_ip) {
            return Some(local_ip);
        }
        let prefix_len = u32::from(netmask).count_ones();
        if best.is_none_or(|(_, best_prefix)| prefix_len > best_prefix) {
            best = Some((local_ip, prefix_len));
        }
    }
    best.map(|(ip, _)| ip)
}

fn find_local_ip_in_subnet_from(
    peer_ip: Ipv4Addr,
    preferred_local_ip: Option<Ipv4Addr>,
    raw: Vec<(String, Ipv4Addr, Ipv4Addr)>,
    net_root: &Path,
) -> Option<Ipv4Addr> {
    let pairs: Vec<(Ipv4Addr, Ipv4Addr)> = filter_lan_candidates(raw, net_root)
        .into_iter()
        .map(|(_, ip, mask)| (ip, mask))
        .collect();
    select_local_ip_for_peer(peer_ip, preferred_local_ip, &pairs)
}

/// Check all usable local non-loopback IPv4 interfaces (excluding virtual,
/// container, VPN, tunnel, and down interfaces) and return a local IPv4 address
/// sharing a subnet (masked with the interface's IPv4 netmask) with `peer_ip`.
/// Prefers `preferred_local_ip` when it matches `peer_ip`'s subnet.
pub fn find_local_ip_in_subnet(
    peer_ip: Ipv4Addr,
    preferred_local_ip: Option<Ipv4Addr>,
) -> Result<Option<Ipv4Addr>> {
    Ok(find_local_ip_in_subnet_from(
        peer_ip,
        preferred_local_ip,
        raw_ipv4_interfaces()?,
        Path::new("/sys/class/net"),
    ))
}

fn prefer_other_interface_in_subnet_from(
    peer_ip: Ipv4Addr,
    current_local_ip: Ipv4Addr,
    avoid_iface: &str,
    raw: Vec<(String, Ipv4Addr, Ipv4Addr)>,
    net_root: &Path,
) -> Option<Ipv4Addr> {
    let on_avoid = raw
        .iter()
        .any(|(name, ip, _)| *ip == current_local_ip && name.eq_ignore_ascii_case(avoid_iface));
    if !on_avoid {
        return None;
    }
    let others: Vec<(Ipv4Addr, Ipv4Addr)> = filter_lan_candidates(raw, net_root)
        .into_iter()
        .filter(|(name, _, _)| !name.eq_ignore_ascii_case(avoid_iface))
        .map(|(_, ip, mask)| (ip, mask))
        .collect();
    select_local_ip_for_peer(peer_ip, None, &others)
}

/// If `current_local_ip` belongs to `avoid_iface` (e.g. a WLAN adapter that may temporarily
/// join a phone's P2P SoftAP), prefer another usable LAN interface in `peer_ip`'s subnet.
pub fn prefer_other_interface_in_subnet(
    peer_ip: Ipv4Addr,
    current_local_ip: Ipv4Addr,
    avoid_iface: &str,
) -> Option<Ipv4Addr> {
    let raw = raw_ipv4_interfaces().ok()?;
    prefer_other_interface_in_subnet_from(
        peer_ip,
        current_local_ip,
        avoid_iface,
        raw,
        Path::new("/sys/class/net"),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DefaultRoute {
    iface: String,
    gateway: Ipv4Addr,
    metric: u32,
}

/// Parse Linux `/proc/net/route` default IPv4 gateway routes (`Destination == 0`,
/// `Mask == 0`, flags containing `RTF_UP | RTF_GATEWAY`), sorted by ascending metric.
fn parse_default_routes(table: &str) -> Vec<DefaultRoute> {
    const RTF_UP_GATEWAY: u32 = 0x3;
    let mut routes = Vec::new();
    for line in table.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let (
            Some(iface),
            Some(dest),
            Some(gw),
            Some(flags),
            Some(_),
            Some(_),
            Some(metric),
            Some(mask),
        ) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        )
        else {
            continue;
        };
        if dest != "00000000" || mask != "00000000" {
            continue;
        }
        let Ok(flags) = u32::from_str_radix(flags, 16) else {
            continue;
        };
        if (flags & RTF_UP_GATEWAY) != RTF_UP_GATEWAY {
            continue;
        }
        let Ok(raw_gw) = u32::from_str_radix(gw, 16) else {
            continue;
        };
        if raw_gw == 0 {
            continue;
        }
        let gateway = Ipv4Addr::from(raw_gw.to_ne_bytes());
        if !is_usable_lan_ipv4(gateway) {
            continue;
        }
        let Ok(metric) = metric.parse::<u32>() else {
            continue;
        };
        routes.push(DefaultRoute {
            iface: iface.to_owned(),
            gateway,
            metric,
        });
    }
    routes.sort_by_key(|route| route.metric);
    routes
}

fn select_default_gateway_from(
    routes: &[DefaultRoute],
    preferred_local_ip: Option<Ipv4Addr>,
    raw_ifaces: Vec<(String, Ipv4Addr, Ipv4Addr)>,
    net_root: &Path,
) -> Option<(Ipv4Addr, Ipv4Addr)> {
    let usable = filter_lan_candidates(raw_ifaces, net_root);
    let mut best_fallback: Option<(Ipv4Addr, Ipv4Addr)> = None;
    for route in routes {
        let iface_pairs: Vec<(Ipv4Addr, Ipv4Addr)> = usable
            .iter()
            .filter(|(name, _, _)| name == &route.iface)
            .map(|&(_, ip, mask)| (ip, mask))
            .collect();
        let Some(local_ip) =
            select_local_ip_for_peer(route.gateway, preferred_local_ip, &iface_pairs)
        else {
            continue;
        };
        if preferred_local_ip == Some(local_ip) {
            return Some((local_ip, route.gateway));
        }
        if best_fallback.is_none() {
            best_fallback = Some((local_ip, route.gateway));
        }
    }
    best_fallback
}

/// Resolve `(local_ip, gateway_ip)` for an active usable LAN default gateway.
/// Prefers the default route matching `preferred_local_ip` (the NIC selected in UI),
/// otherwise selects the lowest-metric usable non-VPN default gateway.
pub fn find_default_gateway_for_lan(
    preferred_local_ip: Option<Ipv4Addr>,
) -> Result<Option<(Ipv4Addr, Ipv4Addr)>> {
    let Ok(table) = std::fs::read_to_string("/proc/net/route") else {
        return Ok(None);
    };
    let routes = parse_default_routes(&table);
    Ok(select_default_gateway_from(
        &routes,
        preferred_local_ip,
        raw_ipv4_interfaces()?,
        Path::new("/sys/class/net"),
    ))
}

/// Enumerate physical Wi-Fi interfaces via Linux sysfs (`/sys/class/net/*/phy80211`),
/// excluding virtual P2P / HyperClix interfaces (`hcp2p*`, `p2p-*`, `xcp*`, `xclab*`).
pub fn wireless_interfaces() -> Vec<String> {
    wireless_interfaces_in(Path::new("/sys/class/net"))
}

fn is_virtual_wifi_name(name: &str) -> bool {
    name.starts_with("xcp")
        || name.starts_with("xclab")
        || name.starts_with("p2p-")
        || name.starts_with("hcp2p")
}

fn wireless_interfaces_in(net_root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(net_root) else {
        return Vec::new();
    };
    let mut interfaces = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_virtual_wifi_name(&name) {
            continue;
        }
        let path = entry.path();
        if !path.join("phy80211").exists() {
            continue;
        }
        // ARPHRD_ETHER (1) excludes monitor-mode interfaces (803).
        if let Ok(kind) = std::fs::read_to_string(path.join("type"))
            && kind.trim() != "1"
        {
            continue;
        }
        interfaces.push(name);
    }
    interfaces.sort();
    interfaces.dedup();
    interfaces
}

/// Discover current phone IP/KCP endpoints via `mdns-sd`. The SRV port is not the KCP port.
pub async fn discover(local_ip: Ipv4Addr, duration: Duration) -> Result<Vec<DeviceEndpoint>> {
    tracing::debug!(
        "mDNS discovery start: local_ip={local_ip}, duration_ms={}",
        duration.as_millis()
    );
    let daemon = ServiceDaemon::new().context("failed to start mDNS client")?;
    let receiver = (|| -> Result<_> {
        daemon
            .disable_interface(IfKind::All)
            .context("failed to disable default mDNS interfaces")?;
        daemon
            .enable_interface(IfKind::Addr(IpAddr::V4(local_ip)))
            .with_context(|| format!("failed to enable mDNS interface local_ip={local_ip}"))?;
        daemon
            .browse(SERVICE)
            .context("failed to start mDNS service browse")
    })();
    let receiver = match receiver {
        Ok(receiver) => receiver,
        Err(err) => {
            let _ = daemon.shutdown();
            return Err(err);
        }
    };

    let deadline = tokio::time::sleep(duration);
    tokio::pin!(deadline);
    let mut found: BTreeMap<String, DeviceEndpoint> = BTreeMap::new();
    let mut settle_deadline: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;

    loop {
        tokio::select! {
            _ = &mut deadline => break,
            _ = async {
                match &mut settle_deadline {
                    Some(s) => s.as_mut().await,
                    None => std::future::pending::<()>().await,
                }
            } => break,
            event = receiver.recv_async() => {
                match event {
                    Ok(ServiceEvent::ServiceResolved(info)) => {
                        if let Some(ep) = resolve_service_info(&info, local_ip)
                            && (found.contains_key(&ep.instance)
                                || found.len() < MAX_DISCOVERED_DEVICES)
                        {
                            let was_empty = found.is_empty();
                            found.insert(ep.instance.clone(), ep);
                            if was_empty {
                                settle_deadline = Some(Box::pin(tokio::time::sleep(Duration::from_millis(450))));
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
    }

    let _ = daemon.stop_browse(SERVICE);
    let _ = daemon.shutdown();

    let devices: Vec<DeviceEndpoint> = found.into_values().collect();
    for device in &devices {
        tracing::debug!(
            "mDNS device: name={:?}, ip={}, port={}, type={}, instance={}",
            device.name,
            device.ip,
            device.port,
            device.device_type,
            device.instance
        );
    }
    if devices.is_empty() {
        tracing::debug!(
            "mDNS discovery finished without a peer; multicast may be blocked or the phone did not answer; use BLE discovery"
        );
    } else {
        tracing::debug!("mDNS discovery finished: devices={}", devices.len());
    }
    Ok(devices)
}

/// Browse `_lyra-mdns._udp.local.` concurrently across all usable LAN IPv4 interfaces
/// and deduplicate endpoints by `(peer_ip, port)`.
pub async fn discover_all(duration: Duration) -> Result<Vec<DeviceEndpoint>> {
    let mut local_ips: Vec<Ipv4Addr> = interfaces()?.into_iter().map(|i| i.address).collect();
    local_ips.dedup();
    if local_ips.is_empty() {
        tracing::warn!("mDNS discover_all skipped: no usable LAN IPv4 interfaces found");
        return Ok(Vec::new());
    }
    if local_ips.len() == 1 {
        return discover(local_ips[0], duration).await;
    }

    let mut set = tokio::task::JoinSet::new();
    for ip in local_ips {
        set.spawn(async move { (ip, discover(ip, duration).await) });
    }

    let mut by_peer: BTreeMap<(Ipv4Addr, u16), DeviceEndpoint> = BTreeMap::new();
    let mut any_ok = false;
    let mut last_err = None;
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((_ip, Ok(list))) => {
                any_ok = true;
                for dev in list {
                    let key = (dev.ip, dev.port);
                    by_peer.entry(key).or_insert(dev);
                }
            }
            Ok((ip, Err(err))) => {
                tracing::warn!("mDNS discovery failed on local_ip={ip}: {err:#}");
                last_err = Some(err);
            }
            Err(err) => {
                tracing::warn!("mDNS discovery task aborted: {err}");
            }
        }
    }
    if !any_ok && let Some(err) = last_err {
        return Err(err);
    }
    Ok(by_peer.into_values().collect())
}

fn resolve_service_info(info: &mdns_sd::ServiceInfo, local_ip: Ipv4Addr) -> Option<DeviceEndpoint> {
    let instance = info.get_fullname().to_lowercase();
    let encoded: Vec<u8> = info
        .get_properties()
        .iter()
        .filter(|prop| prop.key().eq_ignore_ascii_case("AppData"))
        .filter_map(|prop| prop.val())
        .flatten()
        .copied()
        .collect();
    if encoded.is_empty() {
        return None;
    }
    let parsed = parse_app_data(&encoded)?;
    let ip = info
        .get_addresses_v4()
        .into_iter()
        .find(|&&ip| ip != local_ip && is_allowed_discovered_peer_ipv4(ip))?;
    if parsed.name.chars().any(char::is_control) {
        return None;
    }
    Some(DeviceEndpoint {
        local_ip,
        ip: *ip,
        port: parsed.port,
        name: parsed.name,
        device_type: parsed.device_type,
        instance,
    })
}

/// Long-lived mDNS watcher event stream for instant discovery and leave detection.
#[derive(Debug, Clone)]
pub enum MdnsEvent {
    Upsert(DeviceEndpoint),
    Removed { instance: String },
    NetworkChanged(Vec<Ipv4Addr>),
}

struct WatcherLimiter {
    window_start: std::time::Instant,
    window_count: u32,
    instances: BTreeMap<String, (std::time::Instant, DeviceEndpoint)>,
}

impl WatcherLimiter {
    fn new() -> Self {
        Self {
            window_start: std::time::Instant::now(),
            window_count: 0,
            instances: BTreeMap::new(),
        }
    }

    fn take_rate_slot(&mut self, now: std::time::Instant) -> bool {
        if now.duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.window_count = 0;
        }
        if self.window_count >= MAX_WATCHER_EVENTS_PER_SEC {
            return false;
        }
        self.window_count += 1;
        true
    }

    fn allow_upsert(&mut self, ep: &DeviceEndpoint, now: std::time::Instant) -> bool {
        self.instances
            .retain(|_, (seen, _)| now.duration_since(*seen) <= WATCHER_INSTANCE_TTL);
        if let Some((seen, prev)) = self.instances.get(&ep.instance)
            && prev == ep
            && now.duration_since(*seen) < WATCHER_UPSERT_DEDUP
        {
            return false;
        }
        if !self.instances.contains_key(&ep.instance)
            && self.instances.len() >= MAX_DISCOVERED_DEVICES
        {
            return false;
        }
        if !self.take_rate_slot(now) {
            return false;
        }
        self.instances
            .insert(ep.instance.clone(), (now, ep.clone()));
        true
    }

    fn allow_removed(&mut self, instance: &str, now: std::time::Instant) -> bool {
        // Ignore removals for unknown instances so spoofed Goodbye frames cannot drain the
        // shared global rate budget and starve legitimate peer discovery.
        if self.instances.remove(instance).is_none() {
            return false;
        }
        self.take_rate_slot(now)
    }

    fn clear(&mut self) {
        self.instances.clear();
    }
}

/// Persistent single-daemon mDNS watcher eliminating periodic daemon create/destroy churn.
/// Automatically rebinds when local IPv4 interfaces change (e.g. Wi-Fi switch / wake).
pub struct MdnsWatcher {
    daemons: Vec<(Ipv4Addr, ServiceDaemon)>,
    local_ips: Vec<Ipv4Addr>,
    forward_tasks: Vec<tokio::task::JoinHandle<()>>,
    tx: tokio::sync::mpsc::Sender<MdnsEvent>,
    net_tx: tokio::sync::watch::Sender<(u64, Vec<Ipv4Addr>)>,
    net_seq: u64,
    net_relay_task: Option<tokio::task::JoinHandle<()>>,
    limiter: std::sync::Arc<std::sync::Mutex<WatcherLimiter>>,
    needs_rebind: bool,
}

impl MdnsWatcher {
    pub fn start() -> (Self, tokio::sync::mpsc::Receiver<MdnsEvent>) {
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let (net_tx, mut net_rx) = tokio::sync::watch::channel((0u64, Vec::<Ipv4Addr>::new()));
        let relay_tx = tx.clone();
        let net_relay_task = tokio::spawn(async move {
            while net_rx.changed().await.is_ok() {
                let (seq, ips) = net_rx.borrow_and_update().clone();
                if seq == 0 {
                    continue;
                }
                // Deliver `NetworkChanged` reliably with backpressure instead of dropping via `try_send`.
                if relay_tx.send(MdnsEvent::NetworkChanged(ips)).await.is_err() {
                    break;
                }
            }
        });
        let mut watcher = Self {
            daemons: Vec::new(),
            local_ips: Vec::new(),
            forward_tasks: Vec::new(),
            tx,
            net_tx,
            net_seq: 0,
            net_relay_task: Some(net_relay_task),
            limiter: std::sync::Arc::new(std::sync::Mutex::new(WatcherLimiter::new())),
            needs_rebind: false,
        };
        watcher.sync_interfaces(true);
        (watcher, rx)
    }

    pub fn local_ips(&self) -> &[Ipv4Addr] {
        &self.local_ips
    }

    /// Re-check usable IPv4 interfaces; rebuilds mDNS daemons only if the set changed,
    /// a dead daemon needs rebinding, or `force` is true.
    /// Returns `true` when interfaces changed or a rebuild happened.
    pub fn sync_interfaces(&mut self, force: bool) -> bool {
        let mut next_ips: Vec<Ipv4Addr> = interfaces()
            .unwrap_or_default()
            .into_iter()
            .map(|i| i.address)
            .collect();
        next_ips.sort();
        next_ips.dedup();
        if !force && !self.needs_rebind && next_ips == self.local_ips {
            return false;
        }
        let changed = next_ips != self.local_ips;
        self.stop_all();
        self.local_ips = next_ips.clone();
        self.needs_rebind = false;
        if changed {
            crate::common::lock_or_recover(&self.limiter, "discovery.limiter").clear();
            tracing::info!("mDNS network interfaces updated: {next_ips:?}");
            self.net_seq = self.net_seq.wrapping_add(1).max(1);
            self.net_tx.send_replace((self.net_seq, next_ips.clone()));
        }
        for ip in next_ips {
            if let Err(err) = self.spawn_for_ip(ip) {
                tracing::warn!("mDNS watcher bind failed on {ip}: {err:#}");
                self.needs_rebind = true;
            }
        }
        true
    }

    /// Trigger an immediate fresh browse query without waiting for TTL expiry.
    pub fn refresh(&mut self) {
        if self.daemons.is_empty() {
            self.sync_interfaces(true);
            return;
        }
        // Abort previous listener tasks before re-issuing browse so tasks never accumulate.
        for task in self.forward_tasks.drain(..) {
            task.abort();
        }
        // Re-issuing browse on live ServiceDaemons sends immediate PTR queries on the wire;
        // shut down and remove any dead daemon whose `browse()` fails so it gets rebuilt.
        let old = std::mem::take(&mut self.daemons);
        let mut alive = Vec::with_capacity(old.len());
        let mut dead_any = false;
        for (ip, daemon) in old {
            let _ = daemon.stop_browse(SERVICE);
            match daemon.browse(SERVICE) {
                Ok(receiver) => {
                    let tx = self.tx.clone();
                    let limiter = self.limiter.clone();
                    self.forward_tasks.push(tokio::spawn(async move {
                        while let Ok(ev) = receiver.recv_async().await {
                            forward_event(ev, ip, &tx, &limiter).await;
                        }
                    }));
                    alive.push((ip, daemon));
                }
                Err(err) => {
                    tracing::warn!(
                        "mDNS refresh browse failed on {ip}: {err:#}; shutting down daemon"
                    );
                    let _ = daemon.shutdown();
                    dead_any = true;
                }
            }
        }
        self.daemons = alive;
        if dead_any {
            self.needs_rebind = true;
        }
        if self.needs_rebind {
            let active: Vec<Ipv4Addr> = self.daemons.iter().map(|(ip, _)| *ip).collect();
            let missing: Vec<Ipv4Addr> = self
                .local_ips
                .iter()
                .copied()
                .filter(|ip| !active.contains(ip))
                .collect();
            let mut still_missing = false;
            for ip in missing {
                if let Err(err) = self.spawn_for_ip(ip) {
                    tracing::warn!("mDNS watcher rebind failed on {ip}: {err:#}");
                    still_missing = true;
                }
            }
            self.needs_rebind = still_missing;
        }
        let ips: Vec<Ipv4Addr> = self.daemons.iter().map(|(ip, _)| *ip).collect();
        tracing::debug!("mDNS active refresh sent on {ips:?}");
    }

    fn spawn_for_ip(&mut self, local_ip: Ipv4Addr) -> Result<()> {
        let daemon = ServiceDaemon::new().context("failed to start persistent mDNS daemon")?;
        let receiver = (|| -> Result<_> {
            daemon
                .disable_interface(IfKind::All)
                .context("failed to disable default mDNS interfaces")?;
            daemon
                .enable_interface(IfKind::Addr(IpAddr::V4(local_ip)))
                .with_context(|| format!("failed to enable mDNS interface local_ip={local_ip}"))?;
            daemon
                .browse(SERVICE)
                .context("failed to browse _lyra-mdns._udp.local.")
        })();
        let receiver = match receiver {
            Ok(receiver) => receiver,
            Err(err) => {
                let _ = daemon.shutdown();
                return Err(err);
            }
        };
        let tx = self.tx.clone();
        let limiter = self.limiter.clone();
        self.forward_tasks.push(tokio::spawn(async move {
            while let Ok(ev) = receiver.recv_async().await {
                forward_event(ev, local_ip, &tx, &limiter).await;
            }
        }));
        self.daemons.push((local_ip, daemon));
        Ok(())
    }

    fn stop_all(&mut self) {
        for task in self.forward_tasks.drain(..) {
            task.abort();
        }
        for (_, daemon) in self.daemons.drain(..) {
            let _ = daemon.stop_browse(SERVICE);
            let _ = daemon.shutdown();
        }
    }
}

impl Drop for MdnsWatcher {
    fn drop(&mut self) {
        if let Some(task) = self.net_relay_task.take() {
            task.abort();
        }
        self.stop_all();
    }
}

async fn forward_event(
    ev: ServiceEvent,
    local_ip: Ipv4Addr,
    tx: &tokio::sync::mpsc::Sender<MdnsEvent>,
    limiter: &std::sync::Arc<std::sync::Mutex<WatcherLimiter>>,
) {
    let now = std::time::Instant::now();
    match ev {
        ServiceEvent::ServiceResolved(info) => {
            if let Some(ep) = resolve_service_info(&info, local_ip)
                && crate::common::lock_or_recover(limiter, "discovery.limiter")
                    .allow_upsert(&ep, now)
            {
                let _ = tx.send(MdnsEvent::Upsert(ep)).await;
            }
        }
        ServiceEvent::ServiceRemoved(_, fullname) => {
            let instance = fullname.to_lowercase();
            if crate::common::lock_or_recover(limiter, "discovery.limiter")
                .allow_removed(&instance, now)
            {
                let _ = tx.send(MdnsEvent::Removed { instance }).await;
            }
        }
        _ => {}
    }
}

struct ParsedAppData {
    name: String,
    port: u16,
    device_type: u32,
}

fn parse_app_data(encoded: &[u8]) -> Option<ParsedAppData> {
    let data = STANDARD
        .decode(encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(encoded))
        .ok()?;
    if data.len() < 7 {
        return None;
    }
    let flags = u16::from_be_bytes([data[0], data[1]]);
    let mut offset = 7;
    for (bit, width) in [(0, 2), (1, 2), (2, 3)] {
        if flags & (1 << bit) != 0 {
            offset += width;
        }
    }
    let mut name = String::new();
    let mut port = 0u16;
    while offset + 2 <= data.len() {
        let kind = data[offset];
        let len = data[offset + 1] as usize;
        offset += 2;
        let value = data.get(offset..offset + len)?;
        if kind == 2 {
            name = String::from_utf8_lossy(value).into_owned();
        }
        if kind == 10 && len >= 3 && value[0] & 1 != 0 {
            port = u16::from_be_bytes([value[1], value[2]]);
        }
        offset += len;
    }
    if port == 0 {
        return None;
    }
    Some(ParsedAppData {
        name,
        port,
        device_type: data[2] as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lyra_app_data_extracts_name_port_and_device_type() {
        let mut raw = vec![0x00, 0x00, 0x03, 0, 0, 0, 0];
        let name = b"Xiaomi 14";
        raw.push(2);
        raw.push(name.len() as u8);
        raw.extend_from_slice(name);
        raw.push(10);
        raw.push(3);
        raw.push(0x01);
        raw.extend_from_slice(&34886u16.to_be_bytes());
        let encoded = STANDARD.encode(&raw);
        let parsed = parse_app_data(encoded.as_bytes()).unwrap();
        assert_eq!(parsed.name, "Xiaomi 14");
        assert_eq!(parsed.port, 34886);
        assert_eq!(parsed.device_type, 3);
    }

    #[test]
    fn wireless_interfaces_in_filters_virtual_wired_and_monitor() {
        let root = std::env::temp_dir().join(format!(
            "hyperclix-sysnet-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mk = |name: &str, has_phy: bool, kind: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            if has_phy {
                std::fs::create_dir_all(dir.join("phy80211")).unwrap();
            }
            std::fs::write(dir.join("type"), format!("{kind}\n")).unwrap();
        };
        mk("eth0", false, "1");
        mk("hcp2p0", true, "1");
        mk("p2p-dev-wlp1s0", true, "1");
        mk("mon0", true, "803");
        mk("wlp1s0", true, "1");
        mk("wlan0", true, "1");
        assert_eq!(wireless_interfaces_in(&root), vec!["wlan0", "wlp1s0"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn same_ipv4_subnet_matches_24_16_and_custom_masks() {
        // Same /24
        assert!(same_ipv4_subnet(
            Ipv4Addr::new(192, 168, 1, 10),
            Ipv4Addr::new(255, 255, 255, 0),
            Ipv4Addr::new(192, 168, 1, 200),
        ));
        // Different /24
        assert!(!same_ipv4_subnet(
            Ipv4Addr::new(192, 168, 1, 10),
            Ipv4Addr::new(255, 255, 255, 0),
            Ipv4Addr::new(192, 168, 2, 200),
        ));
        // Same /16
        assert!(same_ipv4_subnet(
            Ipv4Addr::new(172, 16, 1, 5),
            Ipv4Addr::new(255, 255, 0, 0),
            Ipv4Addr::new(172, 16, 250, 99),
        ));
        // Different /16
        assert!(!same_ipv4_subnet(
            Ipv4Addr::new(172, 16, 1, 5),
            Ipv4Addr::new(255, 255, 0, 0),
            Ipv4Addr::new(172, 17, 1, 5),
        ));
        // Non-byte-aligned /20 (10.1.0.0 - 10.1.15.255)
        assert!(same_ipv4_subnet(
            Ipv4Addr::new(10, 1, 0, 5),
            Ipv4Addr::new(255, 255, 240, 0),
            Ipv4Addr::new(10, 1, 15, 254),
        ));
        assert!(!same_ipv4_subnet(
            Ipv4Addr::new(10, 1, 0, 5),
            Ipv4Addr::new(255, 255, 240, 0),
            Ipv4Addr::new(10, 1, 16, 1),
        ));
        // Reject zero mask, loopback, and unspecified addresses
        assert!(!same_ipv4_subnet(
            Ipv4Addr::new(192, 168, 1, 10),
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::new(10, 0, 0, 1),
        ));
        assert!(!same_ipv4_subnet(
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(255, 0, 0, 0),
            Ipv4Addr::new(127, 0, 0, 2),
        ));
        assert!(!same_ipv4_subnet(
            Ipv4Addr::new(192, 168, 1, 10),
            Ipv4Addr::new(255, 255, 255, 0),
            Ipv4Addr::UNSPECIFIED,
        ));
    }

    #[test]
    fn select_local_ip_prefers_matching_preferred_or_most_specific_subnet() {
        let candidates = [
            (Ipv4Addr::new(10, 0, 0, 5), Ipv4Addr::new(255, 255, 0, 0)),
            (Ipv4Addr::new(10, 0, 5, 10), Ipv4Addr::new(255, 255, 255, 0)),
            (
                Ipv4Addr::new(192, 168, 1, 10),
                Ipv4Addr::new(255, 255, 255, 0),
            ),
            (
                Ipv4Addr::new(192, 168, 1, 20),
                Ipv4Addr::new(255, 255, 255, 0),
            ),
        ];

        // Prefers preferred_local_ip when it shares the peer's subnet
        assert_eq!(
            select_local_ip_for_peer(
                Ipv4Addr::new(192, 168, 1, 99),
                Some(Ipv4Addr::new(192, 168, 1, 20)),
                &candidates,
            ),
            Some(Ipv4Addr::new(192, 168, 1, 20))
        );

        // Falls back to matching local interface when preferred_local_ip is in a different subnet
        assert_eq!(
            select_local_ip_for_peer(
                Ipv4Addr::new(192, 168, 1, 99),
                Some(Ipv4Addr::new(10, 0, 0, 5)),
                &candidates,
            ),
            Some(Ipv4Addr::new(192, 168, 1, 10))
        );

        // Prefers more specific /24 over /16 when preferred is None
        assert_eq!(
            select_local_ip_for_peer(Ipv4Addr::new(10, 0, 5, 42), None, &candidates),
            Some(Ipv4Addr::new(10, 0, 5, 10))
        );

        // Still matches /16 when /24 does not match
        assert_eq!(
            select_local_ip_for_peer(Ipv4Addr::new(10, 0, 8, 42), None, &candidates),
            Some(Ipv4Addr::new(10, 0, 0, 5))
        );

        // Returns None when peer is in an unrelated subnet
        assert_eq!(
            select_local_ip_for_peer(
                Ipv4Addr::new(192, 168, 99, 10),
                Some(Ipv4Addr::new(192, 168, 1, 10)),
                &candidates,
            ),
            None
        );
    }

    #[test]
    fn find_local_ip_excludes_virtual_container_vpn_and_down_interfaces() {
        let root = std::env::temp_dir().join(format!(
            "hyperclix-lanfilter-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mk_state = |name: &str, state: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("operstate"), format!("{state}\n")).unwrap();
        };
        mk_state("docker0", "up");
        mk_state("br-1234abcd", "up");
        mk_state("virbr0", "up");
        mk_state("veth0123", "up");
        mk_state("hcp2p0", "up");
        mk_state("tun0", "unknown");
        mk_state("tap0", "up");
        mk_state("wg0", "unknown");
        mk_state("tailscale0", "unknown");
        mk_state("zt0", "up");
        mk_state("cni0", "up");
        mk_state("flannel.1", "up");
        mk_state("podman0", "up");
        mk_state("eth0", "down");
        mk_state("wlan0", "up");

        let mask24 = Ipv4Addr::new(255, 255, 255, 0);
        let mask16 = Ipv4Addr::new(255, 255, 0, 0);
        let raw = vec![
            (
                "lo".into(),
                Ipv4Addr::LOCALHOST,
                Ipv4Addr::new(255, 0, 0, 0),
            ),
            ("docker0".into(), Ipv4Addr::new(172, 17, 0, 1), mask16),
            ("br-1234abcd".into(), Ipv4Addr::new(172, 18, 0, 1), mask16),
            ("virbr0".into(), Ipv4Addr::new(192, 168, 122, 1), mask24),
            ("veth0123".into(), Ipv4Addr::new(172, 19, 0, 2), mask16),
            ("hcp2p0".into(), Ipv4Addr::new(192, 168, 49, 2), mask24),
            ("tun0".into(), Ipv4Addr::new(10, 10, 0, 2), mask24),
            ("tap0".into(), Ipv4Addr::new(10, 11, 0, 2), mask24),
            ("wg0".into(), Ipv4Addr::new(10, 12, 0, 2), mask24),
            ("tailscale0".into(), Ipv4Addr::new(100, 64, 0, 2), mask16),
            ("zt0".into(), Ipv4Addr::new(10, 147, 0, 2), mask24),
            ("cni0".into(), Ipv4Addr::new(10, 88, 0, 1), mask16),
            ("flannel.1".into(), Ipv4Addr::new(10, 244, 0, 1), mask24),
            ("podman0".into(), Ipv4Addr::new(10, 89, 0, 1), mask24),
            ("eth0".into(), Ipv4Addr::new(192, 168, 1, 50), mask24),
            ("wlan0".into(), Ipv4Addr::new(192, 168, 1, 10), mask24),
            // No operstate file present -> allowed when name is not excluded
            ("enp3s0".into(), Ipv4Addr::new(10, 0, 0, 5), mask24),
        ];

        // Docker / bridge / hcp2p / VPN / container interfaces must all be excluded.
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(172, 17, 0, 9), None, raw.clone(), &root),
            None
        );
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(172, 18, 0, 9), None, raw.clone(), &root),
            None
        );
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(192, 168, 49, 1), None, raw.clone(), &root),
            None
        );
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(10, 12, 0, 9), None, raw.clone(), &root),
            None
        );
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(100, 64, 0, 9), None, raw.clone(), &root),
            None
        );
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(10, 89, 0, 9), None, raw.clone(), &root),
            None
        );

        // Down interface eth0 (192.168.1.50) must be ignored even if preferred; up wlan0 wins.
        assert_eq!(
            find_local_ip_in_subnet_from(
                Ipv4Addr::new(192, 168, 1, 99),
                Some(Ipv4Addr::new(192, 168, 1, 50)),
                raw.clone(),
                &root,
            ),
            Some(Ipv4Addr::new(192, 168, 1, 10))
        );

        // Interface without an operstate sysfs file is kept.
        assert_eq!(
            find_local_ip_in_subnet_from(Ipv4Addr::new(10, 0, 0, 42), None, raw.clone(), &root),
            Some(Ipv4Addr::new(10, 0, 0, 5))
        );

        let kept_names: Vec<String> = filter_lan_candidates(raw, &root)
            .into_iter()
            .map(|(name, _, _)| name)
            .collect();
        assert_eq!(kept_names, vec!["enp3s0", "wlan0"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn filter_lan_candidates_excludes_arbitrary_named_tun_tap_and_prefers_physical_nics() {
        let root = std::env::temp_dir().join(format!(
            "hyperclix-sysfs-tun-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mk_iface = |name: &str, kind: &str, state: &str, is_tun: bool, is_physical: bool| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("type"), format!("{kind}\n")).unwrap();
            std::fs::write(dir.join("operstate"), format!("{state}\n")).unwrap();
            if is_tun {
                std::fs::write(dir.join("tun_flags"), "0x1001\n").unwrap();
            }
            if is_physical {
                std::fs::create_dir_all(dir.join("device")).unwrap();
            }
        };

        // Real-world proxy / mesh TUN/TAP interfaces with arbitrary names (no "tun"/"wg" prefix)
        mk_iface("Mihomo", "65534", "unknown", true, false);
        mk_iface("easytier0", "65534", "unknown", true, false);
        mk_iface("MetaTap", "1", "up", true, false);
        // Virtual Ethernet (no `device` symlink) with alphabetically earlier name
        mk_iface("aeth0", "1", "up", false, false);
        // Physical Wi-Fi NIC (`device` symlink present)
        mk_iface("wlp1s0", "1", "up", false, true);
        // Physical Ethernet carrying link-local & RFC 2544 addresses (must be filtered by IP)
        mk_iface("enp2s0", "1", "up", false, true);

        let mask24 = Ipv4Addr::new(255, 255, 255, 0);
        let mask30 = Ipv4Addr::new(255, 255, 255, 252);
        let raw = vec![
            ("Mihomo".into(), Ipv4Addr::new(198, 18, 0, 1), mask30),
            ("easytier0".into(), Ipv4Addr::new(10, 66, 0, 2), mask24),
            ("MetaTap".into(), Ipv4Addr::new(10, 77, 0, 2), mask24),
            ("aeth0".into(), Ipv4Addr::new(192, 168, 50, 2), mask24),
            ("wlp1s0".into(), Ipv4Addr::new(10, 10, 0, 130), mask24),
            ("enp2s0".into(), Ipv4Addr::new(169, 254, 10, 5), mask24),
            ("enp2s0".into(), Ipv4Addr::new(198, 19, 0, 5), mask24),
        ];

        let kept: Vec<(String, Ipv4Addr)> = filter_lan_candidates(raw, &root)
            .into_iter()
            .map(|(name, ip, _)| (name, ip))
            .collect();
        // Physical `wlp1s0` must sort ahead of virtual `aeth0`, while Mihomo/easytier0/MetaTap/link-local/fake-IP are dropped.
        assert_eq!(
            kept,
            vec![
                ("wlp1s0".into(), Ipv4Addr::new(10, 10, 0, 130)),
                ("aeth0".into(), Ipv4Addr::new(192, 168, 50, 2)),
            ]
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn excludes_p2p_softap_subnet_and_prefers_non_wlan_on_same_subnet() {
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(192, 168, 49, 228)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(192, 168, 5, 7)));
        let root = std::env::temp_dir().join(format!(
            "hyperclix-nonwlan-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mask24 = Ipv4Addr::new(255, 255, 255, 0);
        let raw = vec![
            ("WLAN".into(), Ipv4Addr::new(192, 168, 5, 35), mask24),
            ("以太网 3".into(), Ipv4Addr::new(192, 168, 5, 7), mask24),
        ];
        assert_eq!(
            prefer_other_interface_in_subnet_from(
                Ipv4Addr::new(192, 168, 5, 36),
                Ipv4Addr::new(192, 168, 5, 35),
                "WLAN",
                raw.clone(),
                &root,
            ),
            Some(Ipv4Addr::new(192, 168, 5, 7))
        );
        assert_eq!(
            prefer_other_interface_in_subnet_from(
                Ipv4Addr::new(192, 168, 5, 36),
                Ipv4Addr::new(192, 168, 5, 7),
                "WLAN",
                raw,
                &root,
            ),
            None
        );
        // Wi-Fi-only host keeps None.
        assert_eq!(
            prefer_other_interface_in_subnet_from(
                Ipv4Addr::new(192, 168, 5, 36),
                Ipv4Addr::new(192, 168, 5, 35),
                "WLAN",
                vec![("WLAN".into(), Ipv4Addr::new(192, 168, 5, 35), mask24)],
                &root,
            ),
            None
        );
    }

    #[test]
    fn parse_default_routes_filters_flags_mask_and_sorts_by_metric() {
        let gw_hex = |ip: Ipv4Addr| format!("{:08X}", u32::from_ne_bytes(ip.octets()));
        let table = format!(
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
             wlan0\t00000000\t{gw_wifi}\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
             eth0\t00000000\t{gw_eth}\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
             tun0\t00000000\t{gw_fake}\t0003\t0\t0\t50\t00000000\t0\t0\t0\n\
             wlan0\t00000000\t{gw_wifi}\t0001\t0\t0\t10\t00000000\t0\t0\t0\n\
             wlan0\t00000000\t{gw_wifi}\t0003\t0\t0\t10\t00FFFFFF\t0\t0\t0\n\
             wlan0\t002BA8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n",
            gw_wifi = gw_hex(Ipv4Addr::new(192, 168, 43, 1)),
            gw_eth = gw_hex(Ipv4Addr::new(192, 168, 1, 1)),
            gw_fake = gw_hex(Ipv4Addr::new(198, 18, 0, 1)),
        );
        let routes = parse_default_routes(&table);
        assert_eq!(
            routes,
            vec![
                DefaultRoute {
                    iface: "eth0".into(),
                    gateway: Ipv4Addr::new(192, 168, 1, 1),
                    metric: 100,
                },
                DefaultRoute {
                    iface: "wlan0".into(),
                    gateway: Ipv4Addr::new(192, 168, 43, 1),
                    metric: 600,
                },
            ]
        );
    }

    #[test]
    fn select_default_gateway_prefers_selected_nic_and_skips_vpn() {
        let root = std::env::temp_dir().join(format!(
            "hyperclix-sysfs-gw-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mk_iface = |name: &str, kind: &str, state: &str, is_tun: bool, is_physical: bool| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("type"), format!("{kind}\n")).unwrap();
            std::fs::write(dir.join("operstate"), format!("{state}\n")).unwrap();
            if is_tun {
                std::fs::write(dir.join("tun_flags"), "0x1001\n").unwrap();
            }
            if is_physical {
                std::fs::create_dir_all(dir.join("device")).unwrap();
            }
        };

        mk_iface("tun0", "65534", "unknown", true, false);
        mk_iface("enp3s0", "1", "up", false, true);
        mk_iface("wlan0", "1", "up", false, true);

        let routes = vec![
            DefaultRoute {
                iface: "tun0".into(),
                gateway: Ipv4Addr::new(10, 8, 0, 1),
                metric: 50,
            },
            DefaultRoute {
                iface: "enp3s0".into(),
                gateway: Ipv4Addr::new(192, 168, 1, 1),
                metric: 100,
            },
            DefaultRoute {
                iface: "wlan0".into(),
                gateway: Ipv4Addr::new(192, 168, 43, 1),
                metric: 600,
            },
        ];
        let mask24 = Ipv4Addr::new(255, 255, 255, 0);
        let raw = vec![
            ("tun0".into(), Ipv4Addr::new(10, 8, 0, 2), mask24),
            ("enp3s0".into(), Ipv4Addr::new(192, 168, 1, 10), mask24),
            ("wlan0".into(), Ipv4Addr::new(192, 168, 43, 100), mask24),
        ];

        assert_eq!(
            select_default_gateway_from(
                &routes,
                Some(Ipv4Addr::new(192, 168, 43, 100)),
                raw.clone(),
                &root
            ),
            Some((
                Ipv4Addr::new(192, 168, 43, 100),
                Ipv4Addr::new(192, 168, 43, 1)
            ))
        );
        assert_eq!(
            select_default_gateway_from(&routes, None, raw, &root),
            Some((
                Ipv4Addr::new(192, 168, 1, 10),
                Ipv4Addr::new(192, 168, 1, 1)
            ))
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn discovered_peer_ip_rejects_public_and_allows_rfc1918_and_fake_ip() {
        assert!(is_allowed_discovered_peer_ipv4(Ipv4Addr::new(
            192, 168, 1, 5
        )));
        assert!(is_allowed_discovered_peer_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(is_allowed_discovered_peer_ipv4(Ipv4Addr::new(
            172, 16, 5, 1
        )));
        assert!(is_allowed_discovered_peer_ipv4(Ipv4Addr::new(
            198, 18, 0, 4
        )));
        assert!(!is_allowed_discovered_peer_ipv4(Ipv4Addr::new(
            192, 168, 49, 1
        )));
        assert!(!is_allowed_discovered_peer_ipv4(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!is_allowed_discovered_peer_ipv4(Ipv4Addr::new(1, 1, 1, 1)));
        assert!(!is_allowed_discovered_peer_ipv4(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn watcher_limiter_dedups_and_caps_instances_and_rate() {
        let mut limiter = WatcherLimiter::new();
        let now = std::time::Instant::now();
        let ep0 = DeviceEndpoint::new(
            Ipv4Addr::new(192, 168, 1, 2),
            Ipv4Addr::new(192, 168, 1, 10),
            34886,
        );
        let mut first = ep0.clone();
        first.instance = "dev-0".into();
        assert!(limiter.allow_upsert(&first, now));
        // Duplicate upsert within dedup window is suppressed.
        assert!(!limiter.allow_upsert(&first, now + Duration::from_millis(50)));
        // After dedup window it passes.
        assert!(limiter.allow_upsert(&first, now + Duration::from_millis(300)));

        // Fill up to MAX_DISCOVERED_DEVICES across multiple seconds, then ensure new instance is rejected.
        for i in 1..MAX_DISCOVERED_DEVICES {
            let mut ep = ep0.clone();
            ep.instance = format!("dev-{i}");
            let t = now + Duration::from_secs(2 + (i as u64 / 32));
            assert!(limiter.allow_upsert(&ep, t));
        }
        let mut overflow = ep0;
        overflow.instance = "dev-overflow".into();
        assert!(!limiter.allow_upsert(&overflow, now + Duration::from_secs(20)));
    }
}
