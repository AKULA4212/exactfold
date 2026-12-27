//! Single-pass substitutions for frequent, single-line phrases. No external
//! dictionary or hidden previous message is needed to read the result.
use crate::{Row, count, quote, rank, text};
use std::collections::HashMap;
use std::fmt::Write as _;

const SEED: usize = 9;
const MAX_SPAN: usize = 192;
const MAX_KEYS: usize = 24_000;
// Prefer non-letter marks. Letters could disappear into identifiers, and
// checkmarks could make failing tests look successful. Skip marks already
// present in the input, even inside a quoted value or an unrelated comment.
const KEYS: [&str; 10] = ["◆", "●", "▲", "■", "★", "※", "◎", "△", "□", "◇"];

fn word(b: u8) -> bool {
    !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'_'
}

fn boundary(s: &str, i: usize) -> bool {
    i == 0 || i == s.len() || !word(s.as_bytes()[i - 1]) || !word(s.as_bytes()[i])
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
        && phrase.chars().any(|c| c.is_alphabetic()))
    .then_some(phrase)
}

/// Prefixes are keyed by actual bytes. This table only nominates candidates.
/// Exact allocation below verifies every occurrence and excludes overlaps.
fn candidates(s: &str) -> Option<Vec<(usize, &str)>> {
    let mut starts = HashMap::<[u8; SEED], &str>::new();
    let mut freq = HashMap::<&str, usize>::new();
    for row in s.split('\n') {
        if row.len() < SEED {
            continue;
        }
        let data = row.as_bytes();
        for i in 0..=data.len() - SEED {
            if data[i].is_ascii_whitespace() || i > 0 && word(data[i - 1]) {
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
    choices.truncate(48);
    let mut ranked = choices
        .into_iter()
        .filter_map(|(_, chunk, n)| {
            let score = (count(chunk).saturating_sub(1) * n).saturating_sub(6);
            (score >= 6).then_some((score, chunk))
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
            if boundary(s, start) && boundary(s, end) && !used[start..end].contains(&true) {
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
