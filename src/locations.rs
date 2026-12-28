//! Repeated path prefixes in search results. The header defines one local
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
            && crate::evidence::extra_failure(payload).is_none()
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
