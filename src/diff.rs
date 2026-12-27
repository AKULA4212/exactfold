//! Exact comparisons on LF-delimited records, including original line endings.
//! Keep quadratic work inside small gaps. Unmatched gaps are always reported.
use crate::{Row, lines, quote};
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug)]
struct Gap {
    x: usize,
    end: usize,
    y: usize,
    stop: usize,
}

fn anchors(a: &[&str], b: &[&str], g: Gap) -> Vec<(usize, usize)> {
    // One entry for each distinct line, tracking unique positions on both sides.
    let mut at = HashMap::<&str, (usize, usize)>::new();
    for (i, &item) in a.iter().enumerate().take(g.end).skip(g.x) {
        at.entry(item)
            .and_modify(|p| p.0 = usize::MAX)
            .or_insert((i, usize::MAX));
    }
    for (j, &item) in b.iter().enumerate().take(g.stop).skip(g.y) {
        if let Some((i, y)) = at.get_mut(item) {
            if *y != usize::MAX {
                *i = usize::MAX;
            }
            *y = j;
        }
    }
    // Longest increasing subsequence, iterating the first input in order.
    let mut tails = Vec::<usize>::new();
    let mut ends = Vec::new();
    let mut nodes = Vec::<(usize, usize, Option<usize>)>::new();
    for (i, &item) in a.iter().enumerate().take(g.end).skip(g.x) {
        let (x, j) = at[item];
        if x != i || j == usize::MAX {
            continue;
        }
        let k = tails.partition_point(|v| *v < j);
        let prev = k.checked_sub(1).map(|p| ends[p]);
        if k == tails.len() {
            tails.push(j);
            ends.push(nodes.len());
        } else {
            tails[k] = j;
            ends[k] = nodes.len();
        }
        nodes.push((i, j, prev));
    }
    let mut result = Vec::new();
    let mut cursor = ends.last().copied();
    while let Some(i) = cursor {
        let (x, y, prev) = nodes[i];
        result.push((x, y));
        cursor = prev;
    }
    result.reverse();
    result
}

// Longest common contiguous block, earliest left then earliest right.
// Ties match SequenceMatcher(autojunk=False) in the reference implementation.
fn small(a: &[&str], b: &[&str], g: Gap, out: &mut Vec<Gap>) {
    let mut stack = vec![g];
    let mut lengths = vec![0; g.stop - g.y + 1];
    while let Some(Gap { x, end, y, stop }) = stack.pop() {
        if end == x && stop == y {
            continue;
        }
        let (mut ax, mut by, mut len) = (0, 0, 0);
        if end > x && stop > y {
            lengths[..=stop - y].fill(0);
            for (i, &line) in a.iter().enumerate().take(end).skip(x) {
                let mut prev = 0;
                for (j, &other) in b.iter().enumerate().take(stop).skip(y) {
                    let k = j - y + 1;
                    let matched = if line == other { prev + 1 } else { 0 };
                    prev = lengths[k];
                    lengths[k] = matched;
                    if matched > len {
                        len = matched;
                        ax = i + 1 - len;
                        by = j + 1 - len;
                    }
                }
            }
        }
        if len == 0 {
            out.push(Gap { x, end, y, stop });
        } else {
            stack.push(Gap {
                x: ax + len,
                end,
                y: by + len,
                stop,
            });
            stack.push(Gap {
                x,
                end: ax,
                y,
                stop: by,
            });
        }
    }
}

fn gaps(a: &[&str], b: &[&str], mut g: Gap, allow_anchors: bool, out: &mut Vec<Gap>) {
    while g.x < g.end && g.y < g.stop && a[g.x] == b[g.y] {
        g.x += 1;
        g.y += 1;
    }
    while g.x < g.end && g.y < g.stop && a[g.end - 1] == b[g.stop - 1] {
        g.end -= 1;
        g.stop -= 1;
    }
    let (nx, ny) = (g.end - g.x, g.stop - g.y);
    if nx == 0 || ny == 0 {
        if nx + ny != 0 {
            out.push(g);
        }
        return;
    }
    if nx.saturating_mul(ny) <= 32768 {
        small(a, b, g, out);
        return;
    }
    if nx == ny && (0..nx).filter(|i| a[g.x + i] == b[g.y + i]).count() * 2 >= nx {
        let mut start = None;
        for i in 0..=nx {
            if i < nx && a[g.x + i] != b[g.y + i] {
                start.get_or_insert(i);
            } else if let Some(k) = start.take() {
                out.push(Gap {
                    x: g.x + k,
                    end: g.x + i,
                    y: g.y + k,
                    stop: g.y + i,
                });
            }
        }
    } else if allow_anchors {
        for (i, j) in anchors(a, b, g) {
            if i > g.x || j > g.y {
                gaps(
                    a,
                    b,
                    Gap {
                        end: i,
                        stop: j,
                        ..g
                    },
                    false,
                    out,
                );
            }
            g.x = i + 1;
            g.y = j + 1;
        }
        if g.x < g.end || g.y < g.stop {
            gaps(a, b, g, false, out);
        }
    } else {
        out.push(g);
    }
}

fn changes(a: &[&str], b: &[&str]) -> Vec<Gap> {
    let mut out = Vec::new();
    gaps(
        a,
        b,
        Gap {
            x: 0,
            end: a.len(),
            y: 0,
            stop: b.len(),
        },
        true,
        &mut out,
    );
    out
}

