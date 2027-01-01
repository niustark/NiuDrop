// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Outgoing transfer state machine reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) transfer probe scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! Sending one batch of files to a Huawei / HarmonyOS peer.

use crate::{
    dfile,
    files::Outgoing,
    handshake::{self, *},
    identity::Identity,
    wire::{
        bad, field, json, open12, parse_json, random, read_frame, tlv, tlvs, write, Header, Key,
        Session,
    },
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    future::Future,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpSocket, TcpStream},
    time::{timeout, timeout_at, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    Delivered,
    Declined,
    Cancelled,
}

pub struct Job<'a> {
    pub me: &'a Identity,
    pub name: &'a str,
    /// This PC's address on the peer's LAN.
    pub local: Ipv4Addr,
    pub to: SocketAddrV4,
    pub files: &'a [Outgoing],
}

impl Job<'_> {
    async fn open_tcp(&self, port: u16) -> io::Result<TcpStream> {
        let socket = TcpSocket::new_v4()?;
        socket.bind(SocketAddrV4::new(self.local, 0).into())?;
        let destination = SocketAddr::new((*self.to.ip()).into(), port);
        let connect = timeout(Duration::from_secs(3), socket.connect(destination));
        let stream = match connect.await {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                return Err(io::Error::new(
                    err.kind(),
                    format!("port {port} unreachable: {err}"),
                ))
            }
            Err(_) => return Err(io::ErrorKind::TimedOut.into()),
        };
        stream.set_nodelay(true)?;
        Ok(stream)
    }

    fn points_at_peer(&self, address: &Value) -> bool {
        address.as_str() == Some(self.to.ip().to_string().as_str())
    }
}

