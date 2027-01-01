// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// DFile framing and chunk protection rules reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) transfer scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! DFile over TCP: encrypted control messages and chunked file payloads.

use crate::{
    files::{Outgoing, Staged},
    wire::{self, bad, open_dfile, seal_dfile, Key},
};
use aes_gcm::{
    Aes128Gcm, Nonce,
    aead::{AeadInPlace, KeyInit},
};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, BufWriter},
    net::TcpStream,
    sync::mpsc,
    time::timeout,
};

pub const CHUNK: usize = 1422;
pub const MAX_FILES: usize = u16::MAX as usize;
pub const MAX_FILE: u64 = (CHUNK as u64) << 32;
const IO_TIMEOUT: Duration = Duration::from_secs(60);
const FRAME_HEAD: usize = 8;
const MAX_FRAME_PAYLOAD: usize = 14_720;

const T_HEADERS: u8 = 1;
const T_REQUEST: u8 = 2;
const T_REQUEST_RETRY: u8 = 3;
const T_DATA: u8 = 4;
const T_ACK: u8 = 5;
const T_DONE: u8 = 6;
const T_DONE_ACK: u8 = 7;
const T_SETTINGS: u8 = 8;
const T_RESET: u8 = 9;
const T_HEARTBEAT: u8 = 11;

fn gcm_aad() -> [u8; 64] {
    [b'A'; 64]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub flags: u8,
    pub session: u16,
    pub transaction: u16,
    pub payload: Vec<u8>,
}

impl Frame {
    fn new(kind: u8, transaction: u16, payload: Vec<u8>) -> Self {
        Self {
            kind,
            flags: 0,
            session: 0,
            transaction,
            payload,
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(FRAME_HEAD + self.payload.len());
        bytes.push(self.kind);
        bytes.push(self.flags);
        bytes.extend_from_slice(&self.session.to_be_bytes());
        bytes.extend_from_slice(&self.transaction.to_be_bytes());
        bytes.extend_from_slice(&(self.payload.len() as u16).to_be_bytes());
        bytes.extend_from_slice(&self.payload);
        bytes
    }

    fn seal_payload(mut self, key: &Key) -> Vec<u8> {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        let micros = EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64;
        let mut clear = Vec::with_capacity(8 + FRAME_HEAD + self.payload.len());
        clear.extend_from_slice(&micros.to_be_bytes());
        clear.extend_from_slice(&self.encode());
        self.payload = seal_dfile(key, &clear);
        self.encode()
    }

    fn open_payload(&self, key: &Key) -> io::Result<Vec<u8>> {
        let clear = open_dfile(key, &self.payload)?;
        if clear.len() < 16 {
            return Err(bad("encrypted DFile control frame too short"));
        }
        let body = clear[16..].to_vec();
        let expected = Self {
            payload: body.clone(),
            ..self.clone()
        };
        if clear[8..16] != expected.encode()[..8] {
            return Err(bad("DFile control header does not match ciphertext"));
        }
        Ok(body)
    }
}

pub async fn read<R: AsyncRead + Unpin>(stream: &mut R) -> io::Result<Frame> {
    let mut header = [0u8; FRAME_HEAD];
    stream.read_exact(&mut header).await?;
    let kind = header[0];
    let length = usize::from(u16::from_be_bytes([header[6], header[7]]));
    if !(1..=14).contains(&kind) || length > MAX_FRAME_PAYLOAD {
        return Err(bad("DFile frame has invalid kind or length"));
    }
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload).await?;
    Ok(Frame {
        kind,
        flags: header[1],
        session: u16::from_be_bytes([header[2], header[3]]),
        transaction: u16::from_be_bytes([header[4], header[5]]),
        payload,
    })
}

