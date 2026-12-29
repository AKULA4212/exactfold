//! Repeated paths in search results and file listings. The header defines a
//! rule: a bare N: inherits the previous path. Every line, including an
//! unterminated last one, keeps its original number, columns and payload.
//! A literal bare number anywhere in the input disables this candidate.

use crate::text;

const MAX_GROUP: usize = 16;
const MAX_DISTANCE: usize = 4096;

// Input validation admits SGR but not cursor motion. Match only whole SGR
// sequences, including truecolor codes that themselves contain colons.
fn plain_start(mut s: &str) -> &str {
    while let Some(tail) = s.strip_prefix("\x1b[") {
        let n = tail
            .as_bytes()
            .iter()
            .take_while(|&&c| c.is_ascii_digit() || matches!(c, b';' | b':'))
            .count();
        let Some(rest) = tail[n..].strip_prefix('m') else {
            break;
        };
        s = rest;
    }
    s
}

fn after_number(row: &str) -> Option<&str> {
    let line = plain_start(row);
    let next = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if next.len() == line.len() {
        return None;
    }
    plain_start(next).strip_prefix(':')
}

// A terminal may ignore leading indentation or paint consecutive digits
// separately. Reject such a source row as well as an exact bare match so
// the abbreviated rows are unambiguous in both raw text and a terminal.
fn ambiguous(row: &str) -> bool {
    let mut line = row;
    loop {
        let trimmed = plain_start(line.trim_start_matches([' ', '\t']));
        if trimmed.len() == line.len() {
            break;
        }
        line = trimmed;
    }
    let mut seen = false;
    loop {
        let next = line.trim_start_matches(|c: char| c.is_ascii_digit());
        if next.len() == line.len() {
            return seen && next.starts_with(':');
        }
        seen = true;
        line = plain_start(next);
    }
}

// A timestamp like "gateway.log 2026-03-16T10:42:12" is not a hit
// at line 42. A file named "path/AT10" should still be eligible.
fn iso_hour(name: &str) -> bool {
    name.as_bytes().last_chunk::<13>().is_some_and(|tail| {
        tail.iter().zip(b"0000-00-00T00").all(|(&c, &pattern)| {
            if pattern == b'0' {
                c.is_ascii_digit()
            } else {
                c.eq_ignore_ascii_case(&pattern)
            }
        })
    })
}

