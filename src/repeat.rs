//! Only lines previously displayed verbatim may serve as evidence of a repeat.
use crate::{Row, lines, rank::summaries, storage::Fingerprint, text::critical};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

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
    let mut protected: Vec<_> = rows.iter().map(|line| critical(line).is_some()).collect();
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
        if start >= end
            || rows[start..end]
                .iter()
                .map(|x| x.chars().count())
                .sum::<usize>()
                < if source.is_none() { 105 } else { 76 }
        {
            i += 1;
            continue;
        }
        hidden[start..end].fill(true);
        for row in &rows[last..start] {
            out.push_str(row);
        }
        write!(out, "[L{}:{end}", start + 1).unwrap();
        if let Some(j) = source {
            writeln!(out, " = L{}:{}]", j + 1, j + end - start).unwrap();
        } else {
            out.push_str(" identical to recent output");
            if end - start <= 6
                && let Some(anchor) = rows[start..end]
                    .iter()
                    .map(|x| x.trim())
                    .find(|x| !x.is_empty())
            {
                out.push_str(" · ");
                out.extend(anchor.chars().take(22));
                if anchor.chars().count() > 22 {
                    out.push('…');
                }
            }
            out.push_str("]\n");
        }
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
