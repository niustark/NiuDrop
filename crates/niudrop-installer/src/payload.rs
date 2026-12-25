use std::io::Read;

use flate2::read::DeflateDecoder;

const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));
const MAGIC: &[u8; 8] = b"NIUPAY1\0";

pub struct PayloadEntry {
    pub name: String,
    pub data: Vec<u8>,
}

fn rd_u16(b: &[u8], pos: &mut usize) -> Result<u16, String> {
    if *pos + 2 > b.len() {
        return Err("payload truncated".into());
    }
    let v = u16::from_le_bytes([b[*pos], b[*pos + 1]]);
    *pos += 2;
    Ok(v)
}

fn rd_u32(b: &[u8], pos: &mut usize) -> Result<u32, String> {
    if *pos + 4 > b.len() {
        return Err("payload truncated".into());
    }
    let v = u32::from_le_bytes([b[*pos], b[*pos + 1], b[*pos + 2], b[*pos + 3]]);
    *pos += 4;
    Ok(v)
}

fn rd_u64(b: &[u8], pos: &mut usize) -> Result<u64, String> {
    if *pos + 8 > b.len() {
        return Err("payload truncated".into());
    }
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&b[*pos..*pos + 8]);
    *pos += 8;
    Ok(u64::from_le_bytes(raw))
}

pub fn entries() -> Result<Vec<PayloadEntry>, String> {
    let b = PAYLOAD;
    if b.len() < 12 || &b[..8] != MAGIC {
        return Err("payload header invalid".into());
    }
    let mut pos = 8;
    let count = rd_u32(b, &mut pos)? as usize;
    if count == 0 || count > 64 {
        return Err("payload entry count invalid".into());
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let name_len = rd_u16(b, &mut pos)? as usize;
        if name_len == 0 || name_len > 256 || pos + name_len > b.len() {
            return Err("payload name invalid".into());
        }
        let name = String::from_utf8(b[pos..pos + name_len].to_vec())
            .map_err(|_| "payload name is not UTF-8".to_string())?;
        pos += name_len;
        let raw_len = rd_u64(b, &mut pos)? as usize;
        let comp_len = rd_u64(b, &mut pos)? as usize;
        if pos + comp_len > b.len() {
            return Err("payload data truncated".into());
        }
        let mut decoder = DeflateDecoder::new(&b[pos..pos + comp_len]);
        let mut data = Vec::with_capacity(raw_len);
        decoder
            .read_to_end(&mut data)
            .map_err(|e| format!("decompress {name}: {e}"))?;
        if data.len() != raw_len {
            return Err(format!("decompress {name}: size mismatch"));
        }
        pos += comp_len;
        out.push(PayloadEntry { name, data });
    }
    Ok(out)
}