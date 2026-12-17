// SPDX-License-Identifier: GPL-2.0-only
//! Turning sender-controlled text into one safe file-name component.
use regex::Regex;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub const MAX_NAME_UNITS: usize = 255;
pub const MAX_NAME_ATTEMPTS: u32 = 10_000;

fn unsafe_char() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Separators, what Windows forbids (a colon selects an alternate data
    // stream), control characters, and bidi overrides: "gpj.<U+202E>exe"
    // shows as "exe.jpg".
    RE.get_or_init(|| {
        Regex::new(
            "[/\\\\\\x00<>:\"|?*]|[\u{202A}-\u{202E}\u{2066}-\u{2069}\u{200B}-\u{200F}\u{FEFF}]|[\\x01-\\x1f\\x7f-\\u{9f}]",
        )
        .unwrap()
    })
}

fn device_name() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Windows resolves these to devices whatever extension follows.
    RE.get_or_init(|| Regex::new(r"(?i)^(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])$").unwrap())
}

/// Whether text holds a character no stored name may have.
pub fn has_unsafe_char(text: &str) -> bool {
    unsafe_char().is_match(text)
}

/// Python's `os.path.splitext` on a bare name: the extension starts at the
/// last dot unless every character before it is a dot.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if name[..i].chars().any(|c| c != '.') => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// One non-hidden filesystem component from sender-controlled text.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let replaced = name.replace('\\', "/");
    let leaf = replaced.rsplit('/').next().unwrap_or("");
    let leaf: String = leaf.nfc().collect();
    let cleaned = unsafe_char().replace_all(&leaf, "");
    // Windows drops trailing dots and spaces itself, which would let two
    // different names land on one file.
    let cleaned = cleaned
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let (stem, ext) = split_ext(cleaned);
    let mut stem = stem.to_string();
    let first = stem.split('.').next().unwrap_or("");
    if device_name().is_match(first) {
        stem.insert(0, '_');
    }
    while utf16_len(&stem) + utf16_len(ext) > MAX_NAME_UNITS && !stem.is_empty() {
        stem.pop();
    }
    let out = format!("{stem}{ext}");
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

/// `name` with `-number` before its extension; 0 is the bare name.
pub fn numbered(name: &str, number: u32) -> String {
    if number == 0 {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    format!("{stem}-{number}{ext}")
}

/// Unicode case folding close enough for comparing stored names.
pub fn casefold(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// Longest sanitized incoming name. Room is left for collision suffixes and
/// temporary file suffixes added later.
const MAX_NAME_LEN: usize = 200;

/// Strict http(s) URL check used before handing a web link to the sender.
/// Whitespace and control characters are rejected, matching `SendRules`.
pub fn is_sendable_url(s: &str) -> bool {
    if s.is_empty() || s.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return false;
    }
    parse_sendable_url(s)
}

/// Reduces an incoming file name to a single safe Windows file name.
///
/// Removes path components (including `..` traversal), control and Unicode
/// formatting characters, invalid Windows filename characters, trailing dots
/// and spaces, and protects reserved device names. Falls back to `"file"`.
pub fn sanitize_incoming_name(raw: &str) -> String {
    sanitize_incoming_name_with_fallback(raw, "file")
}

/// The fallback must itself be a trusted leaf name.
pub fn sanitize_incoming_name_with_fallback(raw: &str, fallback: &str) -> String {
    // Keep only the final component, treating both separators as path breaks.
    let unified = raw.replace('\\', "/");
    let leaf = unified.rsplit('/').next().unwrap_or("");

    let mut cleaned = String::with_capacity(leaf.len());
    static FORMAT: OnceLock<Regex> = OnceLock::new();
    let format_chars = FORMAT.get_or_init(|| Regex::new(r"\p{Cf}").unwrap());
    for ch in leaf.nfc() {
        // Zero-width joiners are legitimate in emoji and Persian/Indic words.
        if ch == '\u{200C}' || ch == '\u{200D}' {
            cleaned.push(ch);
        } else if ch.is_control() || format_chars.is_match(ch.encode_utf8(&mut [0; 4])) {
            continue;
        } else if is_invalid_filename_char(ch) {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }

    let mut name = cleaned.trim().trim_end_matches(is_trailing_pad).to_string();
    if name.is_empty() {
        return fallback.to_owned();
    }

    if utf16_len(&name) > MAX_NAME_LEN - 1 {
        let extension = name_extension(&name);
        let extension = if utf16_len(&extension) > 50 {
            String::new()
        } else {
            extension
        };
        let mut keep = (MAX_NAME_LEN - 1).saturating_sub(utf16_len(&extension));
        let stem: String = name
            .chars()
            .take_while(|c| {
                if c.len_utf16() > keep {
                    return false;
                }
                keep -= c.len_utf16();
                true
            })
            .collect();
        let stem = stem.trim_end_matches(is_trailing_pad);
        name = format!("{stem}{extension}");
    }

    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    if is_reserved_device_name(stem) {
        name.insert(0, '_');
    }
    name
}

fn parse_sendable_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return false;
    }

    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let Some((host, port)) = split_host_port(host_port) else {
        return false;
    };
    if host.is_empty()
        || host.chars().any(|ch| {
            ch.is_whitespace()
                || ch.is_control()
                || matches!(
                    ch,
                    '<' | '>' | '"' | '{' | '}' | '|' | '\\' | '^' | '`' | '/' | '?' | '#'
                )
        })
    {
        return false;
    }
    if let Some(port) = port {
        if port.is_empty()
            || !port.bytes().all(|byte| byte.is_ascii_digit())
            || port.parse::<u16>().is_err()
        {
            return false;
        }
    }
    true
}

fn split_host_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        let tail = &rest[end + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?)
        };
        return Some((host, port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => Some((host, Some(port))),
        Some(_) => None,
        None => Some((authority, None)),
    }
}

fn is_invalid_filename_char(ch: char) -> bool {
    matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

fn is_trailing_pad(ch: char) -> bool {
    ch == ' ' || ch == '.'
}

fn name_extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            format!(".{extension}")
        }
        _ => String::new(),
    }
}

fn is_reserved_device_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || is_numbered_device(&upper, "COM")
        || is_numbered_device(&upper, "LPT")
}

fn is_numbered_device(stem: &str, prefix: &str) -> bool {
    let Some(rest) = stem.strip_prefix(prefix) else {
        return false;
    };
    let mut chars = rest.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(digit), None) if matches!(digit, '1'..='9' | '¹' | '²' | '³')
    )
}
