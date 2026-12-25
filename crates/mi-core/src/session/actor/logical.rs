//! Logical service handshake and Networking device helpers.
use super::super::{Channel, NETWORKING, SdkPlatform, random_id};
use super::{LogicalConnection, PhysicalActor, UpgradeState};
use crate::{
    Result,
    protocol::{
        messages::{
            camera::{CameraEnvelope, metadata_response},
            data::{DataFrame, DataKind},
            device::{NetworkDevice, NetworkDeviceExt},
            lyra::{
                LogicalBody, LogicalEnvelope, LogicalSync, ServiceRequest, decode_quick_peer_port,
                encode_user_info, make_service_response, uid_feature,
            },
            sdk::{self, ChannelControl},
        },
        wire::{self, lyra as pb},
    },
    session::ChannelEvent,
    transport::auth::Auth,
};
use anyhow::{Context, ensure};
use prost::Message as _;
use std::time::Duration;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

pub(super) fn try_encode_logical_envelope(env: &LogicalEnvelope) -> Result<Vec<u8>> {
    let outer = pb::LogicalOuter {
        envelope: Some(pb::LogicalEnvelopeMsg {
            frame: Some(pb::LogicalFrameMsg {
                local: Some(u32::from(env.local)),
                remote: (env.remote != 0).then_some(u32::from(env.remote)),
                full: Some(env.full),
                encrypted: env.encrypted.then_some(true),
                body: Some(env.body.clone()),
            }),
        }),
    };
    wire::try_mesh(2, &outer.encode_to_vec())
}

pub(super) fn try_wrap_sdk(slot: u8, encrypted: &[u8]) -> Result<Vec<Vec<u8>>> {
    // 同一个 SDK 控制帧按两种 mesh data_type 各封一份：
    //  * data_type=4：HyperOS 2（Redmi K50 Pro，Lyra 4.1.276）物理层
    //    LogiConnPhysReuse::OnPhysConnPayloadReceived 只认这个，发 5 会直接
    //    报 "error data_type 5" 丢弃；手机自己发来的 SDK 控制帧也是 4。
    //  * data_type=5：HyperOS 3 / 较新 Lyra（Xiaomi 17 Ultra）走这个封装，
    //    之前账号模式能成功就是靠它。
    // 双发一份，对端认哪种就用哪种；重复的端口请求/应答在对端与本地都会被去重忽略。
    let kind4 = DataFrame {
        kind: DataKind::Networking,
        slot,
        encrypted: true,
        payload: encrypted.to_vec(),
    };
    let kind5 = DataFrame {
        kind: DataKind::Sdk,
        slot,
        encrypted: true,
        payload: encrypted.to_vec(),
    };
    let mut frames = vec![kind4.try_encode()?];
    if let Ok(frame) = kind5.try_encode() {
        frames.push(frame);
    }
    Ok(frames)
}