fn settings_frame() -> Vec<u8> {
    let mut body = Vec::with_capacity(104);
    body.extend_from_slice(&1472u16.to_be_bytes());
    body.extend_from_slice(&2u16.to_be_bytes());
    for word in [1u32, 0, 0, 1472, 0x0100] {
        body.extend_from_slice(&word.to_be_bytes());
    }
    body.resize(91, 0);
    body.push(1);
    body.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    Frame::new(T_SETTINGS, 0, body).encode()
}

fn validate_settings(frame: &Frame) -> io::Result<()> {
    let p = frame.payload.as_slice();
    let valid = frame.kind == T_SETTINGS
        && p.len() >= 100
        && p[2..4] == [0, 2]
        && (p[22] & 1) != 0
        && p[91] == 1
        && (p[99] & 1) != 0;
    if valid {
        Ok(())
    } else {
        Err(bad("DFile peer proposed unsupported settings"))
    }
}

fn decode_ids(payload: &[u8], count: usize) -> io::Result<Vec<u16>> {
    if payload.is_empty() || payload.len() % 2 != 0 {
        return Err(bad("DFile id list has invalid length"));
    }
    let mut list = Vec::with_capacity(payload.len() / 2);
    let mut seen = HashSet::new();
    for pair in payload.as_chunks::<2>().0 {
        let id = u16::from_be_bytes([pair[0], pair[1]]);
        if id == 0 || usize::from(id) > count || !seen.insert(id) {
            return Err(bad("DFile id list is out of range or repeated"));
        }
        list.push(id);
    }
    Ok(list)
}

fn encode_ids(ids: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(ids.len() * 2);
    for id in ids {
        bytes.extend_from_slice(&id.to_be_bytes());
    }
    bytes
}

fn chunk_flags(first: bool, last: bool) -> u8 {
    if last {
        3
    } else if first {
        0
    } else {
        1
    }
}

fn encrypt_chunk(
    cipher: &Aes128Gcm,
    file_id: u16,
    sequence: u32,
    transaction: u16,
    flags: u8,
    data: &[u8],
) -> Vec<u8> {
    let mut clear = Vec::with_capacity(8 + data.len());
    clear.extend_from_slice(&file_id.to_be_bytes());
    clear.extend_from_slice(&sequence.to_be_bytes());
    clear.extend_from_slice(&transaction.to_be_bytes());
    clear.extend_from_slice(data);
    let nonce = wire::random::<12>();
    cipher
        .encrypt_in_place(Nonce::from_slice(&nonce), &gcm_aad(), &mut clear)
        .expect("AES-GCM encryption cannot fail in memory");
    let mut payload = Vec::with_capacity(6 + clear.len() + 12);
    payload.extend_from_slice(&file_id.to_be_bytes());
    payload.extend_from_slice(&sequence.to_be_bytes());
    payload.extend_from_slice(&clear);
    payload.extend_from_slice(&nonce);
    let mut frame = Frame::new(T_DATA, transaction, payload);
    frame.flags = flags;
    frame.encode()
}

fn decrypt_chunk(cipher: &Aes128Gcm, frame: &Frame, sequence: u32) -> io::Result<Vec<u8>> {
    let body = frame
        .payload
        .get(6..)
        .ok_or_else(|| bad("DFile data frame lacks file id and sequence"))?;
    if body.len() < 12 + 8 + 16 {
        return Err(bad("DFile data frame too short"));
    }
    let (sealed, nonce) = body.split_at(body.len() - 12);
    let mut clear = sealed.to_vec();
    cipher
        .decrypt_in_place(Nonce::from_slice(nonce), &gcm_aad(), &mut clear)
        .map_err(|_| bad("DFile chunk authentication failed"))?;
    let data = clear.split_off(8);
    let prefix = &frame.payload[..6];
    let expected_id = &prefix[..2];
    let expected_seq = &prefix[2..6];
    let header_ok = &clear[..2] == expected_id
        && &clear[2..6] == expected_seq
        && clear[6..8] == frame.transaction.to_be_bytes()
        && expected_seq == sequence.to_be_bytes();
    if !header_ok {
        return Err(bad("DFile chunk header does not match its payload"));
    }
    Ok(data)
}