/// Adapter around `read_frame` with an absolute deadline.
async fn frame_before(stream: &mut TcpStream, deadline: Instant) -> io::Result<crate::wire::Frame> {
    let wait = Duration::from_secs(60);
    timeout_at(deadline, read_frame(stream, wait))
        .await
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

pub async fn send(
    job: &Job<'_>,
    stop: impl Future<Output = ()>,
    mut report: impl FnMut(u64),
) -> io::Result<Sent> {
    tokio::pin!(stop);
    let mut stream = job.open_tcp(job.to.port()).await?;
    let session = tokio::select! {
        attempt = handshake::connect(&mut stream, job.me) => attempt?,
        _ = &mut stop => return Ok(Sent::Cancelled),
    };
    let offer_packet = session.app(&handshake::offer(job.files, job.name), 5);
    write(&mut stream, &offer_packet).await?;

    let mut state = TransferState {
        accepted: false,
        checkpoint: "offer sent",
    };
    let outcome = tokio::select! {
        result = drive_transfer(job, &mut stream, &session, &mut state, &mut report) => result,
        _ = &mut stop => Ok(Sent::Cancelled),
    };
    if let Err(err) = &outcome {
        eprintln!("Huawei Share send stopped at: {} ({err})", state.checkpoint);
    }
    match &outcome {
        Ok(Sent::Delivered) => {
            // Drain the peer's final control/DFile messages in the background.
            tokio::spawn(async move {
                let _ = read_frame(&mut stream, Duration::from_secs(2)).await;
            });
        }
        _ if state.accepted => {
            let cancel_packet = session.app(&word(2, "senderCancel"), 100);
            if write(&mut stream, &cancel_packet).await.is_ok() {
                let _ = read_frame(&mut stream, Duration::from_secs(2)).await;
            }
        }
        _ => {}
    }
    outcome
}

struct TransferState {
    accepted: bool,
    checkpoint: &'static str,
}

struct Sequence(u64);

impl Sequence {
    fn take(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

struct OpenChannels {
    bytes: Option<(TcpStream, Key)>,
}

async fn drive_transfer(
    job: &Job<'_>,
    stream: &mut TcpStream,
    session: &Session,
    state: &mut TransferState,
    report: &mut impl FnMut(u64),
) -> io::Result<Sent> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let local_text = job.local.to_string();
    let phone_text = job.to.ip().to_string();
    let file_key: Key = random();
    let my_meta = json(&meta(job.name, &job.me.node_id()));
    let mut seq = Sequence(5);
    let mut flags = Flags::default();
    let mut channels = OpenChannels { bytes: None };

    loop {
        // Let the peer introduce itself first, but break the silence after a pause
        // so that Windows-to-Windows transfers do not stall.
        if flags.lan_answered && !flags.meta_exchanged {
            let mut probe_byte = [0u8; 1];
            let quiet_probe = stream.peek(&mut probe_byte);
            if timeout(Duration::from_secs(3), quiet_probe).await.is_err() {
                flags.meta_exchanged = true;
                let mut header = Header::new(5, 0);
                header.magic = META_INFO;
                let packet = session.channel(header, &my_meta, seq.take());
                write(stream, &packet).await?;
            }
        }

        let frame = frame_before(stream, deadline).await?;
        match frame.header.module {
            9 => {
                let body = session.open_message(&frame.payload)?;
                if refused(&body) {
                    return Ok(if state.accepted {
                        Sent::Cancelled
                    } else {
                        Sent::Declined
                    });
                }
                handle_app_message(
                    job,
                    stream,
                    session,
                    state,
                    &mut flags,
                    &mut seq,
                    &body,
                    &local_text,
                    &phone_text,
                )
                .await?;
            }
            21 => {
                let (header, plain) = session.open_inner(&frame.payload)?;
                match (header.magic, header.module, header.flags) {
                    (META_INFO, ..) => {
                        state.checkpoint = "device information";
                        parse_json(&plain)?;
                        if !flags.meta_exchanged {
                            flags.meta_exchanged = true;
                            let echo = session.channel(header, &my_meta, seq.take());
                            write(stream, &echo).await?;
                        }
                    }
                    (META_ACK, ..) if plain == META_ACK_TEXT => {
                        state.checkpoint = "channel request";
                        let ack = session.channel(header, META_ACK_TEXT, seq.take());
                        write(stream, &ack).await?;
                        if !flags.port_probe_sent {
                            flags.port_probe_sent = true;
                            let probe_socket = TcpListener::bind((job.local, 0)).await?;
                            let probe_port = probe_socket.local_addr()?.port();
                            drop(probe_socket);
                            let request = verify_lan(job.local, probe_port);
                            let packet = session.channel(channel_header(16), &request, seq.take());
                            write(stream, &packet).await?;
                        }
                    }
                    (CHANNEL, 16, 1) => {
                        let value = parse_json(&plain)?;
                        if value["CODE"] != 3 || !job.points_at_peer(&value["P2P_IP"]) {
                            return Err(bad("byte-channel endpoint does not match peer"));
                        }
                        let endpoint_port = port(&value)?;
                        let pair = establish_bytes_channel(job, session, endpoint_port).await?;
                        channels.bytes = Some(pair);
                        state.checkpoint = "byte channel";
                        let request = object(json!({
                            "MY_CHANNEL_ID": 1,
                            "MY_IP": local_text,
                            "DEVICE_ID": job.me.sender_id(),
                            "CODE": 1538,
                            "API_VERSION": 2,
                            "BUSINESS_TYPE": 3,
                            "STREAM_TYPE": 255,
                            "CHANNEL_TYPE": 1,
                            "UDP_CONN_TYPE": 1,
                            "BUS_NAME": "IShareReceiverFileSession",
                            "CLIENT_BUS_NAME": "IShareSenderFileSession",
                            "PKG_NAME": PACKAGE,
                            "TRANS_CAPABILITY": 0,
                            "SESSION_KEY": STANDARD.encode(file_key),
                        }));
                        let packet = session.channel(channel_header(17), &request, seq.take());
                        write(stream, &packet).await?;
                    }
                    (CHANNEL, 17, 1) => {
                        let value = parse_json(&plain)?;
                        if value["CODE"] != 1538 || !job.points_at_peer(&value["MY_IP"]) {
                            return Err(bad("file-channel endpoint does not match peer"));
                        }
                        let (mut preview_stream, preview_key) =
                            channels.bytes.take().ok_or_else(|| bad("no byte channel opened"))?;
                        let file_port = port(&value)?;
                        let file_conn = job.open_tcp(file_port).await?;
                        let mut sender = dfile::Sender::open(file_conn, file_key).await?;
                        state.checkpoint = "file channel";
                        // Preview must be sent before the phone closes channel setup.
                        await_preview_ack(
                            &mut preview_stream,
                            &preview_key,
                            session,
                            job.files,
                        )
                        .await?;
                        state.checkpoint = "file data";
                        return tokio::select! {
                            result = sender.send(job.files, report) => result.map(|()| Sent::Delivered),
                            _ = peer_cancelled(stream, session) => Ok(Sent::Cancelled),
                        };
                    }
                    _ => return Err(bad("unhandled channel control message")),
                }
            }
            _ => return Err(bad("unexpected frame module during transfer")),
        }
    }
}

#[derive(Default)]
struct Flags {
    accepted_reply_sent: bool,
    lan_answered: bool,
    port_probe_sent: bool,
    meta_exchanged: bool,
}

fn channel_header(module: u32) -> Header {
    Header {
        magic: CHANNEL,
        ..Header::new(module, rand::random())
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_app_message(
    job: &Job<'_>,
    stream: &mut TcpStream,
    session: &Session,
    state: &mut TransferState,
    flags: &mut Flags,
    seq: &mut Sequence,
    body: &[u8],
    local_text: &str,
    phone_text: &str,
) -> io::Result<()> {
    if body == word(1, "user_confirm") && !flags.accepted_reply_sent {
        flags.accepted_reply_sent = true;
        state.accepted = true;
        state.checkpoint = "accepted";
        let mut selection = Vec::new();
        for tag in [1usize, 2, 3] {
            selection.extend_from_slice(&tlv(tag, b""));
        }
        selection.extend_from_slice(&tlv(4, local_text.as_bytes()));
        let reply = session.app(&tlv(4, &selection), seq.take());
        write(stream, &reply).await?;
    }
    for (tag, value) in tlvs(body)? {
        if tag == 5 && !flags.lan_answered {
            flags.lan_answered = true;
            state.checkpoint = "network answer";
            let packet = session.app(&logical(job.local), seq.take());
            write(stream, &packet).await?;
        }
        if tag == 10 {
            let address_fields = tlvs(value)?;
            if field(&address_fields, 1) != Some(phone_text.as_bytes()) {
                return Err(bad("peer announced a different IP address"));
            }
        }
    }
    Ok(())
}

/// Resolves when the peer refuses the transfer on the control connection.
async fn peer_cancelled(stream: &mut TcpStream, session: &Session) {
    loop {
        let frame = read_frame(stream, Duration::from_secs(86_400)).await;
        let Ok(frame) = frame else {
            break;
        };
        if frame.header.module != 9 {
            continue;
        }
        if session
            .open_message(&frame.payload)
            .is_ok_and(|body| refused(&body))
        {
            return;
        }
    }
    std::future::pending::<()>().await
}

async fn establish_bytes_channel(
    job: &Job<'_>,
    session: &Session,
    port: u16,
) -> io::Result<(TcpStream, Key)> {
    let mut stream = job.open_tcp(port).await?;
    let key: Key = random();
    let mut header = Header::new(6, rand::random());
    header.flags = 0x94;
    let greet = object(json!({
        "CODE": 1,
        "API_VERSION": 2,
        "BUS_NAME": "IShareReceiverBytesSession",
        "CLIENT_BUS_NAME": "IShareSenderBytesSession",
        "PKG_NAME": PACKAGE,
        "MTU_SIZE": 4194304,
        "TRANS_CAPABILITY": 0,
        "ROUTE_TYPE": 2,
        "DEVICE_ID": job.me.sender_id(),
        "BUSINESS_TYPE": 1,
        "TRANS_FLAGS": 2,
        "SESSION_KEY": STANDARD.encode(key),
    }));
    write(&mut stream, &session.inner(header, &greet)).await?;
    let response = read_frame(&mut stream, Duration::from_secs(5)).await?;
    let plain = open12(&session.key, &response.payload)?;
    let value = parse_json(&plain)?;
    let accepted = response.header.module == 6
        && response.header.flags == 0x95
        && value["CODE"] == 1
        && value["ERR_CODE"].is_null();
    if !accepted {
        return Err(bad("peer rejected byte channel greeting"));
    }
    Ok((stream, key))
}

async fn await_preview_ack(
    stream: &mut TcpStream,
    key: &Key,
    session: &Session,
    files: &[Outgoing],
) -> io::Result<()> {
    let names_message = session.message(&preview(files));
    write(stream, &bytes_frame(key, &names_message)).await?;
    let expected = word(8, "previewOK");
    for _ in 0..4 {
        let next = timeout(Duration::from_secs(8), read_bytes(stream, key))
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))?;
        if session.open_message(&next)? == expected {
            return Ok(());
        }
    }
    Err(bad("peer never acknowledged the preview list"))
}