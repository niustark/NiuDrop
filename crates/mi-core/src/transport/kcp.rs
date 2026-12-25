//! Safe Rust wrapper around the vendored KCP C implementation.

use crate::Result;
use anyhow::Context as _;
use std::{
    ffi::{c_char, c_int, c_long, c_void},
    ptr::NonNull,
};

unsafe extern "C" {
    fn ikcp_create(conv: u32, user: *mut c_void) -> *mut c_void;
    fn ikcp_release(kcp: *mut c_void);
    fn ikcp_setoutput(
        kcp: *mut c_void,
        callback: unsafe extern "C" fn(*const c_char, c_int, *mut c_void, *mut c_void) -> c_int,
    );
    fn ikcp_send(kcp: *mut c_void, data: *const c_char, len: c_int) -> c_int;
    fn ikcp_input(kcp: *mut c_void, data: *const c_char, len: c_long) -> c_int;
    fn ikcp_update(kcp: *mut c_void, current: u32);
    fn ikcp_check(kcp: *const c_void, current: u32) -> u32;
    fn ikcp_flush(kcp: *mut c_void);
    fn ikcp_peeksize(kcp: *const c_void) -> c_int;
    fn ikcp_waitsnd(kcp: *const c_void) -> c_int;
    fn ikcp_recv(kcp: *mut c_void, buffer: *mut c_char, len: c_int) -> c_int;
    fn ikcp_wndsize(kcp: *mut c_void, snd: c_int, rcv: c_int) -> c_int;
    fn ikcp_nodelay(
        kcp: *mut c_void,
        nodelay: c_int,
        interval: c_int,
        resend: c_int,
        nc: c_int,
    ) -> c_int;
}

#[derive(Default)]
struct OutputQueue(Vec<Vec<u8>>);

pub(crate) struct Kcp {
    handle: NonNull<c_void>,
    // Raw heap allocation passed as `user` to `ikcp_create` so moving `Kcp` never
    // retags or invalidates the pointer held by C. Reclaimed in `Drop` after `ikcp_release`.
    output: NonNull<OutputQueue>,
}

// SAFETY: A Kcp instance belongs to one async actor (`&mut self` for all mutations).
// C never retains a thread-local pointer or accesses `output` concurrently.
unsafe impl Send for Kcp {}

unsafe extern "C" fn emit(
    data: *const c_char,
    len: c_int,
    _: *mut c_void,
    user: *mut c_void,
) -> c_int {
    if data.is_null() || user.is_null() || len <= 0 {
        return 0;
    }
    // SAFETY: `Kcp` owns `user` for the lifetime of the C handle and only calls into
    // libkcp synchronously through `&mut self`, so no alias to `OutputQueue` exists.
    unsafe {
        let queue = &mut *user.cast::<OutputQueue>();
        queue
            .0
            .push(std::slice::from_raw_parts(data.cast::<u8>(), len as usize).to_vec());
    }
    0
}

const KCP_CONV: u32 = 0x1234_5678;
const KCP_HEADER_LEN: usize = 24;
const KCP_MAX_SEGMENT_LEN: usize = 1500;
const KCP_MAX_SEGMENTS_PER_DATAGRAM: usize = 64;
const KCP_MAX_DATAGRAM_LEN: usize = 65_535;

/// Validates EVERY KCP segment inside a UDP datagram in safe Rust before passing bytes into
/// the vendored `ikcp.c` parser, preventing partial-prefix state mutation and malformed/spray
/// packets (e.g. 1 valid header + 31 bogus segments) from reaching C.
pub(crate) fn is_valid_kcp_datagram(packet: &[u8]) -> bool {
    if packet.len() < KCP_HEADER_LEN || packet.len() > KCP_MAX_DATAGRAM_LEN {
        return false;
    }
    let mut offset = 0usize;
    let mut segments = 0usize;
    while offset < packet.len() {
        segments += 1;
        if segments > KCP_MAX_SEGMENTS_PER_DATAGRAM {
            return false;
        }
        let Some(header_end) = offset.checked_add(KCP_HEADER_LEN) else {
            return false;
        };
        if header_end > packet.len() {
            return false;
        }
        let header = &packet[offset..header_end];
        let conv = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let cmd = header[4];
        let seg_len = u32::from_le_bytes([header[20], header[21], header[22], header[23]]) as usize;
        if conv != KCP_CONV || !matches!(cmd, 81..=84) || seg_len > KCP_MAX_SEGMENT_LEN {
            return false;
        }
        if cmd != 81 && seg_len != 0 {
            return false;
        }
        let Some(next_offset) = header_end.checked_add(seg_len) else {
            return false;
        };
        if next_offset > packet.len() || next_offset <= offset {
            return false;
        }
        offset = next_offset;
    }
    offset == packet.len()
}

