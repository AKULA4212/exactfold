//! Shared slicing for immutable CLI snapshots and stateless project reads.
use crate::input::color_boundary;
use anyhow::{Context, Result, bail, ensure};
use std::fmt::Write as _;

const BAD: &str = "Use 1-based FIRST:LAST within the text.";
const MAX_RANGES: usize = 64;

fn number(word: &str) -> Result<usize> {
    ensure!(
        !word.starts_with('0') && word.bytes().all(|c| c.is_ascii_digit()),
        BAD
    );
    word.parse().context(BAD)
}

pub fn endpoints(range: &str) -> Result<(usize, usize)> {
    let (a, b) = range.split_once(':').context(BAD)?;
    let (first, last) = (number(a)?, number(b)?);
    ensure!(first <= last, BAD);
    Ok((first, last))
}

/// A single line number abbreviates N:N. Scalar ranges still require A:B.
pub fn interval(range: &str) -> Result<(usize, usize)> {
    if range.contains(':') {
        return endpoints(range);
    }
    let n = number(range)?;
    Ok((n, n))
}

/// Zero-based half-open indices in memory, one-based inclusive labels on screen.
pub(crate) fn span(out: &mut String, start: usize, end: usize) {
    write!(out, "L{}", start + 1).unwrap();
    if end > start + 1 {
        write!(out, ":{end}").unwrap();
    }
}

/// The spans must be sorted, disjoint and nonempty. Only the last line of
/// a source can lack an LF, and it can occur only in the last span.
pub(crate) fn append(out: &mut String, rows: &[&str], spans: &[(usize, usize)]) {
    for &(start, end) in spans {
        out.push('[');
        span(out, start, end);
        out.push_str("]\n");
        for row in &rows[start..end] {
            out.push_str(row);
        }
    }
}

pub(crate) fn spans(mask: &[bool], context: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::<(usize, usize)>::new();
    for (i, &hit) in mask.iter().enumerate() {
        if !hit {
            continue;
        }
        let start = i.saturating_sub(context);
        let end = (i + 1).saturating_add(context).min(mask.len());
        if let Some((_, prev)) = out.last_mut()
            && start <= *prev
        {
            *prev = end;
        } else {
            out.push((start, end));
        }
    }
    out
}

/// For one or two consecutive lines the existing preview notation is
/// cheaper than a standalone range label. Keep larger blocks untouched.
/// A payload can itself look like a label. Range lengths are authoritative.
pub(crate) fn compact(out: &mut String, lines: &[&str], blocks: &[(usize, usize)]) {
    for &(a, b) in blocks {
        if b - a <= 2 {
            for (k, row) in lines[a..b].iter().enumerate() {
                write!(out, "{}|{row}", a + k + 1).unwrap();
            }
        } else {
            append(out, lines, &[(a, b)]);
        }
    }
}

/// Validate the entire selection before rendering it. Coalesce touching
/// intervals so that no two labels ever describe the same input line.
pub fn selected(s: &str, spec: &str, mut header: String) -> Result<String> {
    ensure!(
        spec.len() <= 4096 && spec.bytes().filter(|&b| b == b',').count() < MAX_RANGES,
        "Use at most {MAX_RANGES} line ranges."
    );
    let mut spans = spec.split(',').map(interval).collect::<Result<Vec<_>>>()?;
    let rows = crate::lines(s);
    spans.sort_unstable();
    let mut merged = Vec::<(usize, usize)>::new();
    for (first, last) in spans {
        ensure!(
            last <= rows.len(),
            "Line range outside input ({} lines).",
            rows.len()
        );
        let start = first - 1;
        if let Some((_, end)) = merged.last_mut()
            && start <= *end
        {
            *end = last.max(*end);
        } else {
            merged.push((start, last));
        }
    }
    append(&mut header, &rows, &merged);
    Ok(header)
}

/// Both endpoints must exist, even for an unterminated final line.
pub fn exact<'a>(s: &'a str, range: &str, by_line: bool) -> Result<&'a str> {
    let (first, last) = if by_line {
        interval(range)?
    } else {
        endpoints(range)?
    };
    ensure!(last <= s.len(), BAD);
    if by_line {
        let mut offset = 0;
        let mut start = 0;
        for (i, row) in s.split_inclusive('\n').enumerate() {
            if i + 1 == first {
                start = offset;
            }
            offset += row.len();
            if i + 1 == last {
                return Ok(&s[start..offset]);
            }
        }
        bail!(BAD)
    }
    let indices = &mut s.char_indices();
    let (start, c) = indices.nth(first - 1).context(BAD)?;
    let (at, tail) = if last == first {
        (start, c)
    } else {
        indices.nth(last - first - 1).context(BAD)?
    };
    let end = at + tail.len_utf8();
    ensure!(
        color_boundary(s, start) && color_boundary(s, end),
        "Range splits a terminal color code. Adjust the range or use plain text."
    );
    Ok(&s[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_endpoints_match_all_subranges() {
        for s in [
            "",
            "\n",
            "a",
            "\r\n",
            "a\n\nб\r\n🥁",
            "\u{301} x \n",
            "a首e\u{301}\r\n\n!\r",
        ] {
            for by_line in [true, false] {
                let pieces: Vec<String> = if by_line {
                    s.split_inclusive('\n').map(str::to_string).collect()
                } else {
                    s.chars().map(|c| c.to_string()).collect()
                };
                for i in 0..=pieces.len() + 1 {
                    for j in 0..=pieces.len() + 1 {
                        let found = exact(s, &format!("{i}:{j}"), by_line);
                        if 1 <= i && i <= j && j <= pieces.len() {
                            assert_eq!(found.unwrap(), pieces[i - 1..j].concat());
                        } else {
                            assert!(found.is_err());
                        }
                    }
                }
            }
        }
        for r in [
            "",
            ":",
            "1:",
            "1:2:3",
            "01:1",
            "1:02",
            "0:0",
            "-1:2",
            "1:18446744073709551616",
        ] {
            assert!(exact("sample", r, false).is_err());
        }
    }
}
