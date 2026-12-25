// SPDX-License-Identifier: GPL-3.0-only
//! 互传联盟文件载荷：单个 ZIP（存储模式，支持 Zip64）。
use flate2::read::DeflateDecoder;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

fn crc32(data: &[u8], mut crc: u32) -> u32 {
    crc = !crc;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

pub fn safe_name(raw: &str) -> Result<String, String> {
    let name = raw.replace('\\', "/");
    if name.is_empty() || name.starts_with('/') || name.contains('\0') {
        return Err("不安全的压缩包路径".into());
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
        return Err("不安全的压缩包路径".into());
    }
    let base = *parts.last().unwrap();
    if base.is_empty()
        || base.chars().any(|c| (c as u32) < 32 || c == ':' || c == '/')
        || base.as_bytes().len() > 240
    {
        return Err("不支持的文件名".into());
    }
    Ok(base.to_string())
}

fn dos_time_date() -> (u16, u16) {
    // 1980-01-01 00:00:00（协议不依赖时间）
    (0, 0x0021)
}

pub fn create_archive(files: &[PathBuf], dest: &Path) -> Result<u64, String> {
    if files.is_empty() || files.len() > 10_000 {
        return Err("选择要发送的文件".into());
    }
    let mut names = HashSet::new();
    let mut f = File::create(dest).map_err(|e| format!("创建临时压缩包失败: {e}"))?;
    let (time, date) = dos_time_date();
    struct Entry {
        name: String,
        crc: u32,
        size: u64,
        offset: u64,
        zip64: bool,
    }
    let mut entries = Vec::with_capacity(files.len());
    let mut total = 0u64;

    for path in files {
        let meta = std::fs::metadata(path).map_err(|e| format!("读取文件失败 {}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err("请将文件夹压缩为 ZIP 后发送".into());
        }
        let raw_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| "文件名不是 UTF-8".to_string())?;
        let name = safe_name(raw_name)?;
        if !names.insert(name.to_lowercase()) {
            return Err("请分开发送同名文件".into());
        }
        let name_bytes = name.as_bytes();
        let size = meta.len();
        let offset = f.stream_position().map_err(|e| e.to_string())?;
        let zip64 = size >= 0xFFFF_FFFF || offset >= 0xFFFF_FFFF;
        let version: u16 = if zip64 { 45 } else { 20 };
        let (csize32, usize32, extra) = if zip64 {
            let mut ex = Vec::with_capacity(20);
            ex.extend_from_slice(&0x0001u16.to_le_bytes());
            ex.extend_from_slice(&16u16.to_le_bytes());
            ex.extend_from_slice(&size.to_le_bytes());
            ex.extend_from_slice(&size.to_le_bytes());
            (0xFFFF_FFFFu32, 0xFFFF_FFFFu32, ex)
        } else {
            (size as u32, size as u32, Vec::new())
        };
        f.write_all(&0x0403_4b50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&version.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0x0800u16.to_le_bytes()).map_err(|e| e.to_string())?; // UTF-8
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // stored
        f.write_all(&time.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&date.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?; // crc patched later
        f.write_all(&csize32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&usize32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(name_bytes.len() as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(extra.len() as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(name_bytes).map_err(|e| e.to_string())?;
        f.write_all(&extra).map_err(|e| e.to_string())?;

        let header_pos = offset;
        let crc_pos = header_pos + 14;
        let mut src = File::open(path).map_err(|e| format!("打开文件失败 {}: {e}", path.display()))?;
        let mut buf = vec![0u8; 1024 * 1024];
        let mut crc = 0u32;
        let mut copied = 0u64;
        loop {
            let n = src.read(&mut buf).map_err(|e| format!("读取文件失败 {}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            crc = crc32(&buf[..n], crc);
            copied += n as u64;
            if copied > size {
                return Err("源文件在打包过程中发生变化".into());
            }
        }
        if copied != size {
            return Err("源文件在打包过程中发生变化".into());
        }
        total += size;
        let end = f.stream_position().map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(crc_pos)).map_err(|e| e.to_string())?;
        f.write_all(&crc.to_le_bytes()).map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(end)).map_err(|e| e.to_string())?;
        entries.push(Entry {
            name,
            crc,
            size,
            offset,
            zip64,
        });
    }

    let cd_offset = f.stream_position().map_err(|e| e.to_string())?;
    for e in &entries {
        let name_bytes = e.name.as_bytes();
        let need = e.zip64 || e.offset >= 0xFFFF_FFFF;
        let (csize, usize, offs, extra) = if need {
            let mut ex = Vec::with_capacity(28);
            ex.extend_from_slice(&0x0001u16.to_le_bytes());
            ex.extend_from_slice(&24u16.to_le_bytes());
            ex.extend_from_slice(&e.size.to_le_bytes());
            ex.extend_from_slice(&e.size.to_le_bytes());
            ex.extend_from_slice(&e.offset.to_le_bytes());
            (0xFFFF_FFFFu32, 0xFFFF_FFFFu32, 0xFFFF_FFFFu32, ex)
        } else {
            (e.size as u32, e.size as u32, e.offset as u32, Vec::new())
        };
        f.write_all(&0x0201_4b50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&45u16.to_le_bytes()).map_err(|e| e.to_string())?; // version made by
        f.write_all(&(if need { 45u16 } else { 20u16 }).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0x0800u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&time.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&date.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&e.crc.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&csize.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&usize.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(name_bytes.len() as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(extra.len() as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // comment
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // disk
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // internal attr
        f.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?; // external attr
        f.write_all(&offs.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(name_bytes).map_err(|e| e.to_string())?;
        f.write_all(&extra).map_err(|e| e.to_string())?;
    }
    let cd_end = f.stream_position().map_err(|e| e.to_string())?;
    let cd_size = cd_end - cd_offset;
    let count = entries.len() as u64;
    let needs64 = count >= 0xFFFF || cd_size >= 0xFFFF_FFFF || cd_offset >= 0xFFFF_FFFF;
    if needs64 {
        let z64_at = cd_end;
        f.write_all(&0x0606_4b50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&44u64.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&45u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&45u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&cd_size.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&cd_offset.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0x0706_4b50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&z64_at.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&1u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0x0605_4b50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(count.min(0xFFFF) as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(count.min(0xFFFF) as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(cd_size.min(0xFFFF_FFFF) as u32).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(cd_offset.min(0xFFFF_FFFF) as u32).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    } else {
        f.write_all(&0x0605_4b50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(count as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(count as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(cd_size as u32).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&(cd_offset as u32).to_le_bytes()).map_err(|e| e.to_string())?;
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(total)
}

struct CdEntry {
    name: String,
    crc: u32,
    csize: u64,
    usize: u64,
    method: u16,
    flags: u16,
    offset: u64,
}

fn u16le(b: &[u8], o: usize) -> Result<u16, String> {
    b.get(o..o + 2)
        .map(|x| u16::from_le_bytes([x[0], x[1]]))
        .ok_or_else(|| "压缩包目录损坏".to_string())
}
fn u32le(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
        .ok_or_else(|| "压缩包目录损坏".to_string())
}
fn u64le(b: &[u8], o: usize) -> Result<u64, String> {
    b.get(o..o + 8)
        .map(|x| u64::from_le_bytes(x.try_into().unwrap()))
        .ok_or_else(|| "压缩包目录损坏".to_string())
}

fn read_central(zip: &Path) -> Result<Vec<CdEntry>, String> {
    let mut f = File::open(zip).map_err(|e| format!("打开压缩包失败: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    if len < 22 {
        return Err("压缩包过小".into());
    }
    let tail_len = len.min(65_557) as usize;
    f.seek(SeekFrom::End(-(tail_len as i64))).map_err(|e| e.to_string())?;
    let mut tail = vec![0u8; tail_len];
    f.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let mut eocd = None;
    for i in (0..=tail_len.saturating_sub(22)).rev() {
        if tail[i..].starts_with(&0x0605_4b50u32.to_le_bytes()) {
            eocd = Some(i);
            break;
        }
    }
    let eocd = eocd.ok_or_else(|| "找不到 ZIP 结束记录".to_string())?;
    let mut count = u16le(&tail, eocd + 10)? as u64;
    let mut cd_size = u32le(&tail, eocd + 12)? as u64;
    let mut cd_offset = u32le(&tail, eocd + 16)? as u64;
    if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        let eocd_abs = len - tail_len as u64 + eocd as u64;
        if eocd_abs < 20 {
            return Err("Zip64 定位器缺失".into());
        }
        f.seek(SeekFrom::Start(eocd_abs - 20)).map_err(|e| e.to_string())?;
        let mut loc = [0u8; 20];
        f.read_exact(&mut loc).map_err(|e| e.to_string())?;
        if u32le(&loc, 0)? != 0x0706_4b50 {
            return Err("Zip64 定位器损坏".into());
        }
        let z64_off = u64le(&loc, 8)?;
        f.seek(SeekFrom::Start(z64_off)).map_err(|e| e.to_string())?;
        let mut rec = [0u8; 56];
        f.read_exact(&mut rec).map_err(|e| e.to_string())?;
        if u32le(&rec, 0)? != 0x0606_4b50 {
            return Err("Zip64 记录损坏".into());
        }
        count = u64le(&rec, 32)?;
        cd_size = u64le(&rec, 40)?;
        cd_offset = u64le(&rec, 48)?;
    }
    if count == 0 || count > 10_000 || cd_size > 64 * 1024 * 1024 {
        return Err("文件数量异常".into());
    }
    f.seek(SeekFrom::Start(cd_offset)).map_err(|e| e.to_string())?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd).map_err(|e| e.to_string())?;
    let mut pos = 0usize;
    let mut entries = Vec::new();
    while pos < cd.len() {
        if cd.len() - pos < 46 {
            return Err("中央目录损坏".into());
        }
        if u32le(&cd, pos)? != 0x0201_4b50 {
            return Err("中央目录签名错误".into());
        }
        let flags = u16le(&cd, pos + 8)?;
        let method = u16le(&cd, pos + 10)?;
        let crc = u32le(&cd, pos + 16)?;
        let mut csize = u32le(&cd, pos + 20)? as u64;
        let mut usize = u32le(&cd, pos + 24)? as u64;
        let name_len = u16le(&cd, pos + 28)? as usize;
        let extra_len = u16le(&cd, pos + 30)? as usize;
        let comment_len = u16le(&cd, pos + 32)? as usize;
        let mut offset = u32le(&cd, pos + 42)? as u64;
        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let extra_end = name_end + extra_len;
        if extra_end + comment_len > cd.len() {
            return Err("中央目录越界".into());
        }
        let raw_name = String::from_utf8_lossy(&cd[name_start..name_end]).to_string();
        if csize == 0xFFFF_FFFF || usize == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
            let mut ex = name_end;
            let mut found = false;
            while ex + 4 <= extra_end {
                let id = u16le(&cd, ex)?;
                let sz = u16le(&cd, ex + 2)? as usize;
                let data = ex + 4;
                if data + sz > extra_end {
                    break;
                }
                if id == 0x0001 {
                    let mut q = data;
                    if usize == 0xFFFF_FFFF && q + 8 <= data + sz {
                        usize = u64le(&cd, q)?;
                        q += 8;
                    }
                    if csize == 0xFFFF_FFFF && q + 8 <= data + sz {
                        csize = u64le(&cd, q)?;
                        q += 8;
                    }
                    if offset == 0xFFFF_FFFF && q + 8 <= data + sz {
                        offset = u64le(&cd, q)?;
                    }
                    found = true;
                    break;
                }
                ex = data + sz;
            }
            if !found {
                return Err("Zip64 扩展字段缺失".into());
            }
        }
        entries.push(CdEntry {
            name: raw_name,
            crc,
            csize,
            usize,
            method,
            flags,
            offset,
        });
        pos = extra_end + comment_len;
    }
    if entries.len() as u64 != count {
        return Err(format!("文件数量不匹配（声明 {count}，实际 {}）", entries.len()));
    }
    Ok(entries)
}

pub fn extract_archive<F: FnMut(u64, u64)>(
    zip_path: &Path,
    destination: &Path,
    expected_count: usize,
    expected_total: u64,
    mut progress: F,
) -> Result<Vec<(String, PathBuf, u64)>, String> {
    if expected_count == 0 || expected_count > 10_000 {
        return Err("文件数量无效".into());
    }
    std::fs::create_dir_all(destination).map_err(|_| "保存文件夹不可用".to_string())?;
    let entries = read_central(zip_path)?;
    let files: Vec<&CdEntry> = entries.iter().filter(|e| !e.name.ends_with('/')).collect();
    if files.len() != expected_count {
        return Err("文件数量不匹配".into());
    }
    let total: u64 = files.iter().map(|e| e.usize).sum();
    if total != expected_total {
        return Err("文件大小不匹配".into());
    }
    let mut saved: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut written_total = 0u64;
    let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut zip = File::open(zip_path).map_err(|e| format!("打开压缩包失败: {e}"))?;

    let result: Result<(), String> = (|| {
        for e in &entries {
            let is_dir = e.name.ends_with('/');
            let safe = safe_name(if is_dir { &e.name[..e.name.len().saturating_sub(1)] } else { &e.name })?;
            if is_dir {
                if e.usize != 0 {
                    return Err("不支持的目录载荷".into());
                }
                continue;
            }
            if e.flags & 1 != 0 {
                return Err("不支持加密压缩包".into());
            }
            if e.method != 0 && e.method != 8 {
                return Err("不支持的压缩方式".into());
            }
            if e.usize > expected_total - written_total {
                return Err("压缩包声明的文件大小异常".into());
            }
            zip.seek(SeekFrom::Start(e.offset)).map_err(|e| e.to_string())?;
            let mut lh = [0u8; 30];
            zip.read_exact(&mut lh).map_err(|e| e.to_string())?;
            if u32le(&lh, 0)? != 0x0403_4b50 {
                return Err("ZIP 本地文件头损坏".into());
            }
            let name_len = u16le(&lh, 26)? as u64;
            let extra_len = u16le(&lh, 28)? as u64;
            let data_at = e.offset + 30 + name_len + extra_len;
            zip.seek(SeekFrom::Start(data_at)).map_err(|e| e.to_string())?;

            let tmp = tempfile::NamedTempFile::new_in(destination).map_err(|e| format!("无法创建临时文件: {e}"))?;
            let tmp_path = tmp.path().to_path_buf();
            let mut out = tmp.reopen().map_err(|e| e.to_string())?;
            let mut remaining = e.csize;
            let mut len = 0u64;
            let mut crc = 0u32;
            let mut buf = vec![0u8; 1024 * 1024];
            let mut read_chunk = |out: &mut File, chunk: &[u8], len: &mut u64, crc: &mut u32| -> Result<(), String> {
                *len += chunk.len() as u64;
                written_total += chunk.len() as u64;
                if *len > e.usize || written_total > expected_total {
                    return Err("压缩包实际大小异常".into());
                }
                *crc = crc32(chunk, *crc);
                out.write_all(chunk).map_err(|e| e.to_string())?;
                if last_emit.elapsed() >= std::time::Duration::from_millis(100) || written_total == expected_total {
                    last_emit = std::time::Instant::now();
                    progress(written_total, expected_total);
                }
                Ok(())
            };
            if e.method == 0 {
                while remaining > 0 {
                    let want = remaining.min(buf.len() as u64) as usize;
                    zip.read_exact(&mut buf[..want]).map_err(|e| e.to_string())?;
                    read_chunk(&mut out, &buf[..want], &mut len, &mut crc)?;
                    remaining -= want as u64;
                }
            } else {
                let mut limited = (&mut zip).take(remaining);
                let mut dec = DeflateDecoder::new(&mut limited);
                loop {
                    let n = dec.read(&mut buf).map_err(|e| format!("解压失败: {e}"))?;
                    if n == 0 {
                        break;
                    }
                    read_chunk(&mut out, &buf[..n], &mut len, &mut crc)?;
                }
            }
            if len != e.usize {
                return Err("压缩包内文件不完整".into());
            }
            if crc != e.crc {
                return Err("压缩包 CRC 校验失败".into());
            }
            out.sync_all().map_err(|e| e.to_string())?;
            drop(out);

            let stem = Path::new(&safe)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&safe)
                .to_string();
            let suffix = Path::new(&safe)
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| format!(".{s}"))
                .unwrap_or_default();
            let mut final_path = None;
            for attempt in 0..10_000u32 {
                let name = if attempt == 0 {
                    safe.clone()
                } else {
                    format!("{stem} ({attempt}){suffix}")
                };
                let candidate = destination.join(&name);
                match std::fs::hard_link(&tmp_path, &candidate) {
                    Ok(()) => {
                        final_path = Some((candidate, name));
                        break;
                    }
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(_) => {
                        // 某些文件系统不支持硬链接，退回不覆盖 rename。
                        if !candidate.exists() {
                            if std::fs::rename(&tmp_path, &candidate).is_ok() {
                                final_path = Some((candidate, name));
                                break;
                            }
                        }
                    }
                }
            }
            let Some((path, name)) = final_path else {
                return Err("同名文件过多".into());
            };
            // 硬链接后临时文件仍需删除
            drop(tmp);
            saved.push((name, path, e.usize));
        }
        Ok(())
    })();

    if let Err(err) = result {
        for (_, p, _) in &saved {
            let _ = std::fs::remove_file(p);
        }
        return Err(err);
    }
    if saved.len() != expected_count {
        for (_, p, _) in &saved {
            let _ = std::fs::remove_file(p);
        }
        return Err("文件数量或大小不匹配".into());
    }
    progress(expected_total, expected_total);
    Ok(saved)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        std::fs::write(&src, b"hello niudrop").unwrap();
        let archive = dir.path().join("x.zip");
        let total = create_archive(&[src], &archive).unwrap();
        assert_eq!(total, 13);
        let out = dir.path().join("out");
        let files = extract_archive(&archive, &out, 1, total, |_, _| {}).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0].1).unwrap(), b"hello niudrop");
        assert_eq!(files[0].0, "a.txt");
    }
}