impl Kcp {
    pub fn new() -> Result<Self> {
        let output = NonNull::from(Box::leak(Box::<OutputQueue>::default()));
        // SAFETY: `output` points to a leaked valid `OutputQueue` owned by this `Kcp` instance.
        let Some(handle) = NonNull::new(unsafe { ikcp_create(KCP_CONV, output.as_ptr().cast()) })
        else {
            // SAFETY: `output` was allocated via `Box::leak` above and C never took ownership.
            unsafe { drop(Box::from_raw(output.as_ptr())) };
            anyhow::bail!("KCP allocation failed");
        };
        // SAFETY: `handle` is a live `ikcpcb` pointer returned by `ikcp_create`.
        unsafe {
            ikcp_setoutput(handle.as_ptr(), emit);
            ikcp_wndsize(handle.as_ptr(), 4096, 4096);
            ikcp_nodelay(handle.as_ptr(), 1, 10, 2, 1);
        }
        Ok(Self { handle, output })
    }

    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        let len = c_int::try_from(data.len()).context("KCP payload exceeds c_int::MAX")?;
        // SAFETY: `handle` is live and `data` is readable for `len` bytes.
        let result = unsafe { ikcp_send(self.handle.as_ptr(), data.as_ptr().cast(), len) };
        anyhow::ensure!(result >= 0, "KCP send failed: {result}");
        Ok(())
    }

    pub fn input(&mut self, packet: &[u8]) -> Result<()> {
        anyhow::ensure!(
            is_valid_kcp_datagram(packet),
            "KCP rejected malformed datagram (len={})",
            packet.len()
        );
        let len = c_long::try_from(packet.len()).context("KCP datagram exceeds c_long::MAX")?;
        // SAFETY: `handle` is live and `packet` is readable for `len` bytes.
        let result = unsafe { ikcp_input(self.handle.as_ptr(), packet.as_ptr().cast(), len) };
        anyhow::ensure!(result >= 0, "KCP rejected datagram: {result}");
        Ok(())
    }

    pub fn update(&mut self, current: u32) {
        // SAFETY: `handle` is live and exclusively borrowed via `&mut self`.
        unsafe { ikcp_update(self.handle.as_ptr(), current) }
    }
    pub fn check(&self, current: u32) -> u32 {
        // SAFETY: `handle` is live and `ikcp_check` only reads internal timers.
        unsafe { ikcp_check(self.handle.as_ptr(), current) }
    }
    pub fn flush(&mut self) {
        // SAFETY: `handle` is live and exclusively borrowed via `&mut self`.
        unsafe { ikcp_flush(self.handle.as_ptr()) }
    }
    pub fn wait_snd(&self) -> usize {
        // SAFETY: `handle` is live and `ikcp_waitsnd` only reads queue length.
        unsafe { ikcp_waitsnd(self.handle.as_ptr()) }.max(0) as usize
    }
    pub fn output(&mut self) -> Vec<Vec<u8>> {
        // SAFETY: `&mut self` guarantees no C callback is concurrently executing.
        unsafe { std::mem::take(&mut (*self.output.as_ptr()).0) }
    }
    pub fn receive(&mut self) -> Result<Option<Vec<u8>>> {
        // SAFETY: `handle` is live and exclusively borrowed via `&mut self`.
        let length = unsafe { ikcp_peeksize(self.handle.as_ptr()) };
        if length < 0 {
            return Ok(None);
        }
        let mut buffer = vec![0; length as usize];
        // SAFETY: `buffer` has capacity and length `length` writable bytes.
        let count = unsafe { ikcp_recv(self.handle.as_ptr(), buffer.as_mut_ptr().cast(), length) };
        anyhow::ensure!(count >= 0, "KCP receive failed: {count}");
        buffer.truncate(count as usize);
        Ok(Some(buffer))
    }
}

