//! Sparse changes on long, aligned lines. Anchor quality affects only cost.
//! Check every omitted byte independently before offering a complete view.
use crate::quote;
use std::collections::HashMap;
use std::fmt::Write as _;

const TILE: usize = 32;
const SIDE: usize = 20;
const KEEP: usize = 2 * SIDE + 36;
const MAX_EDITS: usize = 64;

struct Patch<'a> {
    line: usize,
    col: usize,
    old: &'a str,
    new: &'a str,
}

fn prefix(a: &str, b: &str) -> usize {
    let bytes = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    a.floor_char_boundary(bytes)
}
fn suffix(a: &str, b: &str) -> usize {
    let bytes = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take_while(|(x, y)| x == y)
        .count();
    a.len() - a.ceil_char_boundary(a.len() - bytes)
}

type Span = (usize, usize, usize, usize);

// Each tuple describes two byte ranges to replace. Fixed tiles in the
// old line can line up anywhere in the new one, including after insertions.
// Prefer the current alignment in repetitive text. Extend both directions,
// accepting a separator only when both padded edits still fit around it.
fn spans(a: &str, b: &str) -> Option<Vec<Span>> {
    let left = prefix(a, b);
    let tail = suffix(&a[left..], &b[left..]);
    let (u, v) = (a.len() - tail, b.len() - tail);
    let mut runs = Vec::new();
    let (mut x, mut y) = (left, left);
    if (u - x).min(v - y) >= KEEP + TILE {
        let mut tiles = HashMap::<&[u8], usize>::new();
        for (off, _) in a[x..u].char_indices().step_by(TILE) {
            let start = x + off;
            if start + TILE > u {
                break;
            }
            tiles
                .entry(&a.as_bytes()[start..start + TILE])
                .or_insert(start);
        }
        let mut k = y;
        while k + TILE <= v {
            let word = &b.as_bytes()[k..k + TILE];
            let diagonal = x + (k - y);
            let at = if diagonal + TILE <= u && &a.as_bytes()[diagonal..diagonal + TILE] == word {
                Some(diagonal)
            } else {
                // In a short repeated pattern, the first indexed window
                // can be several periods away. Prefer a local boundary.
                let near = if k - y < 3 * TILE {
                    a.as_bytes()[x..u]
                        .windows(TILE)
                        .take(3 * TILE)
                        .position(|s| s == word)
                        .map(|p| x + p)
                } else {
                    None
                };
                near.or_else(|| tiles.get(word).copied().filter(|&p| p >= x))
            };
            let Some(p) = at else {
                k = b.ceil_char_boundary(k + 1);
                continue;
            };
            // k is a character boundary. A byte-equal tile starts with that
            // same non-continuation byte at p, so p is also a boundary.
            let common = prefix(&a[p..u], &b[k..v]);
            let back = suffix(&a[x..p], &b[y..k]);
            if a[p - back..p + common].chars().take(KEEP).count() < KEEP {
                k += common;
                continue;
            }
            runs.push((x, p - back, y, k - back));
            if runs.len() >= MAX_EDITS {
                return None;
            }
            x = p + common;
            y = k + common;
            k = y;
        }
    }
    runs.push((x, u, y, v));
    Some(runs)
}

fn padded(s: &str, start: usize, end: usize) -> (usize, usize) {
    let lo = s[..start]
        .char_indices()
        .rev()
        .nth(SIDE - 1)
        .map_or(0, |(i, _)| i);
    let hi = s[end..]
        .char_indices()
        .nth(SIDE)
        .map_or(s.len(), |(i, _)| end + i);
    (lo, hi)
}

fn line_edits<'a>(edits: &mut Vec<Patch<'a>>, n: usize, a: &'a str, b: &'a str) -> Option<()> {
    let (mut last, mut other, mut col) = (0, 0, 1);
    for (x, end, y, stop) in spans(a, b)? {
        let (i, j) = padded(a, x, end);
        let (p, q) = padded(b, y, stop);
        let skipped = a.get(last..i)?;
        if skipped != b.get(other..p)? || edits.len() >= MAX_EDITS {
            return None;
        }
        col += skipped.chars().count();
        let old = &a[i..j];
        edits.push(Patch {
            line: n,
            col,
            old,
            new: &b[p..q],
        });
        col += old.chars().count();
        (last, other) = (j, q);
    }
    (a[last..] == b[other..]).then_some(())
}

pub(super) fn sparse(before: &str, after: &str, id: &str) -> Option<String> {
    if before.len().min(after.len()) < 384 || !before.split_inclusive('\n').any(|s| s.len() >= 256)
    {
        return None;
    }
    let mut b = after.split_inclusive('\n');
    let mut edits = Vec::new();
    let mut split = false;
    for (i, a) in before.split_inclusive('\n').enumerate() {
        let next = b.next()?;
        if a == next {
            continue;
        }
        let prior = edits.len();
        line_edits(&mut edits, i + 1, a, next)?;
        split |= edits.len() > prior + 1;
    }
    if b.next().is_some()
        || !split
        || edits
            .iter()
            .map(|e| e.old.len() + e.new.len())
            .sum::<usize>()
            > 512 * 1024
    {
        return None;
    }
    let mut out = format!(
        "--- {id}\n+++ current\nReplace right to left at original 1-based line and Unicode column. Fragments are JSON-quoted.\n"
    );
    for e in edits {
        writeln!(
            out,
            "L{} C{}\n- {}\n+ {}",
            e.line,
            e.col,
            quote(e.old),
            quote(e.new)
        )
        .unwrap();
    }
    Some(out)
}
