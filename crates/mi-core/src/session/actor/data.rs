//! Networking and SDK data-plane dispatch.
use super::super::{NETWORKING, SessionEvent};
use super::logical::network_transport;
use super::{LogicalConnection, PhysicalActor};
use crate::{
    Result,
    protocol::messages::{
        camera::{CameraEnvelope, metadata_response},
        data::{DataFrame, DataKind, NetworkingPayload},
        device::{NetworkingMessage, encode_networking_reply, encode_networking_sync},
        sdk::{ChannelBody, ChannelControl},
    },
};
use prost::Message as _;
use std::net::SocketAddr;

/// Gate enforcing that every post-auth data frame (`Networking` and `Sdk`) carries
/// an authenticated AEAD payload and never trusts a peer-claimed `encrypted=false`.
pub(super) fn should_accept_data_frame(frame_encrypted: bool, auth_complete: bool) -> bool {
    frame_encrypted && auth_complete
}

/// HyperOS sends the one-shot `PeerPortResponse` `ChannelControl` frame for an
/// outbound SDK channel (e.g. `miLyraShareTransfer`) with header `encrypted=false`
/// and a plaintext protobuf body. Allow that exact control frame ONLY when the
/// logical channel is already account-authenticated, outgoing, awaiting association,
/// and `request_id` matches the local `sdk_id`.
pub(super) fn is_valid_plaintext_peer_port_response(
    frame: &DataFrame,
    auth_complete: bool,
    outgoing: bool,
    awaiting_channel: bool,
    service: &str,
    expected_sdk_id: u32,
) -> bool {
    !frame.encrypted
        && frame.kind == DataKind::Sdk
        && auth_complete
        && outgoing
        && awaiting_channel
        && service != NETWORKING
        && service != crate::protocol::service::CAMERA_METADATA
        && matches!(
            ChannelControl::decode(frame.payload.as_slice()),
            Ok(ChannelControl {
                body: ChannelBody::PeerPortResponse { request_id, .. },
                ..
            }) if request_id == expected_sdk_id as u64
        )
}

/// Some HyperOS models (e.g. REDMI K90 / K90 Ultra) send inbound SDK control
/// `PeerPortRequest` frames with header `encrypted=false` after account
/// authentication completed (Issue #20). The protobuf `full` field inside
/// `PeerPortRequest` may carry the peer's own non-zero ID rather than our
/// logical `expected_full`, so validate frame kind, post-auth state, inbound
/// direction, non-`NETWORKING`/`CAMERA_METADATA` service, `kind == 2`, and a
/// 32-byte key. A plaintext repeat request must never replace the
/// authenticated `trans_key`.
pub(super) fn is_valid_plaintext_peer_port_request(
    frame: &DataFrame,
    auth_complete: bool,
    outgoing: bool,
    service: &str,
) -> bool {
    !frame.encrypted
        && frame.kind == DataKind::Sdk
        && auth_complete
        && !outgoing
        && service != NETWORKING
        && service != crate::protocol::service::CAMERA_METADATA
        && matches!(
            ChannelControl::decode(frame.payload.as_slice()),
            Ok(ChannelControl {
                kind: 2,
                body: ChannelBody::PeerPortRequest { key, .. },
            }) if key.len() == 32
        )
}