// ---- sender ----

pub struct Sender {
    sink: BufWriter<tokio::net::tcp::OwnedWriteHalf>,
    incoming: mpsc::Receiver<io::Result<Frame>>,
    key: Key,
    cipher: Aes128Gcm,
}

impl Sender {
    pub async fn open(stream: TcpStream, key: Key) -> io::Result<Self> {
        stream.set_nodelay(true)?;
        let (read_half, mut writer) = stream.into_split();
        let mut reader = BufReader::with_capacity(65_536, read_half);
        let settings = settings_frame();
        wire::write(&mut writer, &settings).await?;
        writer.flush().await?;
        let reply = timeout(Duration::from_secs(4), read(&mut reader))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        validate_settings(&reply)?;

        let (tx, incoming) = mpsc::channel(1024);
        tokio::spawn(async move {
            loop {
                let next = read(&mut reader).await;
                let fatal = next.is_err();
                if let Ok(frame) = &next {
                    if matches!(frame.kind, T_ACK | T_HEARTBEAT) {
                        continue;
                    }
                }
                if tx.send(next).await.is_err() || fatal {
                    return;
                }
            }
        });
        let cipher = Aes128Gcm::new_from_slice(&key[..16]).expect("AES-128 key");
        Ok(Self {
            sink: BufWriter::with_capacity(65_536, writer),
            incoming,
            key,
            cipher,
        })
    }