// Return the exact byte prefix through the colon and the searched text
// after the line number and optional column. Never split a color transition.
fn location(row: &str) -> Option<(&str, &str)> {
    let candidate = plain_start(row);
    // A patch may itself contain search output. A leading diff sign
    // belongs to the individual edit and must never be inherited.
    if candidate.starts_with(['+', '-']) {
        return None;
    }
    let name = candidate.strip_prefix("HEAD:").unwrap_or(candidate);
    let offset = match name.as_bytes() {
        [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\' | b'/', ..] => 2,
        _ => 0,
    };
    let end = offset + name[offset..].find([':', '\x1b'])?;
    let filename = &name[..end];
    if !(3..=4096).contains(&filename.len())
        || filename.trim() != filename
        || !filename.contains(['.', '/', '\\'])
        || filename.ends_with(['/', '\\'])
        || filename.contains(['\t', '\r'])
        || !filename.chars().any(char::is_alphabetic)
        || iso_hour(filename)
        || filename
            .rsplit_once(' ')
            .is_some_and(|(_, tail)| tail.len() <= 2 && tail.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let rest = plain_start(&name[end..]).strip_prefix(':')?;
    let hit = after_number(rest)?;
    let prefix = &row[..row.len() - rest.len()];
    // For colored paths require a reset at the start of the number. That
    // way omitting a redundant path can never change how a hit is painted.
    if prefix.contains('\x1b') && !(rest.starts_with("\x1b[0m") || rest.starts_with("\x1b[m")) {
        return None;
    }
    Some((prefix, after_number(hit).unwrap_or(hit)))
}

pub fn fold(source: &str) -> Option<String> {
    if source.len() < 160 || !source.contains(':') || !source.contains('\n') {
        return None;
    }
    let mut last = None;
    let (mut group, mut anchor) = (0, 0);
    let mut start = 0;
    let mut at = 0;
    let mut result = String::new();
    for row in source.split_inclusive('\n') {
        if ambiguous(row) {
            return None;
        }
        let current = location(row);
        if let Some((prefix, payload)) = current
            && last == Some(prefix)
            && group < MAX_GROUP
            && at - anchor < MAX_DISTANCE
            && !text::protect(row)
            // Launcher messages such as "npm ERR!" match at column one.
            && !crate::evidence::launcher_failure(payload)
        {
            result.push_str(&source[start..at]);
            start = at + prefix.len();
            group += 1;
        } else {
            anchor = at;
            group = 1;
        }
        last = current.map(|(prefix, _)| prefix);
        at += row.len();
    }
    if start == 0 {
        return None;
    }
    result.push_str(&source[start..]);
    Some(result)
}

/// A list of paths can share one directory without repeating it on
/// every line. The marker is deliberately different from a real ./ or ~/.
/// Leave every directory change and every possible diagnostic explicit.
fn directories(s: &str) -> Option<String> {
    if !s.contains('/') || s.contains(['=', '\t', '\x1b', '\\', ';', '"', '|', '<', '>', '`']) {
        return None;
    }
    let mut out = String::new();
    let mut last = "";
    let (mut anchor, mut depth) = (0, 0);
    let (mut count, mut nested, mut files) = (0, 0, 0);
    let (mut start, mut at) = (0, 0);
    for row in s.split_inclusive('\n') {
        let path = row
            .strip_suffix("\r\n")
            .or_else(|| row.strip_suffix('\n'))
            .unwrap_or(row);
        if path.is_empty()
            || path != path.trim()
            || path.len() > MAX_DISTANCE
            || path.starts_with(['+', '-', '#', '*'])
            || path.ends_with('/')
            || path.split('/').next()?.contains(char::is_whitespace)
            || path.contains("//")
            || path.contains('\r')
        {
            return None;
        }
        let (dir, name) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
        count += 1;
        nested += usize::from(!dir.is_empty());
        files += usize::from(name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        }));
        if dir.len() > 2
            && dir == last
            && depth < MAX_GROUP
            && at - anchor < MAX_DISTANCE
            && !text::protect(row)
        {
            out.push_str(&s[start..at]);
            out.push_str("=/");
            start = at + dir.len();
            depth += 1;
        } else {
            anchor = at;
            depth = 1;
        }
        last = dir;
        at += row.len();
    }
    if start == 0 || count < 8 || nested * 2 < count || files < 3 {
        return None;
    }
    out.push_str(&s[start..]);
    Some(out)
}