impl PhysicalActor {
    pub(super) async fn receive_data(&mut self, frame: DataFrame, physical_id: u8) -> Result<()> {
        tracing::debug!(
            target: "session",
            "[session] data frame slot={} kind={:?} len={} candidates={:?}",
            frame.slot,
            frame.kind,
            frame.payload.len(),
            self.connections
                .values()
                .filter(|c| c.local == frame.slot || c.remote == frame.slot)
                .map(|c| (c.local, c.remote, c.service.as_str(), c.outgoing))
                .collect::<Vec<_>>()
        );
        let local_match = self
            .connections
            .iter()
            .find_map(|(full, c)| (c.local == frame.slot).then_some(*full));
        let inbound_camera = if frame.kind == DataKind::Sdk {
            self.connections.iter().find_map(|(full, c)| {
                (!c.outgoing
                    && c.service == crate::protocol::service::CAMERA_METADATA
                    && c.remote == frame.slot)
                    .then_some(*full)
            })
        } else {
            None
        };
        let mut candidates = Vec::new();
        if let Some(full) = local_match {
            candidates.push(full);
        }
        if let Some(full) = inbound_camera
            && !candidates.contains(&full)
        {
            candidates.push(full);
        }
        // SDK data from an inbound logical may carry the phone's own slot,
        // while control frames carry ours. Large metadata frames therefore try
        // the inbound CAMERA_METADATA connection first; the AEAD tag decides.
        if frame.kind == DataKind::Sdk && frame.payload.len() > 256 {
            candidates.reverse();
        }
        let mut chosen = None;
        for full in candidates {
            let Some(candidate) = self.connections.get(&full) else {
                continue;
            };
            if candidate.physical != physical_id {
                continue;
            }
            let clear = if should_accept_data_frame(frame.encrypted, candidate.auth.complete()) {
                match candidate.auth.decrypt(&frame.payload) {
                    Ok(clear) => clear,
                    Err(error) => {
                        tracing::debug!(
                            target: "session",
                            "[session] data frame slot {} candidate full={} service={} decrypt failed: {error:#}",
                            frame.slot,
                            full,
                            candidate.service
                        );
                        continue;
                    }
                }
            } else if is_valid_plaintext_peer_port_response(
                &frame,
                candidate.auth.complete(),
                candidate.outgoing,
                candidate.channel.is_none(),
                &candidate.service,
                candidate.sdk_id,
            ) {
                tracing::debug!(
                    target: "session",
                    "[session] accepted plaintext PeerPortResponse slot={} full={} service={} sdk_id={}",
                    frame.slot,
                    full,
                    candidate.service,
                    candidate.sdk_id
                );
                frame.payload.clone()
            } else if is_valid_plaintext_peer_port_request(
                &frame,
                candidate.auth.complete(),
                candidate.outgoing,
                &candidate.service,
            ) {
                tracing::debug!(
                    target: "session",
                    "[session] accepted plaintext PeerPortRequest slot={} full={} service={} reusing_port={}",
                    frame.slot,
                    full,
                    candidate.service,
                    candidate.sdk_port.is_some()
                );
                frame.payload.clone()
            } else {
                tracing::warn!(
                    target: "session",
                    "[session] rejected unencrypted or pre-auth data frame slot={} kind={:?} full={} service={} encrypted={} auth_complete={}",
                    frame.slot,
                    frame.kind,
                    full,
                    candidate.service,
                    frame.encrypted,
                    candidate.auth.complete()
                );
                continue;
            };
            chosen = Some((full, clear));
            break;
        }
        let Some((full, clear)) = chosen else {
            tracing::warn!(
                target: "session",
                "[session] data frame slot {} could not be routed; known={:?}",
                frame.slot,
                self.connections
                    .values()
                    .map(|c| (c.local, c.remote, c.service.as_str()))
                    .collect::<Vec<_>>()
            );
            return Ok(());
        };
        let Some(mut c) = self.connections.remove(&full) else {
            return Ok(());
        };
        let from_encrypted_frame = frame.encrypted;
        let result = self
            .dispatch_data(&mut c, full, physical_id, &clear, from_encrypted_frame)
            .await;
        self.connections.insert(full, c);
        result
    }

