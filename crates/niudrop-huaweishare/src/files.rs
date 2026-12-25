// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop: local file staging rules written for NiuDrop on 2026-12-23.
//! Outgoing file validation and crash-safe staging of received files.

use crate::{
    dfile::{MAX_FILE, MAX_FILES},
    wire::bad,
};
use std::{
    collections::HashSet,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile, TempPath};

const NAME_LIMIT: usize = 255;

#[derive(Clone, Debug)]
pub struct Outgoing {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}

fn disambiguate(base: &str, ordinal: usize, max_bytes: usize) -> String {
    let split = base
        .rfind('.')
        .filter(|dot| *dot > 0 && base.len() - *dot <= 50)
        .unwrap_or(base.len());
    let (prefix, suffix) = base.split_at(split);
    let tag = if ordinal == 0 {
        String::new()
    } else {
        format!(" ({ordinal})")
    };
    let mut body = prefix;
    while body.len() + tag.len() + suffix.len() > max_bytes {
        match body.char_indices().next_back() {
            Some((index, _)) => body = &body[..index],
            None => break,
        }
    }
    format!("{body}{tag}{suffix}")
}

pub fn outgoing(paths: &[PathBuf]) -> io::Result<Vec<Outgoing>> {
    if paths.is_empty() || paths.len() > MAX_FILES {
        return Err(bad("batch size is outside the supported range"));
    }
    let mut taken: HashSet<String> = HashSet::new();
    let mut batch = Vec::with_capacity(paths.len());
    for source in paths {
        let meta = source.metadata()?;
        if !meta.is_file() {
            return Err(bad("only regular files can be sent"));
        }
        if meta.len() > MAX_FILE {
            return Err(bad("file exceeds the single-file transfer limit"));
        }
        let original = source.file_name().unwrap_or_default().to_string_lossy();
        let mut candidate = String::new();
        for ordinal in 0usize.. {
            let proposed = disambiguate(&original, ordinal, NAME_LIMIT);
            if taken.insert(proposed.to_ascii_lowercase()) {
                candidate = proposed;
                break;
            }
        }
        batch.push(Outgoing {
            path: source.clone(),
            name: candidate,
            size: meta.len(),
        });
    }
    Ok(batch)
}

