//! Small, allocation-light helpers for reading big JSONL files in pieces.
//!
//! Transcripts can be hundreds of megabytes, so adapters read only a head or
//! a tail of a file and pull single string fields out of it without parsing
//! whole lines, which may be cut off at the edge of the piece.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The first `max` bytes of a file, as text.
pub fn read_head(path: &Path, max: u64) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The last `max` bytes of a file, starting at a line boundary.
pub fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut buf).ok()?;
    let body = if start > 0 {
        match buf.iter().position(|&b| b == b'\n') {
            Some(i) => &buf[i + 1..],
            None => &[][..],
        }
    } else {
        &buf[..]
    };
    Some(String::from_utf8_lossy(body).into_owned())
}

/// Value of the first `"key": "..."` string field at or after `from`.
pub fn str_field_from(hay: &str, key: &str, from: usize) -> Option<(String, usize)> {
    let needle = format!("\"{key}\":");
    let mut at = from;
    while let Some(rel) = hay.get(at..)?.find(&needle) {
        let after = at + rel + needle.len();
        let rest = hay[after..].trim_start();
        let skipped = hay.len() - after - rest.len();
        if let Some(body) = rest.strip_prefix('"') {
            if let Some(v) = decode_string(body) {
                return Some((v, after + skipped));
            }
        }
        at = after;
    }
    None
}

/// Value of the first `"key": "..."` string field.
pub fn str_field(hay: &str, key: &str) -> Option<String> {
    str_field_from(hay, key, 0).map(|(v, _)| v)
}

/// Value of the last `"key": "..."` string field.
pub fn last_str_field(hay: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":");
    let mut end = hay.len();
    while let Some(i) = hay[..end].rfind(&needle) {
        if let Some((v, _)) = str_field_from(hay, key, i) {
            return Some(v);
        }
        end = i;
    }
    None
}

/// Decodes a JSON string body (the text after the opening quote).
/// A body cut off before its closing quote is decoded as far as it goes.
fn decode_string(body: &str) -> Option<String> {
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut escaped = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !escaped => escaped = true,
            b'"' if !escaped => {
                return serde_json::from_str::<String>(&format!("\"{}\"", &body[..i])).ok();
            }
            _ => escaped = false,
        }
        i += 1;
    }
    // Cut off: drop a trailing partial escape and decode the rest.
    let mut cut = body;
    while let Some(p) = cut.rfind('\\') {
        if cut.len() - p > 6 {
            break;
        }
        cut = &cut[..p];
    }
    serde_json::from_str::<String>(&format!("\"{cut}\"")).ok()
}

/// Milliseconds since the epoch for an ISO 8601 UTC time such as
/// `2026-12-01T10:00:05.123Z` (offsets other than `Z` are not used by the sources).
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, se) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let mut ms = 0;
    if b.get(19) == Some(&b'.') {
        let frac: String = s[20..].chars().take_while(|c| c.is_ascii_digit()).collect();
        let f3: String = frac.chars().chain("000".chars()).take(3).collect();
        ms = f3.parse::<i64>().ok()?;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + se * 1000 + ms)
}

/// `2026-12-01T10:00:05.123Z` for milliseconds since the epoch.
pub fn iso_from_ms(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

/// The latest `"timestamp":"<ISO>"` in a piece of a JSONL file.
pub fn last_timestamp(hay: &str) -> Option<i64> {
    last_str_field(hay, "timestamp").and_then(|t| parse_iso_ms(&t))
}

/// A short, single-line title from free text such as a first chat message.
pub fn title_from_text(text: &str) -> Option<String> {
    // Drop markup such as <command-name> or <pasted_content> tags.
    let mut plain = String::with_capacity(text.len().min(600));
    let mut depth = 0usize;
    for ch in text.chars().take(4000) {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => plain.push(ch),
            _ => {}
        }
    }
    let line = plain.lines().map(str::trim).find(|l| !l.is_empty())?;
    let words: Vec<&str> = line.split_whitespace().collect();
    let joined = words.join(" ");
    Some(truncate(&joined, 80))
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_fields() {
        let s = r#"{"type":"user","cwd":"D:\\dev\\x","n":1,"cwd":"other"}"#;
        assert_eq!(str_field(s, "cwd").as_deref(), Some("D:\\dev\\x"));
        assert_eq!(last_str_field(s, "cwd").as_deref(), Some("other"));
        assert_eq!(str_field(s, "missing"), None);
    }

    #[test]
    fn skips_non_string_values() {
        let s = r#"{"title":null,"x":{"title": "real"}}"#;
        assert_eq!(str_field(s, "title").as_deref(), Some("real"));
    }

    #[test]
    fn decodes_escapes_and_cut_strings() {
        assert_eq!(str_field(r#""t":"a\"b\u00e6""#, "t").as_deref(), Some("a\"bæ"));
        assert_eq!(str_field(r#""t":"half of a line\u00"#, "t").as_deref(), Some("half of a line"));
    }

    #[test]
    fn iso_times() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("2026-12-07T11:56:16.648Z"), Some(1_796_644_576_648));
        assert_eq!(parse_iso_ms("2000-02-29T12:00:00.5Z"), Some(951_825_600_500));
        assert_eq!(parse_iso_ms("nonsense"), None);
        for ms in [0, 951_825_600_500, 1_796_644_576_648] {
            assert_eq!(parse_iso_ms(&iso_from_ms(ms)), Some(ms));
        }
        assert_eq!(iso_from_ms(1_796_644_576_648), "2026-12-07T11:56:16.648Z");
    }

    #[test]
    fn titles() {
        assert_eq!(
            title_from_text("<command-name>/x</command-name>\n\n  Fix   the bug\nmore").as_deref(),
            Some("/x")
        );
        assert_eq!(title_from_text("  \n Fix   the bug \nmore").as_deref(), Some("Fix the bug"));
        assert_eq!(title_from_text("<a>  </a>"), None);
        assert_eq!(truncate("abcdef", 4), "abc…");
    }
}