fn span(start: usize, end: usize) -> String {
    match end - start {
        0 => format!("{start},0"),
        1 => (start + 1).to_string(),
        n => format!("{},{n}", start + 1),
    }
}
fn chunk(s: &mut String, prefix: char, lines: &[&str]) {
    for &line in lines {
        s.push(prefix);
        s.push_str(line);
        if !line.ends_with('\n') {
            s.push_str("\n\\ No newline at end of file\n");
        }
    }
}
pub fn delta(before: &str, after: &str, id: &str, context: usize) -> String {
    if before == after {
        return format!("unchanged vs {id}\n");
    }
    let (a, b) = (lines(before), lines(after));
    let edits = changes(&a, &b);
    let mut result = format!("--- {id}\n+++ current\n");
    let mut pos = 0;
    while pos < edits.len() {
        let start = pos;
        pos += 1;
        while pos < edits.len() && edits[pos].x - edits[pos - 1].end <= context.saturating_mul(2) {
            pos += 1;
        }
        let first = edits[start];
        let last = edits[pos - 1];
        let left = context.min(first.x);
        let right = context.min(a.len() - last.end);
        let mut x = first.x - left;
        writeln!(
            result,
            "@@ -{} +{} @@",
            span(x, last.end + right),
            span(first.y - left, last.stop + right)
        )
        .unwrap();
        for g in &edits[start..pos] {
            chunk(&mut result, ' ', &a[x..g.x]);
            chunk(&mut result, '-', &a[g.x..g.end]);
            chunk(&mut result, '+', &b[g.y..g.stop]);
            x = g.end;
        }
        chunk(&mut result, ' ', &a[x..last.end + right]);
    }
    result
}

/// Index of the first differing Unicode scalar, not a byte offset.
pub fn first_difference(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}
fn fragment(s: &str, skip: usize, tail: usize) -> String {
    let start = s.char_indices().nth(skip).map_or(s.len(), |i| i.0);
    let end = if tail == 0 {
        s.len()
    } else {
        s.char_indices().rev().nth(tail - 1).unwrap().0
    };
    quote(&s[start..end]).replace('\u{85}', r"\u0085")
}

pub fn inline(before: &str, after: &str, id: &str) -> Option<String> {
    if before.len().max(after.len()) < 256 {
        return None;
    }
    let mut a = before.split_inclusive('\n');
    let mut b = after.split_inclusive('\n');
    let mut edits = Vec::new();
    let mut longest = 0;
    for (i, x) in a.by_ref().enumerate() {
        let y = b.next()?;
        if x == y {
            continue;
        }
        if edits.len() >= 64 {
            return None;
        }
        let (nx, ny) = (x.chars().count(), y.chars().count());
        longest = longest.max(nx).max(ny);
        edits.push((i + 1, x, y, nx + ny));
    }
    if b.next().is_some() || longest < 256 {
        return None;
    }
    let mut body = format!(
        "--- {id}\n+++ current\nReplace at 1-based line and Unicode column. Fragments are JSON-quoted.\n"
    );
    let mut total = 0;
    let mut shortened = false;
    for (i, x, y, n) in edits {
        let prefix = first_difference(x, y);
        let common = x.chars().count().min(y.chars().count()) - prefix;
        let suffix = x
            .chars()
            .rev()
            .zip(y.chars().rev())
            .take(common)
            .take_while(|(a, b)| a == b)
            .count();
        let left = prefix.saturating_sub(32);
        let right = suffix.saturating_sub(32);
        total += n - 2 * (left + right);
        if total > 512 * 1024 {
            return None;
        }
        shortened |= left + right > 0;
        writeln!(
            body,
            "L{i} C{}\n- {}\n+ {}",
            left + 1,
            fragment(x, left, right),
            fragment(y, left, right)
        )
        .unwrap();
    }
    shortened.then_some(body)
}

fn ending(s: &str) -> &'static str {
    if s.ends_with("\r\n") {
        "CRLF"
    } else if s.ends_with('\n') {
        "LF"
    } else {
        "no LF"
    }
}

pub fn rows<'a>(before: &'a str, after: &'a str) -> Vec<Row<'a>> {
    let (a, b) = (lines(before), lines(after));
    let mut rows = Vec::new();
    for Gap { x, end, y, stop } in changes(&a, &b) {
        let start = rows.len();
        rows.extend((x..end).map(|i| Row::new(format!("-{}", i + 1), a[i])));
        let right = rows.len();
        rows.extend((y..stop).map(|i| Row::new(format!("+{}", i + 1), b[i])));
        if end - x != stop - y {
            continue;
        }
        for k in 0..end - x {
            let (left, r) = (start + k, right + k);
            rows[left].mate = Some(r);
            rows[r].mate = Some(left);
            let (s, t) = (a[x + k], b[y + k]);
            if ending(s) != ending(t)
                && s.trim_end_matches(['\r', '\n']) == t.trim_end_matches(['\r', '\n'])
            {
                for idx in [left, r] {
                    let e = ending(&rows[idx].text);
                    write!(rows[idx].label, " [{e}]").unwrap();
                }
            }
        }
    }
    rows
}