    async fn write_frame(&mut self, bytes: &[u8]) -> io::Result<()> {
        match timeout(IO_TIMEOUT, self.sink.write_all(bytes)).await {
            Ok(result) => result,
            Err(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    async fn flush(&mut self) -> io::Result<()> {
        match timeout(IO_TIMEOUT, self.sink.flush()).await {
            Ok(result) => result,
            Err(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    async fn next_control(&mut self) -> io::Result<(u8, Vec<u8>)> {
        let frame = match timeout(IO_TIMEOUT, self.incoming.recv()).await {
            Ok(Some(item)) => item?,
            Ok(None) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Err(_) => return Err(io::ErrorKind::TimedOut.into()),
        };
        if frame.session != 0 || frame.transaction != 1 || frame.flags != 0 {
            return Err(bad("DFile control frame has unexpected transaction fields"));
        }
        if !matches!(frame.kind, T_REQUEST | T_REQUEST_RETRY | T_DONE | T_RESET) {
            return Err(bad("DFile control frame has unexpected type"));
        }
        if frame.kind == T_RESET {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        let payload = if frame.kind == T_REQUEST && frame.payload.is_empty() {
            Vec::new()
        } else {
            frame.open_payload(&self.key)?
        };
        Ok((frame.kind, payload))
    }

    pub async fn send(
        &mut self,
        files: &[Outgoing],
        mut progress: impl FnMut(u64),
    ) -> io::Result<()> {
        for block in header_blocks(files) {
            let sealed = Frame::new(T_HEADERS, 1, block).seal_payload(&self.key);
            self.write_frame(&sealed).await?;
        }
        self.flush().await?;

        let mut started: HashSet<u16> = HashSet::new();
        let mut completed: HashSet<u16> = HashSet::new();
        let mut sent_bytes = 0u64;
        while completed.len() < files.len() {
            let (kind, payload) = self.next_control().await?;
            if kind == T_REQUEST && payload.is_empty() {
                continue;
            }
            for id in decode_ids(&payload, files.len())? {
                if kind == T_DONE {
                    if !started.contains(&id) {
                        return Err(bad("peer completed a file before requesting it"));
                    }
                    completed.insert(id);
                } else if started.insert(id) {
                    let selected = &files[usize::from(id) - 1];
                    self.send_file(id, selected, &mut sent_bytes, &mut progress)
                        .await?;
                }
            }
        }
        let finish = Frame::new(T_DONE_ACK, 1, Vec::new()).seal_payload(&self.key);
        self.write_frame(&finish).await?;
        self.flush().await
    }

    async fn send_file(
        &mut self,
        id: u16,
        file: &Outgoing,
        sent_bytes: &mut u64,
        progress: &mut impl FnMut(u64),
    ) -> io::Result<()> {
        let handle = tokio::fs::File::open(&file.path).await?;
        let mut input = BufReader::with_capacity(1 << 20, handle);
        let mut scratch = vec![0u8; CHUNK];
        let mut remaining = file.size;
        let mut sequence = 0u32;
        while remaining > 0 {
            let take = remaining.min(CHUNK as u64) as usize;
            input.read_exact(&mut scratch[..take]).await?;
            remaining -= take as u64;
            let flags = chunk_flags(sequence == 0, remaining == 0);
            let packet = encrypt_chunk(&self.cipher, id, sequence, 1, flags, &scratch[..take]);
            self.write_frame(&packet).await?;
            *sent_bytes += take as u64;
            progress(*sent_bytes);
            sequence = sequence.wrapping_add(1);
        }
        if input.read(&mut [0u8; 1]).await? != 0 {
            return Err(bad("source file grew during transmission"));
        }
        self.flush().await
    }
}

fn header_blocks(files: &[Outgoing]) -> Vec<Vec<u8>> {
    let mut blocks: Vec<Vec<u8>> = vec![(files.len() as u16).to_be_bytes().to_vec()];
    for (index, file) in files.iter().enumerate() {
        let mut record = Vec::with_capacity(12 + file.name.len());
        record.extend_from_slice(&(index as u16 + 1).to_be_bytes());
        record.extend_from_slice(&file.size.to_be_bytes());
        record.extend_from_slice(&(file.name.len() as u16).to_be_bytes());
        record.extend_from_slice(file.name.as_bytes());
        let current = blocks.last_mut().unwrap();
        if current.len() > 2 && current.len() + record.len() > 1400 {
            blocks.push((files.len() as u16).to_be_bytes().to_vec());
        }
        blocks.last_mut().unwrap().extend_from_slice(&record);
    }
    blocks
}

// ---- receiver ----

struct PartialFile {
    target: Staged,
    expected_size: u64,
    written: u64,
    next_sequence: u32,
}

/// Receives a DFile batch one frame at a time.
pub struct Receiver {
    key: Key,
    cipher: Aes128Gcm,
    expected_count: usize,
    expected_total: u64,
    settings_ok: bool,
    transaction: Option<u16>,
    partials: HashMap<u16, PartialFile>,
    unfinished: usize,
    pub received: u64,
    ready: Option<Vec<PathBuf>>,
}

impl Receiver {
    pub fn new(key: Key, count: usize, total: u64) -> Self {
        Self {
            cipher: Aes128Gcm::new_from_slice(&key[..16]).expect("AES-128 key"),
            key,
            expected_count: count,
            expected_total: total,
            settings_ok: false,
            transaction: None,
            partials: HashMap::new(),
            unfinished: 0,
            received: 0,
            ready: None,
        }
    }

    pub fn handle(
        &mut self,
        frame: &Frame,
        preview_done: bool,
        folder: &Path,
        outgoing: &mut Vec<u8>,
    ) -> io::Result<Option<Vec<PathBuf>>> {
        let same_txn = self.transaction == Some(frame.transaction) && frame.session == 0;
        match frame.kind {
            T_HEARTBEAT => return Ok(None),
            T_SETTINGS if !self.settings_ok => {
                validate_settings(frame)?;
                self.settings_ok = true;
                outgoing.extend_from_slice(&settings_frame());
                return Ok(None);
            }
            T_HEADERS if self.settings_ok && preview_done && self.ready.is_none() => {
                let first_block = self.transaction.is_none() && frame.session == 0;
                if !(same_txn || first_block) || frame.flags != 0 {
                    return Err(bad("DFile header block outside current transaction"));
                }
                self.transaction = Some(frame.transaction);
                let clear = frame.open_payload(&self.key)?;
                let requested = self.ingest_headers(&clear, folder)?;
                let reply = Frame::new(T_REQUEST, frame.transaction, encode_ids(&requested))
                    .seal_payload(&self.key);
                outgoing.extend_from_slice(&reply);
            }
            T_DATA if same_txn && self.ready.is_none() => self.ingest_data(frame)?,
            T_DONE_ACK if same_txn && frame.flags == 0 && self.ready.is_some() => {
                if !frame.open_payload(&self.key)?.is_empty() {
                    return Err(bad("DFile completion acknowledgement had a body"));
                }
                return Ok(self.ready.take());
            }
            T_RESET => return Err(io::ErrorKind::ConnectionReset.into()),
            _ => return Err(bad(format!("unexpected DFile frame type {}", frame.kind))),
        }

        if self.partials.len() == self.expected_count && self.unfinished == 0 {
            let mut ordered: Vec<(u16, PartialFile)> = std::mem::take(&mut self.partials)
                .into_iter()
                .collect();
            ordered.sort_by_key(|(id, _)| *id);
            let finished_ids: Vec<u16> = ordered.iter().map(|(id, _)| *id).collect();
            let staged: Vec<Staged> = ordered.into_iter().map(|(_, part)| part.target).collect();
            self.ready = Some(Staged::publish(staged, folder)?);
            for group in finished_ids.chunks(7000) {
                let done = Frame::new(T_DONE, frame.transaction, encode_ids(group))
                    .seal_payload(&self.key);
                outgoing.extend_from_slice(&done);
            }
        }
        Ok(None)
    }

    fn ingest_headers(&mut self, mut data: &[u8], folder: &Path) -> io::Result<Vec<u16>> {
        if data.len() < 2 {
            return Err(bad("DFile header block truncated before count"));
        }
        let count = usize::from(u16::from_be_bytes([data[0], data[1]]));
        data = &data[2..];
        if count != self.expected_count {
            return Err(bad("DFile header count differs from offer"));
        }
        let mut requested = Vec::new();
        while !data.is_empty() {
            if data.len() < 12 {
                return Err(bad("DFile file record truncated"));
            }
            let id = u16::from_be_bytes([data[0], data[1]]);
            let mut size_bytes = [0u8; 8];
            size_bytes.copy_from_slice(&data[2..10]);
            let size = u64::from_be_bytes(size_bytes);
            let name_len = usize::from(u16::from_be_bytes([data[10], data[11]]));
            data = &data[12..];
            if data.len() < name_len {
                return Err(bad("DFile file name truncated"));
            }
            let name = std::str::from_utf8(&data[..name_len])
                .map_err(|_| bad("DFile file name is not UTF-8"))?;
            data = &data[name_len..];
            let id_ok = id >= 1 && usize::from(id) <= self.expected_count;
            if !id_ok || size > MAX_FILE || requested.contains(&id) {
                return Err(bad("DFile file record has invalid id, size, or duplicate"));
            }
            requested.push(id);
            if let Some(existing) = self.partials.get(&id) {
                if existing.expected_size != size || !existing.target.is_named(name) {
                    return Err(bad("DFile re-declared a file differently"));
                }
                continue;
            }
            self.unfinished += usize::from(size > 0);
            self.partials.insert(
                id,
                PartialFile {
                    target: Staged::new(name, folder),
                    expected_size: size,
                    written: 0,
                    next_sequence: 0,
                },
            );
        }
        if requested.is_empty() {
            return Err(bad("DFile header block named no files"));
        }
        let mut declared_total: Option<u64> = Some(0);
        for part in self.partials.values() {
            declared_total = declared_total.and_then(|sum| sum.checked_add(part.expected_size));
        }
        let all_known = self.partials.len() == self.expected_count;
        let total_ok = match declared_total {
            Some(total) => total <= self.expected_total && (!all_known || total == self.expected_total),
            None => false,
        };
        if !total_ok {
            return Err(bad("DFile declared sizes disagree with offer total"));
        }
        Ok(requested)
    }

    fn ingest_data(&mut self, frame: &Frame) -> io::Result<()> {
        if frame.payload.len() < 2 {
            return Err(bad("DFile data frame lacks file id"));
        }
        let id = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
        let part = self
            .partials
            .get_mut(&id)
            .filter(|p| p.written < p.expected_size)
            .ok_or_else(|| bad("DFile data for unknown or finished file"))?;
        let plain = decrypt_chunk(&self.cipher, frame, part.next_sequence)?;
        let len = plain.len() as u64;
        let is_last = part.written + len == part.expected_size;
        if len == 0
            || len > part.expected_size - part.written
            || frame.flags != chunk_flags(part.next_sequence == 0, is_last)
        {
            return Err(bad("DFile chunk size or flags conflict with file record"));
        }
        part.target.write(&plain, is_last)?;
        part.written += len;
        part.next_sequence = part.next_sequence.wrapping_add(1);
        self.received += len;
        self.unfinished -= usize::from(is_last);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = [9; 32];

    #[test]
    fn control_and_chunk_aad_bind_headers() {
        let original = Frame::new(T_REQUEST, 1, vec![0, 1]);
        let sealed = original.clone().seal_payload(&KEY);
        let mut received = Frame {
            payload: sealed[8..].to_vec(),
            ..original
        };
        assert_eq!(received.open_payload(&KEY).unwrap(), [0, 1]);
        received.transaction = 2;
        assert!(received.open_payload(&KEY).is_err());

        let packed = encrypt_chunk(
            &Aes128Gcm::new_from_slice(&KEY[..16]).unwrap(),
            3,
            16384,
            1,
            1,
            b"data",
        );
        let frame = Frame::new(T_DATA, 1, packed[8..].to_vec());
        let cipher = Aes128Gcm::new_from_slice(&KEY[..16]).unwrap();
        assert_eq!(decrypt_chunk(&cipher, &frame, 16384).unwrap(), b"data");
        assert!(decrypt_chunk(&cipher, &frame, 16385).is_err());
        let mut wrong_txn = frame.clone();
        wrong_txn.transaction = 2;
        assert!(decrypt_chunk(&cipher, &wrong_txn, 16384).is_err());
    }

    #[test]
    fn header_blocks_are_split_and_checked() {
        let out = |name: &str, size| Outgoing {
            path: PathBuf::new(),
            name: name.to_owned(),
            size,
        };
        let batch: Vec<Outgoing> = (0..40)
            .map(|index| out(&format!("{index}{}", "x".repeat(60)), 1))
            .collect();
        let blocks = header_blocks(&batch);
        assert!(blocks.len() > 1 && blocks.iter().all(|block| block.len() <= 1400));

        let temp = tempfile::tempdir().unwrap();
        let mut receiver = Receiver::new(KEY, 40, 40);
        for block in &blocks {
            receiver.ingest_headers(block, temp.path()).unwrap();
        }
        assert_eq!(receiver.partials.len(), 40);
        assert!(Receiver::new(KEY, 40, 39)
            .ingest_headers(&blocks[0], temp.path())
            .is_ok());
        let single = &header_blocks(&[out("a", 5)])[0];
        assert!(Receiver::new(KEY, 1, 4).ingest_headers(single, temp.path()).is_err());
        assert!(Receiver::new(KEY, 2, 5).ingest_headers(single, temp.path()).is_err());
        assert!(Receiver::new(KEY, 1, 5)
            .ingest_headers(&single[..9], temp.path())
            .is_err());
        assert!(decode_ids(&[0, 1, 0, 1], 2).is_err());
        assert!(decode_ids(&[0, 3], 2).is_err());
    }
}