    async fn dispatch_data(
        &mut self,
        c: &mut LogicalConnection,
        full: u32,
        physical_id: u8,
        clear: &[u8],
        from_encrypted_frame: bool,
    ) -> Result<()> {
        if c.physical != physical_id {
            tracing::warn!(
                target: "session",
                "[session] ignoring data frame on mismatched physical={physical_id} expected={} full={full} service={}",
                c.physical,
                c.service
            );
            return Ok(());
        }
        if c.service == NETWORKING {
            let payload = match NetworkingPayload::decode(clear) {
                Ok(payload) => payload,
                Err(error) => {
                    tracing::warn!(
                        target: "session",
                        "[session] ignoring malformed NetworkingPayload full={full}: {error:#}"
                    );
                    return Ok(());
                }
            };
            if payload.module == 0 {
                let message = match NetworkingMessage::decode(&payload.body) {
                    Ok(message) => message,
                    Err(error) => {
                        tracing::warn!(
                            target: "session",
                            "[session] ignoring malformed NetworkingMessage full={full}: {error:#}"
                        );
                        return Ok(());
                    }
                };
                match message {
                    NetworkingMessage::Sync { device, .. } => {
                        if let Err(error) = self.remember_networking_peer(&device) {
                            tracing::warn!(
                                target: "session",
                                "[session] ignoring invalid Networking Sync peer full={full}: {error:#}"
                            );
                            return Ok(());
                        }
                        let reply = encode_networking_reply(0, 1, &self.own_device);
                        self.queue_on(c.physical, &network_transport(c, 0, &reply)?)?;
                        if !c.outgoing {
                            c.phase = 3;
                            self.phase(&format!(
                                "inbound Networking sync request authenticated, reply queued full={full}"
                            ));
                            if let Some(ready) = self.ready.take() {
                                self.phase("Connected");
                                self.session
                                    .lifecycle()
                                    .transition(crate::session::SessionState::NetworkingReady);
                                if let Some(kind) = self.session.link_kind() {
                                    self.session
                                        .lifecycle()
                                        .transition(crate::session::SessionState::Active { kind });
                                }
                                let _ = ready.send(Ok(()));
                            }
                        }
                    }
                    NetworkingMessage::Reply { status, device, .. } => {
                        if status != 0 {
                            tracing::warn!(
                                target: "session",
                                "[session] Networking sync reply rejected status={status} full={full}"
                            );
                            if let Some(ready) = self.ready.take() {
                                let _ = ready.send(Err(anyhow::anyhow!(
                                    "Networking sync rejected: {status}"
                                )));
                            }
                            return Ok(());
                        }
                        let region_changed = match self.remember_networking_peer(&device) {
                            Ok(changed) => changed,
                            Err(error) => {
                                tracing::warn!(
                                    target: "session",
                                    "[session] ignoring invalid Networking Reply peer full={full}: {error:#}"
                                );
                                return Ok(());
                            }
                        };
                        if region_changed {
                            let sync = encode_networking_sync(1, &self.own_device);
                            self.queue_on(c.physical, &network_transport(c, 0, &sync)?)?;
                        }
                        if let Some(ready) = self.ready.take() {
                            self.phase("Connected");
                            self.session
                                .lifecycle()
                                .transition(crate::session::SessionState::NetworkingReady);
                            if let Some(kind) = self.session.link_kind() {
                                self.session
                                    .lifecycle()
                                    .transition(crate::session::SessionState::Active { kind });
                            }
                            let _ = ready.send(Ok(()));
                        }
                    }
                    _ => {}
                }
            }
            let _ = self.session.inner.events.send(SessionEvent::Networking {
                module: payload.module,
                data: payload.body,
            });
        } else if c.service == crate::protocol::service::CAMERA_METADATA {
            self.receive_hardware_service(c, clear, from_encrypted_frame)
                .await;
        } else {
            let control = match ChannelControl::decode(clear) {
                Ok(control) => control,
                Err(error) => {
                    tracing::warn!(
                        target: "session",
                        "[session] ignoring malformed SDK control frame full={full} service={}: {error:#}",
                        c.service
                    );
                    return Ok(());
                }
            };
            match control.body {
                ChannelBody::PeerPortResponse {
                    request_id,
                    sdk_id,
                    port,
                    ..
                } if c.outgoing => {
                    if request_id != c.sdk_id as u64 {
                        tracing::warn!(
                            target: "session",
                            "[session] ignoring mismatched PeerPortResponse full={full} service={} expected={} got={request_id}",
                            c.service,
                            c.sdk_id
                        );
                        return Ok(());
                    }
                    if c.channel.is_some() {
                        tracing::debug!(
                            target: "session",
                            "[session] duplicate PeerPortResponse ignored full={full} service={}",
                            c.service
                        );
                    } else {
                        let (local_ip, peer_ip) = self.route_for(c.physical);
                        match crate::transport::net_bypass::bind_udp_to_local(local_ip)
                            .await
                            .map_err(anyhow::Error::from)
                            .and_then(|socket| {
                                self.spawn_media(
                                    c,
                                    socket,
                                    Some(SocketAddr::from((peer_ip, port))),
                                    sdk_id,
                                    false,
                                )
                            }) {
                            Ok(channel) => c.channel = Some(channel),
                            Err(error) => {
                                tracing::warn!(
                                    target: "session",
                                    "[session] failed to open media channel full={full} service={}: {error:#}",
                                    c.service
                                );
                                if let Some(reply) = c.reply.take() {
                                    let _ = reply.send(Err(error));
                                }
                            }
                        }
                    }
                }
                ChannelBody::PeerPortRequest { id, key, .. } if !c.outgoing => {
                    if let Err(error) = self
                        .respond_peer_port(c, id, &key, from_encrypted_frame)
                        .await
                    {
                        tracing::warn!(
                            target: "session",
                            "[session] respond_peer_port failed full={full} service={}: {error:#}",
                            c.service
                        );
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// Minimal PC-side hardware metadata responder so the phone keeps this peer
    /// online. The PC exposes no distributable hardware, so the response carries
    /// an empty list.
    async fn receive_hardware_service(
        &mut self,
        c: &mut LogicalConnection,
        data: &[u8],
        from_encrypted_frame: bool,
    ) {
        tracing::debug!(
            target: "session",
            "[session] hardware-service bytes={}",
            data.len(),
        );
        if let Ok(control) = ChannelControl::decode(data) {
            match control.body {
                ChannelBody::PeerPortRequest { id, key, .. } if !c.outgoing => {
                    if let Err(error) = self
                        .respond_peer_port(c, id, &key, from_encrypted_frame)
                        .await
                    {
                        tracing::warn!(
                            target: "session",
                            "[session] hardware-service respond_peer_port failed: {error:#}"
                        );
                    }
                    return;
                }
                ChannelBody::PeerPortResponse {
                    request_id,
                    sdk_id,
                    port,
                    ..
                } if c.outgoing => {
                    if request_id != c.sdk_id as u64 {
                        tracing::warn!(
                            target: "session",
                            "[session] hardware-service ignoring mismatched PeerPortResponse expected={} got={request_id}",
                            c.sdk_id
                        );
                        return;
                    }
                    if c.channel.is_some() {
                        return;
                    }
                    let (local_ip, peer_ip) = self.route_for(c.physical);
                    match crate::transport::net_bypass::bind_udp_to_local(local_ip)
                        .await
                        .map_err(anyhow::Error::from)
                        .and_then(|socket| {
                            self.spawn_media(
                                c,
                                socket,
                                Some(SocketAddr::from((peer_ip, port))),
                                sdk_id,
                                false,
                            )
                        }) {
                        Ok(channel) => {
                            c.channel = Some(channel);
                            tracing::info!(
                                target: "session",
                                "[session] hardware-service PeerPortResponse port={} sdk_id={}",
                                port,
                                sdk_id
                            );
                        }
                        Err(error) => {
                            tracing::warn!(
                                target: "session",
                                "[session] hardware-service failed to open media channel: {error:#}"
                            );
                            if let Some(reply) = c.reply.take() {
                                let _ = reply.send(Err(error));
                            }
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        let response = match CameraEnvelope::decode(data) {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!(target: "session", "[session] hardware-service decode failed: {error:#}");
                return;
            }
        };
        let req_action = response.body.as_ref().map_or(0, |b| b.action());
        tracing::info!(
            target: "session",
            "[session] hardware-service recv action={req_action} seq={} type={}",
            response.seq_id(),
            response.packet_type()
        );
        let (action, status) = match req_action {
            3 => (4, 0),
            5 => (6, 4),
            _ => return,
        };
        let own_id = self.session.account().short_id();
        let device_type = self.session.account().device_type as u64;
        let packet = metadata_response(&own_id, response.seq_id(), device_type, action, status);
        if let Some(channel) = &c.channel
            && let Err(error) = channel.try_send(&packet)
        {
            tracing::warn!(
                target: "session",
                "[session] hardware-service response dropped (queue full or closed): {error:#}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_valid_plaintext_peer_port_request, is_valid_plaintext_peer_port_response,
        should_accept_data_frame,
    };
    use crate::protocol::messages::{
        data::{DataFrame, DataKind},
        sdk::ChannelControl,
    };

    fn sdk_frame(encrypted: bool, kind: DataKind, payload: Vec<u8>) -> DataFrame {
        DataFrame {
            slot: 2,
            kind,
            encrypted,
            payload,
        }
    }

    #[test]
    fn rejects_plaintext_or_preauth_sdk_data_frames() {
        assert!(!should_accept_data_frame(false, true));
        assert!(!should_accept_data_frame(true, false));
        assert!(!should_accept_data_frame(false, false));
        assert!(should_accept_data_frame(true, true));
    }

    #[test]
    fn allows_only_matching_plaintext_peer_port_response_after_auth() {
        let ok_payload = ChannelControl::peer_port_response(1234, 5678, 59593).encode();
        let req_payload = ChannelControl::peer_port_request(1234, 999, vec![1; 32]).encode();
        let ok_frame = sdk_frame(false, DataKind::Sdk, ok_payload.clone());
        let net_frame = sdk_frame(false, DataKind::Networking, ok_payload.clone());
        let req_frame = sdk_frame(false, DataKind::Sdk, req_payload);
        assert!(is_valid_plaintext_peer_port_response(
            &ok_frame,
            true,
            true,
            true,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            1234,
        ));
        // Wrong request_id
        assert!(!is_valid_plaintext_peer_port_response(
            &ok_frame,
            true,
            true,
            true,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            9999,
        ));
        // Pre-auth, inbound, already associated, wrong kind, wrong service, or non-response body
        assert!(!is_valid_plaintext_peer_port_response(
            &ok_frame,
            false,
            true,
            true,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            1234,
        ));
        assert!(!is_valid_plaintext_peer_port_response(
            &ok_frame,
            true,
            false,
            true,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            1234,
        ));
        assert!(!is_valid_plaintext_peer_port_response(
            &ok_frame,
            true,
            true,
            false,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            1234,
        ));
        assert!(!is_valid_plaintext_peer_port_response(
            &net_frame,
            true,
            true,
            true,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            1234,
        ));
        assert!(!is_valid_plaintext_peer_port_response(
            &ok_frame,
            true,
            true,
            true,
            super::NETWORKING,
            1234,
        ));
        assert!(!is_valid_plaintext_peer_port_response(
            &req_frame,
            true,
            true,
            true,
            "com.miui.mishare.connectivity:miLyraShareTransfer",
            1234,
        ));
    }

    #[test]
    fn allows_post_auth_inbound_plaintext_peer_port_request() {
        let service = "com.miui.mishare.connectivity:miLyraShareTransfer";
        let ok_payload = ChannelControl::peer_port_request(1234, 0x5678, vec![1; 32]).encode();
        let short_key =
            ChannelControl::peer_port_request(1234, 0x5678, vec![1; 16]).encode();
        let resp_payload =
            ChannelControl::peer_port_response(1234, 5678, 59593).encode();
        let ok_frame = sdk_frame(false, DataKind::Sdk, ok_payload);
        let short_key_frame = sdk_frame(false, DataKind::Sdk, short_key);
        let resp_frame = sdk_frame(false, DataKind::Sdk, resp_payload);
        let net_frame = sdk_frame(false, DataKind::Networking, ChannelControl::peer_port_request(
            1234,
            0x5678,
            vec![1; 32],
        )
        .encode());
        assert!(is_valid_plaintext_peer_port_request(&ok_frame, true, false, service));
        // full == 0 wildcard is accepted.
        assert!(is_valid_plaintext_peer_port_request(
            &sdk_frame(
                false,
                DataKind::Sdk,
                ChannelControl::peer_port_request(1234, 0, vec![1; 32]).encode(),
            ),
            true,
            false,
            service,
        ));
        // HyperOS phones (Issue #20) populate PeerPortRequest.full with the peer's
        // own non-zero ID; post-auth inbound requests with a 32-byte key must pass.
        let peer_full_frame = sdk_frame(
            false,
            DataKind::Sdk,
            ChannelControl::peer_port_request(1234, 0x9999, vec![1; 32]).encode(),
        );
        assert!(is_valid_plaintext_peer_port_request(
            &peer_full_frame,
            true,
            false,
            service,
        ));
        // Pre-auth, outgoing (response path), wrong kind, wrong service, short key, non-request body
        assert!(!is_valid_plaintext_peer_port_request(
            &ok_frame,
            false,
            false,
            service,
        ));
        assert!(!is_valid_plaintext_peer_port_request(
            &ok_frame,
            true,
            true,
            service,
        ));
        assert!(!is_valid_plaintext_peer_port_request(
            &net_frame,
            true,
            false,
            service,
        ));
        assert!(!is_valid_plaintext_peer_port_request(
            &ok_frame,
            true,
            false,
            super::NETWORKING,
        ));
        assert!(!is_valid_plaintext_peer_port_request(
            &ok_frame,
            true,
            false,
            crate::protocol::service::CAMERA_METADATA,
        ));
        assert!(!is_valid_plaintext_peer_port_request(
            &short_key_frame,
            true,
            false,
            service,
        ));
        assert!(!is_valid_plaintext_peer_port_request(
            &resp_frame,
            true,
            false,
            service,
        ));
    }
}