/// A whole hit can recur at unrelated addresses. The legend maps a
/// two-byte marker to its JSON-quoted text, never to its address. No such
/// marker occurs in the source, so replacements can be read in any order.
fn hits(s: &str, body: &str) -> Option<String> {
    use std::{collections::HashMap, fmt::Write as _};
    if s.contains('\x1b') {
        return None;
    }
    let mut available = [true; 26];
    for (i, _) in s.match_indices('@') {
        if let Some(&v @ b'A'..=b'Z') = s.as_bytes().get(i + 1) {
            available[(v - b'A') as usize] = false;
        }
    }
    let mut names = (b'A'..=b'Z')
        .zip(available)
        .filter_map(|(name, free)| free.then_some(name as char));
    struct Entry {
        count: usize,
        first: usize,
        key: Option<char>,
    }
    let mut groups = HashMap::<&str, Entry>::new();
    let mut rows = Vec::new();
    let mut at = 0;
    let folded = body.len() < s.len();
    for row in body.split_inclusive('\n') {
        // fold() declines literal bare rows, so each shortened hit has
        // already passed both diagnostic checks. Only the full anchors
        // require another path check. Preserve all address bytes.
        let (payload, anchor) = if folded && let Some(hit) = after_number(row) {
            (after_number(hit).unwrap_or(hit), false)
        } else {
            let (prefix, payload) = location(row)?;
            if prefix
                .split(['/', '\\'])
                .next()?
                .contains(char::is_whitespace)
            {
                return None;
            }
            (payload, true)
        };
        at += row.len();
        let value = payload
            .strip_suffix("\r\n")
            .or_else(|| payload.strip_suffix('\n'))
            .unwrap_or(payload);
        if !(12..=256).contains(&value.len())
            || value.contains('\r')
            || (anchor && (text::protect(row) || crate::evidence::launcher_failure(payload)))
        {
            continue;
        }
        let pos = at - payload.len();
        groups
            .entry(value)
            .or_insert(Entry {
                count: 0,
                first: pos,
                key: None,
            })
            .count += 1;
        rows.push((pos, value));
    }
    let mut ranked = Vec::new();
    for (&value, entry) in &groups {
        if entry.count < 2 {
            continue;
        }
        // Estimate the benefit of replacing :text LF by :@A LF. The
        // renderer always measures the complete legend and actual text.
        let gross = crate::count(&format!(":{value}\n")).saturating_sub(3) * entry.count;
        if gross <= 5 {
            continue;
        }
        let quoted = crate::quote(value);
        let cost = crate::count(&format!("@A = {quoted}\n"));
        if gross > cost {
            ranked.push((std::cmp::Reverse(gross - cost), entry.first, value, quoted));
        }
    }
    ranked.sort_unstable_by_key(|r| (r.0, r.1));
    let mut out = String::new();
    for (_, _, value, quoted) in ranked.into_iter().take(16) {
        let Some(name) = names.next() else {
            break;
        };
        groups.get_mut(value)?.key = Some(name);
        writeln!(out, "@{name} = {quoted}").unwrap();
    }
    if out.is_empty() {
        return None;
    }
    out.push_str("--\n");
    let mut start = 0;
    for (pos, value) in rows {
        if let Some(name) = groups[value].key {
            out.push_str(&body[start..pos]);
            out.push('@');
            out.push(name);
            start = pos + value.len();
        }
    }
    out.push_str(&body[start..]);
    Some(out)
}

/// Add alternatives only to complete, non-JSON input. Keep the current
/// location layout eligible even when no dictionary beats its cost.
pub(crate) fn alternative(s: &str, compact: Option<&str>) -> Option<(&'static str, String)> {
    if !(300..=512 * 1024).contains(&s.len())
        || !s.contains('\n')
        || s.trim_start().starts_with(['[', '{'])
    {
        return None;
    }
    if s.contains(':') {
        // Reject unrelated code before scanning for available labels.
        if compact.is_none() {
            location(s.split_once('\n')?.0)?;
        }
        Some(("hits", hits(s, compact.unwrap_or(s))?))
    } else {
        Some(("directories", directories(s)?))
    }
}

#[test]
fn decline_mixed_source_and_literal_marker_collisions() {
    let files = (0..32)
        .map(|i| format!("example/nested/directory/record-{i}.rs\n"))
        .collect::<String>();
    for literal in [
        "=/literal.rs",
        "part of a sentence",
        "INFO reading /var/tmp/record.log",
        "fn read() {",
        "https://example.invalid/x",
        "  indented",
        "-src/file.rs",
    ] {
        assert!(
            directories(&format!("{files}{literal}\n")).is_none(),
            "{literal}"
        );
    }
    let text = "common phrase from the ordinary corpus of reported results";
    let block = (0..32)
        .map(|i| format!("src/example.rs:{i}:{text}\n"))
        .collect::<String>();
    let reserved = ('A'..='Z').map(|c| format!("@{c}")).collect::<String>();
    for row in [
        format!("src/test.rs:52:{reserved}"),
        "12:original bare row".into(),
        "INFO /var/app.log:12:a log line".into(),
        "src/test.rs:54:\x1b[32mgreen\x1b[m".into(),
    ] {
        let s = format!("{block}{row}\n");
        assert!(alternative(&s, fold(&s).as_deref()).is_none());
    }
}
