//! Only lines previously displayed verbatim may serve as evidence of a repeat.
use crate::ranges::span;
use crate::{Row, lines, rank::summaries, storage::Fingerprint, text::protect};
use std::collections::{HashMap, HashSet};

const MAX_LINES: usize = 2400;
fn fingerprint(line: &str, salt: &[u8]) -> Fingerprint {
    let hash = blake2b_simd::Params::new()
        .hash_length(16)
        .key(salt)
        .hash(line.as_bytes());
    hash.as_bytes().try_into().unwrap()
}

pub fn fingerprints(lines: &[&str], salt: &[u8]) -> Vec<Fingerprint> {
    lines.iter().map(|s| fingerprint(s, salt)).collect()
}

pub fn visible(s: &str, mode: &str, view: &str, salt: &[u8]) -> Vec<Fingerprint> {
    if s.chars().count() < 160 || !(2..=MAX_LINES).contains(&s.split_inclusive('\n').count()) {
        return Vec::new();
    }
    let rows = lines(s);
    if mode == "raw" {
        return fingerprints(&rows, salt);
    }
    let original: HashSet<_> = rows.into_iter().collect();
    let shown = view.split_inclusive('\n').skip(1);
    let mut matched = 0;
    let mut out = Vec::new();
    for (i, line) in shown.enumerate() {
        if i >= MAX_LINES {
            return Vec::new();
        }
        if original.contains(line) {
            out.push(fingerprint(line, salt));
            matched += line.chars().count();
        } else if out.last().is_some_and(|item| *item != [0; 16]) {
            out.push([0; 16]);
        }
    }
    if matched >= 160 { out } else { Vec::new() }
}

pub fn fold(s: &str, previous: &[Vec<Fingerprint>], salt: &[u8]) -> Option<String> {
    let rows = lines(s);
    let n = rows.len();
    if !(2..=MAX_LINES).contains(&n) {
        return None;
    }
    let ids = fingerprints(&rows, salt);
    let mut seen: HashMap<_, Vec<(usize, usize)>> =
        ids.iter().map(|&id| (id, Vec::new())).collect();
    let mut possible = false;
    for (src, past) in std::iter::once(&ids).chain(previous).enumerate() {
        for (i, key) in past.iter().enumerate() {
            if let Some(matches) = seen.get_mut(key)
                && matches.len() < 12
            {
                possible |= !matches.is_empty();
                matches.push((src, i));
            }
        }
    }
    if !possible {
        return None;
    }
    let mut hidden = vec![false; n];
    // A matched row, including one in the middle of a block, has a
    // second position in this source or in history. The 12-entry cap
    // cannot make a repeated fingerprint look unique. A unique row
    // therefore stops every candidate without a diagnostic scan.
    let mut protected: Vec<_> = rows
        .iter()
        .zip(&ids)
        .map(|(line, id)| seen[id].len() == 1 || protect(line))
        .collect();
    let base = n.saturating_sub(32);
    let tail: Vec<_> = rows[base..]
        .iter()
        .map(|&line| Row::new("1".into(), line))
        .collect();
    for i in summaries(&tail) {
        protected[base + i] = true;
    }
    let mut i = 0;
    let mut last = 0;
    let mut out = String::new();
    let mut marker = String::new();
    while i < n {
        if protected[i] {
            i += 1;
            continue;
        }
        let mut len = 0;
        let mut source = None;
        for &(src, j) in &seen[&ids[i]] {
            let other = if src == 0 { &ids } else { &previous[src - 1] };
            let limit =
                (n - i)
                    .min(other.len() - j)
                    .min(if src == 0 { i.saturating_sub(j) } else { n });
            if limit <= len {
                continue;
            }
            let mut k = 0;
            while k < limit
                && !protected[i + k]
                && (src != 0 || !hidden[j + k])
                && ids[i + k] == other[j + k]
            {
                k += 1;
            }
            if k > len {
                len = k;
                source = (src == 0).then_some(j);
            }
        }
        let stop = i + len;
        let edge = usize::from(source.is_none() && (len >= 8 || i == 0 && stop == n));
        let (start, end) = (i + edge, stop.saturating_sub(edge));
        if start >= end {
            i += 1;
            continue;
        }
        let bytes = rows[start..end].iter().map(|x| x.len()).sum::<usize>();
        if bytes < if source.is_none() { 52 } else { 38 } {
            i += 1;
            continue;
        }
        marker.clear();
        marker.push('[');
        span(&mut marker, start, end);
        if let Some(j) = source {
            marker.push_str(" = ");
            span(&mut marker, j, j + end - start);
            marker.push_str("]\n");
        } else {
            marker.push_str(" identical to recent output");
            if end - start <= 6
                && let Some(anchor) = rows[start..end]
                    .iter()
                    .map(|x| crate::input::strip_ansi(x))
                    .find(|x| !x.trim().is_empty())
            {
                // A shortened hint must not cut an SGR sequence or leave
                // the following text painted with an unclosed attribute.
                let mut chars = anchor.trim().chars();
                marker.push_str(" · ");
                marker.extend(chars.by_ref().take(22));
                if chars.next().is_some() {
                    marker.push('…');
                }
            }
            marker.push_str("]\n");
        }
        // A short repeat might cost more to reference than to quote.
        // Count the exact marker (including the anchor). Each vocabulary
        // entry spans at most 128 bytes, checked in build.rs.
        let limit = crate::count(&marker) + 4;
        if bytes <= 128 * limit && !crate::tokens::exceeds(&rows[start..end].concat(), limit) {
            i += 1;
            continue;
        }
        hidden[start..end].fill(true);
        for row in &rows[last..start] {
            out.push_str(row);
        }
        out.push_str(&marker);
        last = end;
        i = stop;
    }
    if last == 0 {
        return None;
    }
    for row in &rows[last..] {
        out.push_str(row);
    }
    Some(out)
}

#[test]
fn unique_rows_stop_blocks_without_losing_matches_in_history() {
    let a = "first source line with many fields ".repeat(9) + "\n";
    let b = "second source line with more fields ".repeat(9) + "\n";
    let block = format!("{a}{b}");
    let gap = "unique separating line\n";
    let current = format!("{block}{gap}{block}");
    let view = fold(&current, &[], b"test").unwrap();
    assert_eq!(view, format!("{block}{gap}[L4:5 = L1:2]\n"));

    let prior = fingerprints(&lines(&block), b"test");
    let later = format!("{block}{gap}");
    let view = fold(&later, &[prior], b"test").unwrap();
    assert!(view.starts_with("[L1:2 identical to recent output"));
    assert!(view.ends_with(gap));

    let alert = "ERROR: this repeated diagnostic must stay literal\n";
    let current = format!("{a}{alert}{gap}{a}{alert}");
    let view = fold(&current, &[], b"test").unwrap();
    assert_eq!(view, format!("{a}{alert}{gap}[L4 = L1]\n{alert}"));
}
