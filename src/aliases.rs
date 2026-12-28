//! Single-pass substitutions for frequent, single-line phrases. No external
//! dictionary or hidden previous message is needed to read the result.
use crate::{Row, count, quote, rank, text};
use std::collections::HashMap;
use std::fmt::Write as _;

const SEED: usize = 6;
const MAX_SPAN: usize = 256;
const MAX_KEYS: usize = 24_000;
// Prefer non-letter marks. Letters could disappear into identifiers, and
// checkmarks could make failing tests look successful. Skip marks already
// present in the input, even inside a quoted value or an unrelated comment.
const KEYS: [&str; 10] = ["◆", "●", "▲", "■", "★", "※", "◎", "△", "□", "◇"];

fn word(b: u8) -> bool {
    !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'_'
}

// Keep a decimal separator and both adjacent digits together. This also
// protects dotted versions. Reject both possible cuts (1|.2 and 1.|2)
// during nomination and when checking each individual occurrence.
fn boundary(s: &str, i: usize) -> bool {
    let b = s.as_bytes();
    if i == 0 || i == b.len() {
        return true;
    }
    let separator = |at: usize| {
        at > 0
            && at + 1 < b.len()
            && matches!(b[at], b'.' | b',')
            && b[at - 1].is_ascii_digit()
            && b[at + 1].is_ascii_digit()
    };
    (!word(b[i - 1]) || !word(b[i])) && !separator(i) && !separator(i - 1)
}

// Do not consume the separator immediately after a name or number.
// Replacing ": field" in "12: field" by one mark would fuse it to 12.
fn start_boundary(s: &str, at: usize) -> bool {
    (at == 0 || !word(s.as_bytes()[at - 1])) && boundary(s, at)
}

// A common prefix can end in the middle of a Unicode scalar or an
// identifier. Back up to a shared boundary. Never index a partial string.
fn common<'a>(a: &'a str, b: &str) -> Option<&'a str> {
    let extra = a.as_bytes()[SEED..]
        .iter()
        .zip(&b.as_bytes()[SEED..])
        .take(MAX_SPAN - SEED)
        .take_while(|(x, y)| x == y)
        .count();
    let mut end = SEED + extra;
    while end >= SEED && !(boundary(a, end) && boundary(b, end)) {
        end -= 1;
    }
    if end < SEED {
        return None;
    }
    let phrase = a[..end].trim_end();
    (phrase.len() >= SEED
        && !phrase.contains(['\t', '\r'])
        && phrase.chars().any(|c| c.is_alphanumeric()))
    .then_some(phrase)
}

/// Prefixes are keyed by actual bytes. This table only nominates candidates.
/// Exact allocation below verifies every occurrence and excludes overlaps.
fn candidates(s: &str) -> Option<Vec<(usize, &str)>> {
    let mut starts = HashMap::<[u8; SEED], &str>::with_capacity((s.len() / 9).min(MAX_KEYS));
    let mut freq = HashMap::<&str, usize>::new();
    for row in s.split('\n') {
        if row.len() < SEED {
            continue;
        }
        let data = row.as_bytes();
        for i in 0..=data.len() - SEED {
            if data[i].is_ascii_whitespace() || !start_boundary(row, i) {
                continue;
            }
            if starts.len() >= MAX_KEYS {
                return None;
            }
            let key = data[i..i + SEED].try_into().unwrap();
            let next = &row[i..];
            if let Some(prior) = starts.insert(key, next)
                && let Some(chunk) = common(prior, next)
            {
                *freq.entry(chunk).or_default() += 1;
            }
        }
    }
    let mut choices: Vec<_> = freq
        .into_iter()
        .filter_map(|(chunk, n)| {
            let weight = (chunk.len() - KEYS[0].len()) * n;
            (weight >= 22).then_some((weight, chunk, n))
        })
        .collect();
    if choices.is_empty() {
        return None;
    }
    choices.sort_unstable_by(|a, b| b.cmp(a));
    choices.truncate(96);
    let mut ranked = choices
        .into_iter()
        .filter_map(|(_, chunk, n)| {
            let score = (count(chunk).saturating_sub(1) * n).saturating_sub(6);
            (score >= 5).then_some((score, chunk))
        })
        .collect::<Vec<_>>();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    (!ranked.is_empty()).then_some(ranked)
}

fn protect(s: &str) -> Vec<bool> {
    let mut covered = vec![false; s.len()];
    let mut at = 0;
    for line in s.split_inclusive('\n') {
        let end = at + line.len();
        if line.len() >= SEED && text::protect(line) {
            covered[at..end].fill(true);
        }
        at = end;
    }
    let mut at = s.len();
    let mut tail = s
        .split_inclusive('\n')
        .rev()
        .take(32)
        .map(|line| {
            at -= line.len();
            (at, Row::new("0".into(), line))
        })
        .collect::<Vec<_>>();
    tail.reverse();
    let (starts, rows): (Vec<usize>, Vec<_>) = tail.into_iter().unzip();
    for i in rank::summaries(&rows) {
        let start = starts[i];
        covered[start..start + rows[i].text.len()].fill(true);
    }
    covered
}

/// Self-contained legend using only names absent from the source. These
/// single-scalar names cannot be created by adjoining other names. Expansion
/// is therefore literal and order independent, even without a final newline.
pub fn phrases(s: &str) -> Option<String> {
    if !(300..=160 * 1024).contains(&s.len()) || s.contains('\x1b') {
        return None;
    }
    let candidates = candidates(s)?;
    let mut used = protect(s);
    let mut marks = Vec::new();
    let mut legend = String::new();
    let mut names = KEYS.into_iter().filter(|x| !s.contains(x));
    let mut rules = 0;
    for (_, phrase) in candidates {
        let mut positions = Vec::new();
        for (start, _) in s.match_indices(phrase) {
            let end = start + phrase.len();
            if start_boundary(s, start) && boundary(s, end) && !used[start..end].contains(&true) {
                positions.push(start);
            }
        }
        if positions.len() < 2 || count(phrase).saturating_sub(1) * (positions.len() - 1) < 9 {
            continue;
        }
        let Some(key) = names.next() else {
            break;
        };
        writeln!(legend, "{key} = {}", quote(phrase)).unwrap();
        for i in positions {
            used[i..i + phrase.len()].fill(true);
            marks.push((i, phrase.len(), key));
        }
        rules += 1;
        if rules == 6 {
            break;
        }
    }
    if rules == 0 {
        return None;
    }
    marks.sort_unstable();
    let mut out = legend;
    out.push_str("--\n");
    let mut at = 0;
    for (i, len, key) in marks {
        out.push_str(&s[at..i]);
        out.push_str(key);
        at = i + len;
    }
    out.push_str(&s[at..]);
    (out.len() < s.len()).then_some(out)
}