impl PhysicalActor {
    pub(super) fn start_logical(
        &mut self,
        service: &str,
        trust: u32,
        platform: SdkPlatform,
        user_data: &str,
        timeout: Duration,
        reply: Option<oneshot::Sender<Result<Channel>>>,
    ) -> Result<u32> {
        let local = self
            .allocate_local()
            .context("concurrent logical channel limit reached")?;
        let full = random_id();
        let auth = Auth::client_with_expected(
            self.session.account(),
            self.peer_type,
            (!self.peer_short.is_empty()).then(|| self.peer_short.clone()),
        )?;
        let timeout_ms = timeout.as_millis() as u64;
        let physical = if self.secondary_ready { 1 } else { 0 };
        let envelope = LogicalEnvelope {
            local,
            remote: 0,
            full,
            encrypted: false,
            body: LogicalBody::Sync(LogicalSync {
                timeout_ms: Some(timeout_ms),
                trust: Some(trust),
                service: Some(service.to_owned()),
                uid_feature: Some(uid_feature(&self.session.account().uid)),
                key_index: None,
                cache: None,
            })
            .encode_inner(),
        };
        self.queue_on(physical, &try_encode_logical_envelope(&envelope)?)?;
        self.connections.insert(
            full,
            LogicalConnection::new(super::LogicalConnectionInit {
                physical,
                local,
                remote: 0,
                full,
                service: service.to_owned(),
                trust,
                user_data: if service == NETWORKING {
                    Vec::new()
                } else {
                    encode_user_info(platform as u32, user_data)
                },
                auth,
                outgoing: true,
                timeout_ms,
                reply,
                quick_request: None,
            }),
        );
        Ok(full)
    }
    fn allocate_local(&mut self) -> Option<u8> {
        for _ in 0..127 {
            let id = self.next_local;
            self.next_local = if id >= 127 { 1 } else { id + 1 };
            if !self.connections.values().any(|c| c.local == id) {
                return Some(id);
            }
        }
        None
    }
    pub(super) fn send_inner(
        &mut self,
        c: &LogicalConnection,
        body: &LogicalBody,
        encrypted: bool,
    ) -> Result<()> {
        let body = body.encode_inner();
        let body = if encrypted {
            c.auth.encrypt(&body)?
        } else {
            body
        };
        let envelope = LogicalEnvelope {
            local: c.local,
            remote: c.remote,
            full: c.full,
            encrypted,
            body,
        };
        self.queue_on(c.physical, &try_encode_logical_envelope(&envelope)?)
    }
    pub(super) async fn respond_request(
        &mut self,
        c: &mut LogicalConnection,
        request: ServiceRequest,
        upgrade_query: Option<Vec<u8>>,
    ) -> Result<bool> {
        ensure!(
            c.auth.complete(),
            "rejected service request before authentication completed"
        );
        ensure!(
            request.service() == c.service,
            "logical service name changed"
        );
        if c.service_responded {
            // The phone retransmits the same ServiceRequest when its ACK was
            // delayed. Re-send the cached acceptance (including any pending
            // upgrade payload) without creating a duplicate SDK port.
            self.send_inner(
                c,
                &LogicalBody::ServiceResponse {
                    response: make_service_response(0, encode_user_info(2, ""), Some(1)),
                    upgrade: c.upgrade.response_attachment(),
                },
                true,
            )?;
            return Ok(true);
        }
        let req_user_data = request.user_data();
        tracing::info!(
            target: "session",
            "[session] inbound ServiceRequest full={} service={} trust={} medium={:?} flag={:?} user_data_bytes={}",
            c.full,
            c.service,
            request.trust(),
            request.medium,
            request.flag,
            req_user_data.len(),
        );
        if let Some(query) = &upgrade_query {
            self.upgrade_event(c.full, c.local, c.remote, c.outgoing, query);
        }
        if c.service != NETWORKING
            && !req_user_data.is_empty()
            && let Some(quick) = decode_quick_peer_port(req_user_data)?
        {
            c.quick_peer_port = Some(quick);
            self.phase(&format!(
                "inbound QuickConnect included SDK port request: full={} service={}",
                c.full, c.service
            ));
        }
        c.service_responded = true;
        self.phase(&format!(
            "inbound Logical accepted: full={} service={} medium={:?} upgrade_query={}, awaiting ACK",
            c.full,
            c.service,
            request.medium,
            upgrade_query.is_some()
        ));
        let current_link = self.link_kind_for(c.physical);
        let can_upgrade = current_link != crate::session::LinkKind::Direct
            && !self.secondary_ready
            && self.secondary.is_none()
            && self.upgrade.is_none()
            && !self
                .connections
                .values()
                .any(|other| other.upgrade.is_active());
        let wants_p2p = can_upgrade
            && (request.medium == Some(crate::session::MEDIUM_P2P)
                || (c.service == crate::protocol::service::PC_MISHARE_TRANSFER
                    && request.medium.is_none()
                    && current_link == crate::session::LinkKind::Ble));
        // 0.2.9 对齐：回复新的空 UserInfo（不回显手机请求里的 quick_peer_port）。
        let response = make_service_response(0, encode_user_info(2, ""), Some(1));
        if wants_p2p {
            // 0.2.9 式纯 LAN 接收：不配合手机做 P2P 链路升级（不切电脑网络、也不开
            // Wi-Fi Direct GO），直接接受业务通道并马上在现有 LAN 链路上回 SDK 端口，
            // 让手机端回落到 LAN 明文端口流程。
            self.send_inner(
                c,
                &LogicalBody::ServiceResponse {
                    response,
                    upgrade: None,
                },
                true,
            )?;
            self.phase(
                "inbound service requested P2P upgrade; declining P2P and serving SDK port over LAN",
            );
        } else {
            self.send_inner(
                c,
                &LogicalBody::ServiceResponse {
                    response,
                    upgrade: None,
                },
                true,
            )?;
        }
        // 0.2.9 对齐：等手机回 Logical Ack（或直接发来 SDK PeerPortRequest）后再回端口，
        // 不在 ServiceResponse 之后抢先发送，避免手机在 Ack 前丢弃 ProviderResponse。
        Ok(true)
    }
    pub(super) async fn fallback_quick_peer_port_to_lan(&mut self, full: u32) {
        if !(self.transport.is_active() && self.transport.kind() == crate::session::LinkKind::Lan) {
            return;
        }
        let Some(mut c) = self.connections.remove(&full) else {
            return;
        };
        let should_fallback = !c.outgoing
            && c.physical == 0
            && !c.closing
            && c.sdk_port.is_none()
            && c.quick_peer_port.is_some();
        if should_fallback {
            c.upgrade = UpgradeState::None;
            if let Some(request) = c.quick_peer_port.take() {
                tracing::info!(
                    target: "session",
                    "[session] session={} falling back quick_peer_port to active LAN carrier full={full} service={}",
                    self.session.log_id(),
                    c.service
                );
                match sdk::decode_quick_peer_port(&request) {
                    Ok((id, key)) => {
                        if let Err(error) = self.respond_peer_port(&mut c, id, &key).await {
                            tracing::warn!(
                                target: "session",
                                "[session] quick_peer_port LAN fallback failed full={full}: {error:#}"
                            );
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "session",
                            "[session] quick_peer_port LAN fallback decode failed full={full}: {error:#}"
                        );
                    }
                }
            }
        }
        self.connections.insert(full, c);
    }

