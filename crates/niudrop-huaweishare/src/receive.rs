// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Incoming transfer state machine reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) transfer scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! One incoming Huawei Share transfer.

use crate::{
    dfile,
    files::free_space,
    handshake::{self, *},
    identity::Identity,
    wire::{
        bad, field, open12, parse_json, read_frame, tlv, tlvs, write, Frame, Header, Key, Session,
        MAGIC,
    },
};
use serde_json::json;
use std::{
    future::Future,
    io,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::BufReader,
    net::{
        tcp::{OwnedReadHalf, OwnedWriteHalf},
        TcpListener, TcpStream,
    },
    sync::mpsc,
    task::JoinSet,
    time::timeout,
};

pub const PORTS: std::ops::Range<u16> = 38790..38820;
const CONTROL_TIMEOUT: Duration = Duration::from_secs(30);
const FOREVER: Duration = Duration::from_secs(86_400);
const DISK_HEADROOM_BYTES: u64 = 16 << 20;

/// Returns `(required, available)` when the destination volume cannot hold the
/// offered files plus headroom. `None` means "enough space or unknown free space".
fn space_shortfall(total: u64, available: Option<u64>) -> Option<(u64, u64)> {
    let required = total.saturating_add(DISK_HEADROOM_BYTES);
    available
        .filter(|&free| free <= required)
        .map(|free| (required, free))
}

pub async fn listen(address: Ipv4Addr) -> io::Result<TcpListener> {
    let mut error = io::Error::from(io::ErrorKind::AddrInUse);
    for candidate in PORTS {
        match TcpListener::bind((address, candidate)).await {
            Ok(listener) => return Ok(listener),
            Err(err) => error = err,
        }
    }
    Err(error)
}

pub struct Job<'a> {
    pub me: &'a Identity,
    pub name: &'a str,
    pub local: Ipv4Addr,
    pub phone: Ipv4Addr,
    pub folder: &'a Path,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// All files were received and stored under the destination directory.
    Received(Vec<PathBuf>),
    /// Declined by the user, cancelled, or the peer hung up.
    Cancelled,
    /// Rejected before asking because the destination volume lacks free space.
    InsufficientSpace {
        total: u64,
        required: u64,
        available: u64,
    },
}

enum Event {
    Control(Frame),
    BytesReady(OwnedWriteHalf, Header, Key),
    BytesPayload(Vec<u8>),
    FileChannel(OwnedWriteHalf),
    FileFrame(dfile::Frame),
    Broken(&'static str, io::Error),
}

struct Incoming<'a> {
    job: &'a Job<'a>,
    session: &'a Session,
    control_out: &'a mut OwnedWriteHalf,
    events_out: mpsc::Sender<Event>,
    workers: &'a mut JoinSet<()>,
    offer: &'a Offer,
    byte_sink: Option<(OwnedWriteHalf, Key)>,
    file_ack: Option<OwnedWriteHalf>,
    assembler: Option<dfile::Receiver>,
    preview_acknowledged: bool,
    meta_sent: bool,
}

pub async fn receive<A, F>(
    job: &Job<'_>,
    stream: TcpStream,
    stop: impl Future<Output = ()>,
    ask: A,
    mut progress: impl FnMut(u64, u64),
) -> io::Result<Outcome>
where
    A: FnOnce(usize, u64) -> F,
    F: Future<Output = bool>,
{
    stream.set_nodelay(true)?;
    let mut stream = stream;
    let (session, offer) = match timeout(Duration::from_secs(24), handshake::accept(&mut stream, job.me)).await {
        Ok(result) => result?,
        Err(_) => return Err(io::ErrorKind::TimedOut.into()),
    };
    let (read_half, mut control_out) = stream.into_split();
    let (events_out, mut events) = mpsc::channel(64);
    let mut workers = JoinSet::new();
    workers.spawn(control_reader(read_half, events_out.clone()));
    tokio::pin!(stop);

    if let Some((required, available)) = space_shortfall(offer.total, free_space(job.folder)) {
        eprintln!(
            "Huawei Share: destination volume lacks free space (folder={}, total={}, required={required}, available={available})",
            job.folder.display(),
            offer.total
        );
        write(&mut control_out, &session.app(&word(1, "user_reject"), 5)).await?;
        return Ok(Outcome::InsufficientSpace {
            total: offer.total,
            required,
            available,
        });
    }
    let proceed = tokio::select! {
        answer = ask(offer.count, offer.total) => answer,
        _ = peer_hung_up(&mut events, &session) => return Ok(Outcome::Cancelled),
        _ = &mut stop => false,
    };
    if !proceed {
        write(&mut control_out, &session.app(&word(1, "user_reject"), 5)).await?;
        return Ok(Outcome::Cancelled);
    }
    write(&mut control_out, &session.app(&word(1, "user_confirm"), 0)).await?;

    let mut inbound = Incoming {
        job,
        session: &session,
        control_out: &mut control_out,
        events_out: events_out.clone(),
        workers: &mut workers,
        offer: &offer,
        byte_sink: None,
        file_ack: None,
        assembler: None,
        preview_acknowledged: false,
        meta_sent: false,
    };
    let outcome = tokio::select! {
        result = inbound.pump(&mut events, &mut progress) => result,
        _ = &mut stop => Ok(None),
    };
    if !matches!(outcome, Ok(Some(_))) {
        let cancel = session.app(&word(4, "receiverCancel"), 100);
        if write(&mut control_out, &cancel).await.is_ok() {
            let _ = timeout(Duration::from_secs(3), await_control_reply(&mut events)).await;
        }
    }
    outcome.map(|paths| match paths {
        Some(paths) => Outcome::Received(paths),
        None => Outcome::Cancelled,
    })
}