impl Drop for Kcp {
    fn drop(&mut self) {
        // SAFETY: release the C handle first so `emit` can never observe a freed `output`.
        unsafe {
            ikcp_release(self.handle.as_ptr());
            drop(Box::from_raw(self.output.as_ptr()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{KCP_CONV, KCP_HEADER_LEN, KCP_MAX_SEGMENT_LEN, Kcp, is_valid_kcp_datagram};

    fn make_segment(conv: u32, cmd: u8, payload: &[u8], advertised_len: u32) -> Vec<u8> {
        let mut seg = Vec::with_capacity(KCP_HEADER_LEN + payload.len());
        seg.extend_from_slice(&conv.to_le_bytes());
        seg.push(cmd);
        seg.push(0); // frg
        seg.extend_from_slice(&128u16.to_le_bytes()); // wnd
        seg.extend_from_slice(&0u32.to_le_bytes()); // ts
        seg.extend_from_slice(&0u32.to_le_bytes()); // sn
        seg.extend_from_slice(&0u32.to_le_bytes()); // una
        seg.extend_from_slice(&advertised_len.to_le_bytes()); // len
        seg.extend_from_slice(payload);
        seg
    }

    #[test]
    fn kcp_roundtrips_payload_across_move() {
        let tx = Kcp::new().unwrap();
        let mut rx = Kcp::new().unwrap();
        let mut moved_tx = tx;
        moved_tx.send(b"hello-kcp").unwrap();
        moved_tx.update(10);
        moved_tx.flush();
        let packets = moved_tx.output();
        assert!(!packets.is_empty());
        for pkt in packets {
            rx.input(&pkt).unwrap();
        }
        rx.update(20);
        assert_eq!(
            rx.receive().unwrap().as_deref(),
            Some(b"hello-kcp".as_slice())
        );
    }

    #[test]
    fn validates_all_segments_in_multi_segment_datagram() {
        let mut rx = Kcp::new().unwrap();

        // 32 valid zero-length ACK segments pass validation and `ikcp_input`.
        let mut valid_32 = Vec::with_capacity(32 * KCP_HEADER_LEN);
        for _ in 0..32 {
            valid_32.extend_from_slice(&make_segment(KCP_CONV, 82, &[], 0));
        }
        assert!(is_valid_kcp_datagram(&valid_32));
        assert!(rx.input(&valid_32).is_ok());

        // 1 valid PUSH segment + 31 invalid segments (~768B attack) rejected before `ikcp_input`.
        let mut spray = make_segment(KCP_CONV, 81, b"ok", 2);
        for _ in 0..31 {
            spray.extend_from_slice(&make_segment(0xdead_beef, 99, &[], 0));
        }
        assert!(!is_valid_kcp_datagram(&spray));
        assert!(rx.input(&spray).is_err());
        assert_eq!(rx.receive().unwrap(), None);

        // 1 valid + 1 bad conv rejected.
        let mut bad_conv = make_segment(KCP_CONV, 82, &[], 0);
        bad_conv.extend_from_slice(&make_segment(KCP_CONV ^ 1, 82, &[], 0));
        assert!(!is_valid_kcp_datagram(&bad_conv));
        assert!(rx.input(&bad_conv).is_err());

        // 1 valid + 1 bad cmd (80 and 85) rejected.
        for bad_cmd in [80u8, 85u8] {
            let mut pkt = make_segment(KCP_CONV, 82, &[], 0);
            pkt.extend_from_slice(&make_segment(KCP_CONV, bad_cmd, &[], 0));
            assert!(!is_valid_kcp_datagram(&pkt));
            assert!(rx.input(&pkt).is_err());
        }

        // 1 valid + 1 truncated segment rejected.
        let mut truncated = make_segment(KCP_CONV, 82, &[], 0);
        truncated.extend_from_slice(&make_segment(KCP_CONV, 81, &[1, 2, 3, 4, 5], 10));
        assert!(!is_valid_kcp_datagram(&truncated));
        assert!(rx.input(&truncated).is_err());

        // 1 valid + 1 oversized segment (> 1500 bytes) rejected even when bytes are present.
        let mut oversized = make_segment(KCP_CONV, 82, &[], 0);
        let big = vec![0x42u8; KCP_MAX_SEGMENT_LEN + 1];
        oversized.extend_from_slice(&make_segment(KCP_CONV, 81, &big, big.len() as u32));
        assert!(!is_valid_kcp_datagram(&oversized));
        assert!(rx.input(&oversized).is_err());

        // Segment of exact cap (1500 bytes) is accepted.
        let exact = make_segment(
            KCP_CONV,
            81,
            &vec![0x11u8; KCP_MAX_SEGMENT_LEN],
            KCP_MAX_SEGMENT_LEN as u32,
        );
        assert!(is_valid_kcp_datagram(&exact));

        // Trailing garbage bytes after a valid segment are rejected.
        let mut trailing = make_segment(KCP_CONV, 82, &[], 0);
        trailing.push(0);
        assert!(!is_valid_kcp_datagram(&trailing));
        assert!(rx.input(&trailing).is_err());

        // Control commands (ACK=82, WASK=83, WINS=84) must have zero payload length.
        for ctrl_cmd in 82u8..=84 {
            let bad_ctrl = make_segment(KCP_CONV, ctrl_cmd, &[1], 1);
            assert!(!is_valid_kcp_datagram(&bad_ctrl));
            assert!(rx.input(&bad_ctrl).is_err());
        }

        // More than 64 segments in one datagram are rejected.
        let mut too_many = Vec::with_capacity(65 * KCP_HEADER_LEN);
        for _ in 0..65 {
            too_many.extend_from_slice(&make_segment(KCP_CONV, 82, &[], 0));
        }
        assert!(!is_valid_kcp_datagram(&too_many));
        assert!(rx.input(&too_many).is_err());
    }
}