    pub(super) async fn respond_peer_port(
        &mut self,
        c: &mut LogicalConnection,
        request_id: u64,
        key: &[u8],
    ) -> Result<()> {
        if let Some(port) = c.sdk_port {
            let reply = ChannelControl::peer_port_response(request_id, c.sdk_id, port);
            for frame in try_wrap_sdk(c.peer_local, &c.auth.encrypt(&reply.encode())?)? {
                self.queue_on(c.physical, &frame)?;
            }
            self.phase(&format!(
                "duplicate inbound SDK port request, reusing full={} service={} port={port}",
                c.full, c.service
            ));
            return Ok(());
        }
        ensure!(key.len() == 32, "invalid PeerPort key length");
        let prev_key = std::mem::replace(&mut c.trans_key, Zeroizing::new(key.to_vec()));
        let (local_ip, _) = self.route_for(c.physical);
        let socket = match crate::transport::net_bypass::bind_udp_to_local(local_ip).await {
            Ok(sock) => sock,
            Err(err) => {
                c.trans_key = prev_key;
                return Err(err.into());
            }
        };
        let port = match socket.local_addr() {
            Ok(addr) => addr.port(),
            Err(err) => {
                c.trans_key = prev_key;
                return Err(err.into());
            }
        };
        let reply = ChannelControl::peer_port_response(request_id, c.sdk_id, port);
        let wrapped_reply = match c
            .auth
            .encrypt(&reply.encode())
            .and_then(|enc| try_wrap_sdk(c.peer_local, &enc))
        {
            Ok(pkts) => pkts,
            Err(err) => {
                c.trans_key = prev_key;
                return Err(err);
            }
        };
        let channel = match self.spawn_media(c, socket, None, c.sdk_id, true) {
            Ok(ch) => ch,
            Err(err) => {
                c.trans_key = prev_key;
                return Err(err);
            }
        };
        let mut queued = Ok(());
        for pkt in &wrapped_reply {
            if let Err(err) = self.queue_on(c.physical, pkt) {
                queued = Err(err);
                break;
            }
        }
        if let Err(err) = queued {
            channel.notify_closed("failed to queue PeerPortResponse".into());
            c.channel_generation = None;
            c.channel_ready = false;
            c.trans_key = prev_key;
            return Err(err);
        }
        if c.service == crate::protocol::service::CAMERA_METADATA {
            let channel = channel.clone();
            let own_id = self.session.account().short_id();
            let device_type = self.session.account().device_type as u64;
            tokio::spawn(async move {
                let mut events = channel.subscribe();
                loop {
                    let data = match events.recv().await {
                        Ok(ChannelEvent::Data(data)) => data,
                        Ok(ChannelEvent::Closed(_))
                        | Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::warn!(
                                target: "session",
                                "[session] reverse hardware channel lagged by {skipped} events; continuing"
                            );
                            continue;
                        }
                    };
                    let request = match <CameraEnvelope as prost::Message>::decode(data.as_slice())
                    {
                        Ok(request) => request,
                        Err(error) => {
                            tracing::warn!(
                                target: "session",
                                "[session] reverse hardware decode failed: {error:#} bytes={}",
                                data.len(),
                            );
                            continue;
                        }
                    };
                    let req_action = request.body.as_ref().map_or(0, |b| b.action());
                    if req_action != 3 {
                        tracing::debug!(
                            target: "session",
                            "[session] reverse hardware ignored action={req_action} seq={}",
                            request.seq_id()
                        );
                        continue;
                    }
                    let response = metadata_response(&own_id, request.seq_id(), device_type, 4, 0);
                    if let Err(error) = channel.send(&response).await {
                        tracing::warn!(
                            target: "session",
                            "[session] reverse hardware response failed: {error:#}"
                        );
                        break;
                    }
                    tracing::info!(
                        target: "session",
                        "[session] reverse hardware RESPONSE seq={} bytes={}",
                        request.seq_id(),
                        response.len()
                    );
                }
            });
        }
        c.channel = Some(channel);
        c.sdk_port = Some(port);
        self.phase(&format!(
            "responded to inbound SDK port request: full={} service={} port={port}, awaiting association",
            c.full, c.service
        ));
        Ok(())
    }
    pub(super) fn start_sdk(&mut self, c: &LogicalConnection) -> Result<()> {
        tracing::info!(
            target: "session",
            "[session] start_sdk full={} service={} physical={} sdk_id={} key_len={} remote={}",
            c.full,
            c.service,
            c.physical,
            c.sdk_id,
            c.trans_key.len(),
            c.peer_local
        );
        let request =
            ChannelControl::peer_port_request(c.sdk_id as u64, c.full, c.trans_key.to_vec());
        let clear = request.encode();
        let encrypted = c.auth.encrypt(&clear)?;
        let wrapped = try_wrap_sdk(
            if c.peer_local != 0 {
                c.peer_local
            } else {
                c.remote
            },
            &encrypted,
        )?;
        tracing::debug!(
            target: "session",
            "[session] start_sdk queued frames={} first_bytes={} slot={}",
            wrapped.len(),
            wrapped.first().map_or(0, |frame| frame.len()),
            c.peer_local,
        );
        for frame in &wrapped {
            self.queue_on(c.physical, frame)?;
        }
        Ok(())
    }

    pub(super) fn remember_networking_peer(&mut self, device: &NetworkDevice) -> Result<bool> {
        let id = String::from_utf8(device.full_id().to_vec())?;
        if !id.is_empty() {
            ensure!(
                id.len() >= 8 && id.is_ascii(),
                "phone Networking DeviceInfo.f3 is not a valid public device ID"
            );
            *crate::common::lock_or_recover(&self.session.inner.peer_short, "session.peer_short") =
                id[..8].to_owned();
        }
        let region = device.region().to_owned();
        let services_map: std::collections::BTreeMap<String, Vec<u8>> =
            device.services_map().into_iter().collect();
        let service_summary: Vec<String> = services_map
            .iter()
            .filter(|(k, _)| {
                k.contains("mishare")
                    || k.contains("MiShare")
                    || k.contains("LyraShare")
                    || k.contains("universalClipboard")
            })
            .map(|(k, v)| format!("{k}({}B:{})", v.len(), hex::encode(v)))
            .collect();
        {
            let mut prev = self
                .session
                .inner
                .peer_services
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let changed = *prev != services_map;
            *prev = services_map;
            if changed && !service_summary.is_empty() {
                tracing::info!(
                    target: "session",
                    "[session] peer transfer/clipboard services: {}",
                    service_summary.join(", ")
                );
            }
        }
        let lan_ip = device.lan_ip_addr();
        let lan_port = device.lan_port_u16();
        let wifi_ssid = device.wifi_ssid_str();
        if let Some(port) = lan_port {
            *crate::common::lock_or_recover(
                &self.session.inner.peer_lan_port,
                "session.peer_lan_port",
            ) = Some(port);
        }
        if let (Some(ip), Some(port)) = (lan_ip, lan_port) {
            *crate::common::lock_or_recover(&self.session.inner.peer_lan, "session.peer_lan") =
                Some(crate::session::PeerLanInfo {
                    ip,
                    port,
                    ssid: wifi_ssid.clone(),
                });
            tracing::info!(
                target: "session",
                "[session] session={} peer LAN info from Networking updated (has_ssid={})",
                self.session.log_id(),
                wifi_ssid.is_some(),
            );
            tracing::debug!(
                target: "session",
                "[session] session={} peer LAN info from Networking: ip={ip} port={port} ssid={wifi_ssid:?}",
                self.session.log_id(),
            );
        } else if self.transport.kind() == crate::session::LinkKind::Ble {
            tracing::info!(
                target: "session",
                "[session] session={} BLE Networking peer had incomplete LAN info (has_ip={} has_port={} has_ssid={})",
                self.session.log_id(),
                lan_ip.is_some(),
                lan_port.is_some(),
                wifi_ssid.is_some(),
            );
            tracing::debug!(
                target: "session",
                "[session] session={} BLE Networking peer had incomplete LAN info: ip={lan_ip:?} port={lan_port:?} ssid={wifi_ssid:?}",
                self.session.log_id(),
            );
        }
        let learn_region = self.session.inner.options.build_region.is_none()
            && !region.is_empty()
            && *crate::common::lock_or_recover(&self.session.inner.region, "session.region")
                != region;
        if learn_region {
            let mut own = self.own_device.clone();
            own.region = Some(region.clone());
            self.replace_own_device(own);
            *crate::common::lock_or_recover(&self.session.inner.region, "session.region") =
                region.clone();
            self.phase(&format!(
                "Networking: adopting protocol region {region} from authenticated phone"
            ));
        }
        Ok(learn_region)
    }

    pub(super) fn replace_own_device(&mut self, mut device: NetworkDevice) {
        self.service_version = self.service_version.wrapping_add(1);
        device.service_version = Some(self.service_version);
        self.own_device = device;
    }
}

pub(super) fn network_transport(c: &LogicalConnection, module: u8, data: &[u8]) -> Result<Vec<u8>> {
    let payload = crate::protocol::messages::data::NetworkingPayload {
        module,
        body: data.to_vec(),
    }
    .encode();
    let payload = c.auth.encrypt(&payload)?;
    crate::protocol::messages::data::DataFrame {
        kind: crate::protocol::messages::data::DataKind::Networking,
        slot: c.remote,
        encrypted: true,
        payload,
    }
    .try_encode()
}