async fn await_control_reply(events: &mut mpsc::Receiver<Event>) {
    while let Some(next) = events.recv().await {
        if matches!(next, Event::Control(_) | Event::Broken("control", _)) {
            break;
        }
    }
}

async fn peer_hung_up(events: &mut mpsc::Receiver<Event>, session: &Session) {
    while let Some(Event::Control(frame)) = events.recv().await {
        let cancelled = session
            .open_message(&frame.payload)
            .is_ok_and(|body| refused(&body));
        if cancelled {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_shortfall_requires_total_plus_headroom() {
        let total = 1024 * 1024 * 1024u64;
        let required = total + (16 << 20);
        assert_eq!(space_shortfall(total, Some(required - 1)), Some((required, required - 1)));
        assert_eq!(space_shortfall(total, Some(required + 1)), None);
        assert_eq!(space_shortfall(total, None), None);
        assert_eq!(
            space_shortfall(u64::MAX, Some(0)),
            Some((u64::MAX, 0))
        );
    }
}

impl Incoming<'_> {
    async fn pump(
        &mut self,
        events: &mut mpsc::Receiver<Event>,
        progress: &mut impl FnMut(u64, u64),
    ) -> io::Result<Option<Vec<PathBuf>>> {
        loop {
            let first = match events.try_recv() {
                Ok(event) => event,
                Err(mpsc::error::TryRecvError::Empty) => {
                    match timeout(CONTROL_TIMEOUT, events.recv()).await {
                        Ok(Some(event)) => event,
                        Ok(None) => return Err(bad("event reader stopped")),
                        Err(_) => return Err(io::Error::new(io::ErrorKind::TimedOut, "peer silent")),
                    }
                }
                Err(mpsc::error::TryRecvError::Disconnected) => return Err(bad("event reader closed")),
            };
            if let Some(done) = self.consume(first, progress).await? {
                return Ok(done);
            }
            // Drain already queued DFile chunks before installing another timer.
            for _ in 0..128 {
                let Ok(queued) = events.try_recv() else {
                    break;
                };
                if let Some(done) = self.consume(queued, progress).await? {
                    return Ok(done);
                }
            }
        }
    }

    async fn consume(
        &mut self,
        event: Event,
        progress: &mut impl FnMut(u64, u64),
    ) -> io::Result<Option<Option<Vec<PathBuf>>>> {
        match event {
            Event::Control(frame) if frame.header.module == 9 => {
                let plain = self.session.open_message(&frame.payload)?;
                if refused(&plain) {
                    return Ok(Some(None));
                }
                self.dispatch_command(&plain).await?;
            }
            Event::Control(frame) => self.dispatch_channel(&frame).await?,
            Event::BytesReady(mut writer, mut header, key) => {
                let answer = object(json!({
                    "CODE": 1,
                    "API_VERSION": 2,
                    "MTU_SIZE": PREVIEW_MTU,
                    "DEVICE_ID": self.job.me.node_id(),
                    "PKG_NAME": PACKAGE,
                    "TRANS_CAPABILITY": 0,
                    "AUTH_STATE": "",
                }));
                header.flags |= 1;
                write(&mut writer, &self.session.inner(header, &answer)).await?;
                self.byte_sink = Some((writer, key));
            }
            Event::BytesPayload(message) => {
                let plain = self.session.open_message(&message)?;
                if refused(&plain) {
                    return Ok(Some(None));
                }
                let asks_preview = tlvs(&plain)?.iter().any(|(tag, _)| *tag == 8);
                if asks_preview && !self.preview_acknowledged {
                    self.preview_acknowledged = true;
                    let ack = self.session.message(&word(8, "previewOK"));
                    if let Some((writer, key)) = self.byte_sink.as_mut() {
                        write(writer, &bytes_frame(key, &ack)).await?;
                    }
                }
            }
            Event::FileChannel(writer) => self.file_ack = Some(writer),
            Event::FileFrame(frame) => {
                let assembler = self
                    .assembler
                    .as_mut()
                    .ok_or_else(|| bad("DFile frame arrived before channel key"))?;
                let before = assembler.received;
                let mut replies = Vec::new();
                let stored = assembler.handle(&frame, self.preview_acknowledged, self.job.folder, &mut replies)?;
                if assembler.received != before {
                    progress(assembler.received, self.offer.total);
                }
                if !replies.is_empty() {
                    if let Some(ack) = self.file_ack.as_mut() {
                        write(ack, &replies).await?;
                    }
                }
                if stored.is_some() {
                    return Ok(Some(stored));
                }
            }
            // Some peers close the preview channel once file frames begin.
            Event::Broken("bytes", _) if self.preview_acknowledged => {}
            Event::Broken(channel, err) => {
                return Err(io::Error::new(err.kind(), format!("{channel} channel failed: {err}")));
            }
        }
        Ok(None)
    }

    async fn reply_channel(&mut self, header: Header, plain: &[u8]) -> io::Result<()> {
        write(self.control_out, &self.session.channel(header, plain, 0)).await
    }

    async fn ensure_meta(&mut self) -> io::Result<()> {
        if !self.meta_sent {
            let header = Header {
                magic: META_INFO,
                ..Header::new(5, 0)
            };
            let body = object(meta(self.job.name, &self.job.me.node_id()));
            self.reply_channel(header, &body).await?;
            self.meta_sent = true;
        }
        Ok(())
    }

    async fn dispatch_command(&mut self, body: &[u8]) -> io::Result<()> {
        let phone = self.job.phone.to_string();
        let local = self.job.local;
        for (tag, value) in tlvs(body)? {
            let response = match tag {
                4 => {
                    let request = tlvs(value)?;
                    let target = field(&request, 4).unwrap_or_default();
                    if !target.is_empty() && target != phone.as_bytes() {
                        return Err(bad("peer requested transfer on a different network"));
                    }
                    let mut selection = Vec::new();
                    selection.extend_from_slice(&tlv(1, b""));
                    selection.extend_from_slice(&tlv(2, b""));
                    selection.extend_from_slice(&tlv(3, b"true"));
                    selection.extend_from_slice(&tlv(4, local.to_string().as_bytes()));
                    tlv(5, &selection)
                }
                10 => {
                    let address_fields = tlvs(value)?;
                    if field(&address_fields, 1) != Some(phone.as_bytes()) {
                        return Err(bad("peer changed its network address"));
                    }
                    logical(local)
                }
                _ => continue,
            };
            write(self.control_out, &self.session.app(&response, 0)).await?;
            if tag == 10 && self.offer.desktop_sender {
                self.ensure_meta().await?;
            }
        }
        Ok(())
    }

    async fn dispatch_channel(&mut self, frame: &Frame) -> io::Result<()> {
        let (header, plain) = self.session.open_inner(&frame.payload)?;
        let ack_header = Header { flags: 1, ..header };
        let (phone, local) = (self.job.phone, self.job.local);
        match (header.magic, header.module, header.flags) {
            (META_INFO, ..) => {
                parse_json(&plain)?;
                let ack = Header {
                    magic: META_ACK,
                    ..Header::new(5, header.sequence)
                };
                self.ensure_meta().await?;
                self.reply_channel(ack, META_ACK_TEXT).await
            }
            (META_ACK, ..) if plain == META_ACK_TEXT => Ok(()),
            (CHANNEL, 16, 0) => {
                let request = parse_json(&plain)?;
                let valid = request["CODE"] == 3 && request["P2P_IP"] == phone.to_string();
                if !valid || self.byte_sink.is_some() {
                    return Err(bad("invalid byte-channel request"));
                }
                let listener = listen(local).await?;
                let chosen_port = listener.local_addr()?.port();
                let sink = self.events_out.clone();
                let session = self.session.clone();
                self.workers.spawn(async move {
                    if let Err(err) = serve_byte_channel(listener, phone, session, &sink).await {
                        let _ = sink.send(Event::Broken("bytes", err)).await;
                    }
                });
                self.reply_channel(ack_header, &verify_lan(local, chosen_port)).await
            }
            (CHANNEL, 17, 0) => {
                let request = parse_json(&plain)?;
                let valid = request["CODE"] == 1538
                    && request["MY_IP"] == phone.to_string()
                    && request["BUS_NAME"] == "IShareReceiverFileSession"
                    && request["BUSINESS_TYPE"] == 3;
                if !valid || self.assembler.is_some() {
                    return Err(bad("invalid file-channel request"));
                }
                let key = channel_key(&request)?;
                self.assembler = Some(dfile::Receiver::new(key, self.offer.count, self.offer.total));
                let listener = listen(local).await?;
                let chosen_port = listener.local_addr()?.port();
                let sink = self.events_out.clone();
                self.workers.spawn(async move {
                    if let Err(err) = serve_file_channel(listener, phone, &sink).await {
                        let _ = sink.send(Event::Broken("file", err)).await;
                    }
                });
                let response = object(json!({
                    "MY_CHANNEL_ID": 1,
                    "P2P_PORT": chosen_port,
                    "MY_IP": local.to_string(),
                    "CODE": 1538,
                    "STREAM_TYPE": 255,
                    "PKG_NAME": PACKAGE,
                    "BUSINESS_TYPE": 3,
                    "API_VERSION": 0,
                    "TRANS_CAPABILITY": 0,
                    "UDP_CHANNEL_CAPABILITY": 0,
                }));
                self.reply_channel(ack_header, &response).await
            }
            _ => Err(bad("unexpected channel control message")),
        }
    }
}

async fn control_reader(mut reader: OwnedReadHalf, sink: mpsc::Sender<Event>) {
    loop {
        let outcome = read_frame(&mut reader, FOREVER).await;
        let disconnect = outcome.is_err();
        let event = outcome.map_or_else(|err| Event::Broken("control", err), Event::Control);
        if sink.send(event).await.is_err() || disconnect {
            return;
        }
    }
}

async fn accept_phone(listener: TcpListener, phone: Ipv4Addr) -> io::Result<TcpStream> {
    loop {
        let (stream, origin) = listener.accept().await?;
        if origin.ip() == IpAddr::V4(phone) {
            stream.set_nodelay(true)?;
            return Ok(stream);
        }
    }
}

async fn serve_byte_channel(
    listener: TcpListener,
    phone: Ipv4Addr,
    session: Session,
    sink: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let (mut reader, writer) = accept_phone(listener, phone).await?.into_split();
    let opening = read_frame(&mut reader, Duration::from_secs(4)).await?;
    let request = parse_json(&open12(&session.key, &opening.payload)?)?;
    let header = opening.header;
    let greeting_ok = header.magic == MAGIC
        && header.module == 6
        && matches!(header.flags, 0x90 | 0x94);
    if !greeting_ok || request["CODE"] != 1 || request["BUS_NAME"] != "IShareReceiverBytesSession" {
        return Err(bad("unsupported byte-channel greeting"));
    }
    let key = channel_key(&request)?;
    let mut queued = sink.send(Event::BytesReady(writer, header, key)).await;
    while queued.is_ok() {
        let payload = read_bytes(&mut reader, &key).await?;
        queued = sink.send(Event::BytesPayload(payload)).await;
    }
    Ok(())
}

async fn serve_file_channel(
    listener: TcpListener,
    phone: Ipv4Addr,
    sink: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let (reader, writer) = accept_phone(listener, phone).await?.into_split();
    let mut reader = BufReader::with_capacity(65_536, reader);
    let mut queued = sink.send(Event::FileChannel(writer)).await;
    while queued.is_ok() {
        let frame = dfile::read(&mut reader).await?;
        queued = sink.send(Event::FileFrame(frame)).await;
    }
    Ok(())
}