fn strip_unsafe(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let bidi_or_control = |ch: char| {
        ch.is_control()
            || matches!(
                ch,
                '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            )
    };
    let mut cleaned = String::with_capacity(leaf.len());
    for ch in leaf.chars() {
        if bidi_or_control(ch) {
            continue;
        }
        if matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim_start().trim_end_matches(|c| c == '.' || c == ' ');
    trimmed.to_owned()
}

fn is_reserved_device(name: &str) -> bool {
    let head = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(head.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let prefixed_number = |prefix: &str| -> bool {
        head.strip_prefix(prefix).is_some_and(|rest| {
            rest.chars().count() == 1 && "0123456789¹²³".contains(rest)
        })
    };
    prefixed_number("COM") || prefixed_number("LPT")
}

/// Windows-safe leaf name without directories or traversal sequences.
fn safe_name(raw: &str) -> String {
    let cleaned = strip_unsafe(raw);
    if cleaned.is_empty() {
        return "file".to_owned();
    }
    if is_reserved_device(&cleaned) {
        return disambiguate(&format!("_{cleaned}"), 0, 240);
    }
    disambiguate(&cleaned, 0, 240)
}

pub struct Staged {
    advertised: String,
    directory: PathBuf,
    sink: Option<BufWriter<NamedTempFile>>,
    finished: Option<TempPath>,
}

impl Staged {
    pub fn new(name: &str, folder: &Path) -> Self {
        Self {
            advertised: name.to_owned(),
            directory: folder.to_owned(),
            sink: None,
            finished: None,
        }
    }

    pub fn is_named(&self, name: &str) -> bool {
        self.advertised == name
    }

    pub fn write(&mut self, data: &[u8], last: bool) -> io::Result<()> {
        if self.sink.is_none() {
            let mut factory = Builder::new();
            factory.prefix(".niudrop-").suffix(".part");
            let temp = factory.tempfile_in(&self.directory)?;
            // DFile chunks are about 1.4 KB; a 1 MiB buffer avoids one syscall per chunk.
            self.sink = Some(BufWriter::with_capacity(1 << 20, temp));
        }
        if let Some(writer) = self.sink.as_mut() {
            writer.write_all(data)?;
        }
        if last {
            if let Some(mut writer) = self.sink.take() {
                writer.flush()?;
                let file = writer.into_inner().map_err(|err| err.into_error())?;
                self.finished = Some(file.into_temp_path());
            }
        }
        Ok(())
    }

    pub fn publish(files: Vec<Self>, folder: &Path) -> io::Result<Vec<PathBuf>> {
        let mut published = Vec::with_capacity(files.len());
        for mut item in files {
            match item.finalize(folder) {
                Ok(path) => published.push(path),
                Err(err) => {
                    for previous in published {
                        let _ = std::fs::remove_file(previous);
                    }
                    return Err(err);
                }
            }
        }
        Ok(published)
    }

    fn finalize(&mut self, folder: &Path) -> io::Result<PathBuf> {
        if self.finished.is_none() {
            self.write(&[], true)?;
        }
        let temp = self
            .finished
            .take()
            .ok_or_else(|| bad("staged file has not been closed"))?;
        // Mark of the Web, matching what a browser download would set.
        let mut stream_name = temp.as_os_str().to_owned();
        stream_name.push(":Zone.Identifier");
        let _ = std::fs::write(stream_name, "[ZoneTransfer]\r\nZoneId=3\r\n");
        let base = safe_name(&self.advertised);
        let mut candidate = temp;
        for attempt in 0..10_000usize {
            let destination = folder.join(disambiguate(&base, attempt, 250));
            match candidate.persist_noclobber(&destination) {
                Ok(()) => return Ok(destination),
                Err(err) if destination.exists() => candidate = err.path,
                Err(err) => return Err(err.error),
            }
        }
        Err(bad("too many name collisions in destination"))
    }
}

pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0u64;
    let null = std::ptr::null_mut();
    // SAFETY: `wide` is NUL-terminated and `available` is a valid out pointer.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, null, null) };
    (ok != 0).then_some(available)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_hostile_leaf_names() {
        let cases = [
            ("../../a.txt", "a.txt"),
            ("C:\\x\\照片:1?.jpg", "照片_1_.jpg"),
            ("con.txt", "_con.txt"),
            ("COM1", "_COM1"),
            ("a\u{202e}gpj.exe. .", "agpj.exe"),
            ("..", "file"),
        ];
        for (input, expected) in cases {
            assert_eq!(safe_name(input), expected, "input {input:?}");
        }
        assert!(safe_name(&"中".repeat(200)).len() <= 240);
    }

    #[test]
    fn publishing_is_atomic_and_never_clobbers() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old").unwrap();
        let mut first = Staged::new("a.txt", dir.path());
        first.write(b"n", false).unwrap();
        first.write(b"ew", true).unwrap();
        let second = Staged::new("b", dir.path());
        let saved = Staged::publish(vec![first, second], dir.path()).unwrap();
        assert_eq!(
            saved,
            [dir.path().join("a (1).txt"), dir.path().join("b")]
        );
        assert_eq!(std::fs::read(&saved[0]).unwrap(), b"new");
        let mut abandoned = Staged::new("c", dir.path());
        abandoned.write(b"x", false).unwrap();
        drop(abandoned);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn outgoing_names_are_unique_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        let inputs = [dir.path().join("A.txt"), nested.join("a.TXT")];
        for path in &inputs {
            std::fs::write(path, "1").unwrap();
        }
        let names: Vec<String> = outgoing(&inputs)
            .unwrap()
            .into_iter()
            .map(|item| item.name)
            .collect();
        assert_eq!(names, ["A.txt", "a (1).TXT"]);
        assert!(outgoing(&[nested]).is_err());
    }
}