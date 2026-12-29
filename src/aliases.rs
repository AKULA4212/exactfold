//! Literal substitutions for frequent, single-line phrases. No external
//! dictionary or hidden previous message is needed to read the result.
use crate::{Row, count, quote, rank, text};
use std::collections::BinaryHeap;
use std::fmt::Write as _;

const SEED: usize = 6;
const MAX_SPAN: usize = 256;
const MAX_STARTS: usize = 96 * 1024;
const MAX_CANDIDATES: usize = 384;
// Prefer non-letter marks. Letters could disappear into identifiers, and
// checkmarks could make failing tests look successful. Skip marks already
// present in the input, even inside a quoted value or an unrelated comment.
const KEYS: [&str; 10] = ["◆", "●", "▲", "■", "★", "※", "◎", "△", "□", "◇"];

fn word(b: u8) -> bool {
    !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'_'
}

// Keep signs and decimal separators with their digits, including dotted
// versions and signed exponents. A variable quantity must not lose its
// sign to a legend entry for an unrelated repeated phrase.
const SIGN_GAP: [char; 3] = [' ', '\u{a0}', '\u{202f}'];

fn number_start(tail: &str) -> bool {
    let v = tail.strip_prefix(SIGN_GAP).unwrap_or(tail);
    matches!(
        v.as_bytes(),
        [b'0'..=b'9', ..] | [b'.' | b',', b'0'..=b'9', ..]
    )
}

fn boundary(s: &str, i: usize) -> bool {
    let b = s.as_bytes();
    if i == 0 || i == b.len() {
        return true;
    }
    let (a, z) = (b[i - 1], b[i]);
    if word(a) && word(z) {
        return false;
    }
    // A leading . or , must stay with the digits too. Leave room for
    // punctuation before a number, e.g. the comma in "field,123".
    if matches!(a, b'.' | b',') && z.is_ascii_digit()
        || a.is_ascii_digit()
            && matches!(z, b'.' | b',')
            && b.get(i + 1).is_some_and(u8::is_ascii_digit)
    {
        return false;
    }
    // At least one neighbor is ASCII, so the cut is on a UTF-8 boundary.
    // Keep an exponent or date intact, and allow a space after the sign.
    if word(a) && matches!(z, b'+' | b'-') && number_start(&s[i + 1..]) {
        return false;
    }
    let (before, after) = s.split_at(i);
    let prefix = before.strip_suffix(SIGN_GAP).unwrap_or(before);
    !prefix.ends_with(['+', '-', '−']) || !number_start(after)
}

// Do not consume the separator immediately after a name or number.
// Replacing ": field" in "12: field" by one mark would fuse it to 12.
fn start_boundary(s: &str, at: usize) -> bool {
    (at == 0 || !word(s.as_bytes()[at - 1])) && boundary(s, at)
}

// A common prefix can end in the middle of a Unicode scalar or an
// identifier. Back up to a shared boundary. Never index a partial string.
fn common<'a>(a: &'a str, b: &str) -> Option<&'a str> {
    let stop = MAX_SPAN.min(a.len()).min(b.len());
    let lhs = &a.as_bytes()[..stop];
    let rhs = &b.as_bytes()[..stop];
    let mut end = SEED;
    // Compare whole words first, then finish at the first differing byte.
    while end + 8 <= stop && lhs[end..end + 8] == rhs[end..end + 8] {
        end += 8;
    }
    while end < stop && lhs[end] == rhs[end] {
        end += 1;
    }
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

// Six leading bytes in lexical order. This avoids repeatedly chasing
// offsets into the input when most pairs differ in the first few bytes.
// Only an exact comparison of the source text can authorize a replacement.
fn seed(text: &str) -> u64 {
    let mut bytes = [0; 8];
    bytes[..SEED].copy_from_slice(&text.as_bytes()[..SEED]);
    u64::from_be_bytes(bytes)
}

// A cut at MAX_SPAN can depend on six following bytes: one ASCII sign,
// one narrow no-break space (three bytes), decimal mark and digit.
// Keep that lookahead in the key so equal keys imply equal cut decisions.
#[derive(Clone, Copy)]
struct Suffix {
    prefix: u64,
    start: u32,
    end: u32,
}

impl Suffix {
    fn text(self, s: &str) -> &str {
        &s[self.start as usize..self.end as usize]
    }

    fn key(self, s: &str) -> &[u8] {
        let start = self.start as usize;
        &s.as_bytes()[start..(self.end as usize).min(start + MAX_SPAN + 6)]
    }
}

fn index(s: &str, protected: &[bool]) -> Option<Vec<Suffix>> {
    let mut keys = Vec::with_capacity(s.len() / 6);
    let mut offset = 0;
    for row in s.split('\n') {
        let start = offset;
        let end = start + row.len();
        offset = end + 1;
        if row.len() < SEED || protected[start] {
            continue;
        }
        for i in 0..=row.len() - SEED {
            if row.as_bytes()[i].is_ascii_whitespace() || !start_boundary(row, i) {
                continue;
            }
            if keys.len() == MAX_STARTS {
                return None;
            }
            keys.push(Suffix {
                prefix: seed(&row[i..]),
                start: (start + i) as u32,
                end: end as u32,
            });
        }
    }
    // Order cached prefixes first. Read the underlying text only to
    // break ties, which are frequent in logs but rare in prose.
    keys.sort_unstable_by_key(|k| k.prefix);
    for group in keys.chunk_by_mut(|a, b| a.prefix == b.prefix) {
        if group.len() > 1 {
            group.sort_unstable_by(|a, b| a.key(s).cmp(b.key(s)));
        }
    }
    Some(keys)
}

// Count nested common prefixes, even when longer alternatives are
// interleaved in the input. Each stack item covers adjacent pairs. A run
// of k pairs represents k + 1 occurrences before removing overlaps.
fn candidates<'a>(s: &'a str, keys: &[Suffix]) -> Vec<(usize, &'a str, usize)> {
    let pairs = keys.windows(2).map(|p| {
        let a = p[0].text(s);
        let b = p[1].text(s);
        if p[0].prefix == p[1].prefix {
            common(a, b)
        } else {
            None
        }
    });
    let mut stack = Vec::<(&str, usize)>::new();
    let mut choices = Vec::new();
    for phrase in pairs.chain([None]) {
        let mut width = 1;
        while stack
            .last()
            .is_some_and(|(key, _)| key.len() > phrase.map_or(0, str::len))
        {
            let (key, n) = stack.pop().unwrap();
            width += n;
            let weight = (key.len() - KEYS[0].len()) * (width - 1);
            if weight >= 22 {
                choices.push((weight, key, width));
            }
        }
        if let Some(q) = phrase {
            if let Some((key, total)) = stack.last_mut()
                && key.len() == q.len()
            {
                debug_assert_eq!(*key, q);
                *total += width;
            } else {
                stack.push((q, width));
            }
        }
    }
    if choices.len() > MAX_CANDIDATES {
        choices.select_nth_unstable_by(MAX_CANDIDATES, |a, b| b.cmp(a));
        choices.truncate(MAX_CANDIDATES);
    }
    choices
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Rule<'a> {
    priority: usize,
    phrase: &'a str,
    gain: usize,
    after_space: usize,
    dense: bool,
}

impl Rule<'_> {
    // Whitespace can change tokenization. Charge a margin for joins at
    // either edge and the one-time definition. This only ranks candidates.
    // The final decision always counts the entire rendered view.
    fn estimate(&self, n: usize, spaces: usize) -> usize {
        let saved = self.gain * (n - spaces) + self.after_space * spaces;
        let net = saved.saturating_sub(self.gain + 6 + n / 2);
        // Prefer a complete recurring template over its shorter common
        // prefix. Limit the bonus so two copies of a very long expression
        // cannot crowd out a compact phrase used throughout the input.
        if net < 4 { 0 } else { net * self.gain.min(12) }
    }

    fn occurrences(&self, s: &str, keys: &[Suffix], used: &[bool], points: &mut Vec<usize>) {
        points.clear();
        let size = self.phrase.len();
        // Highly periodic text can have thousands of overlapping hits.
        // Stream disjoint matches in that case, without sorting every offset.
        if self.dense {
            for (at, _) in s.match_indices(self.phrase) {
                let end = at + size;
                if start_boundary(s, at) && boundary(s, end) && !used[at..end].contains(&true) {
                    points.push(at);
                }
            }
            return;
        }
        let prefix = seed(self.phrase);
        let first = keys.partition_point(|p| {
            p.prefix < prefix || (p.prefix == prefix && p.key(s) < self.phrase.as_bytes())
        });
        for entry in &keys[first..] {
            if !entry.text(s).starts_with(self.phrase) {
                break;
            }
            points.push(entry.start as usize);
        }
        points.sort_unstable();
        let mut tail = 0;
        points.retain(|&at| {
            let end = at + size;
            if at >= tail && boundary(s, end) && !used[at..end].contains(&true) {
                tail = end;
                true
            } else {
                false
            }
        });
    }
}

fn proposals<'a>(s: &'a str, keys: &[Suffix]) -> BinaryHeap<Rule<'a>> {
    let mut pending = BinaryHeap::new();
    let mut scratch = String::new();
    for (_, phrase, hits) in candidates(s, keys) {
        let n = hits.min(s.len() / phrase.len());
        let gain = count(phrase).saturating_sub(1);
        if n < 2 || gain * (n - 1) < 8 {
            continue;
        }
        scratch.clear();
        scratch.push(' ');
        scratch.push_str(phrase);
        let mut rule = Rule {
            priority: 0,
            phrase,
            gain,
            after_space: count(&scratch).saturating_sub(1),
            dense: hits * phrase.len() > s.len() / 2,
        };
        rule.priority = rule.estimate(n, n * 2 / 3);
        if rule.priority > 0 {
            pending.push(rule);
        }
    }
    pending
}

/// Self-contained legend using only names absent from the source. These
/// single-scalar names cannot be created by adjoining other names. Expansion
/// is therefore literal and order independent, even without a final newline.
pub fn phrases(s: &str) -> Option<String> {
    except(s, &[])
}

pub(crate) const MAX_SOURCE: usize = 160 * 1024;

/// A repeated block and a phrase dictionary may save space on different
/// lines. Never rename a generated location or introduce a second meaning
/// for literal markers in user input. Decode the phrases first.
pub(crate) fn repeated_phrases(source: &str, folded: &str) -> Option<String> {
    if folded.len() < 300
        || folded.len() > MAX_SOURCE
        || source.contains("[L")
        || source.starts_with("diff --git ")
        || source.contains('\x1b')
        // A hidden part of the original can contain one of the symbols.
        // Leave those sources to the original, collision-aware selectors.
        || (!source.is_ascii() && KEYS.iter().any(|&key| source.contains(key)))
    {
        return None;
    }
    let mut at = 0;
    let mut spans = Vec::new();
    for row in folded.split_inclusive('\n') {
        if row.starts_with("[L") {
            spans.push(at..at + row.len());
        }
        at += row.len();
    }
    except(folded, &spans)
}

pub(crate) fn except(s: &str, literal: &[std::ops::Range<usize>]) -> Option<String> {
    if !(300..=MAX_SOURCE).contains(&s.len()) || s.contains('\x1b') {
        return None;
    }
    let mut used = protect(s);
    for range in literal {
        used[range.clone()].fill(true);
    }
    let keys = index(s, &used)?;
    let mut pending = proposals(s, &keys);
    let mut marks = Vec::new();
    let mut legend = String::new();
    let mut names = KEYS
        .into_iter()
        .filter(|x| !s.contains(x))
        .take(6)
        .peekable();
    let mut points = Vec::new();
    let mut remaining = s.len();
    let mut longest = s.len();
    while !pending.is_empty() && names.peek().is_some() {
        let mut rule = pending.pop().unwrap();
        let size = rule.phrase.len();
        if remaining < size * 2 || size > longest {
            continue;
        }
        rule.occurrences(s, &keys, &used, &mut points);
        let n = points.len();
        if n < 2 || rule.gain * (n - 1) < 9 {
            continue;
        }
        let spaces = points
            .iter()
            .filter(|&&i| i > 0 && s.as_bytes()[i - 1] == b' ')
            .count();
        let now = rule.estimate(n, spaces);
        // Earlier substitutions may have taken the most useful matches.
        // Put a diminished candidate behind the next best alternative.
        if now < rule.priority && pending.peek().is_some_and(|r| r.priority > now) {
            rule.priority = now;
            pending.push(rule);
            continue;
        }
        let key = names.next().unwrap();
        writeln!(legend, "{key} = {}", quote(rule.phrase)).unwrap();
        for &at in &points {
            used[at..at + size].fill(true);
            marks.push((at, size, key));
        }
        remaining -= n * size;
        if remaining < s.len() / 4 {
            longest = used.split(|&v| v).map(<[bool]>::len).max().unwrap_or(0);
            if longest < SEED {
                break;
            }
        }
    }
    if marks.is_empty() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_sort_keys_cover_the_entire_numeric_lookahead() {
        let start = "a".repeat(MAX_SPAN);
        let signed = format!("{start}-.2");
        let text = format!("{start}-.x");
        assert!(!boundary(&signed, MAX_SPAN));
        assert!(boundary(&text, MAX_SPAN));
        let key = Suffix {
            prefix: seed(&start),
            start: 0,
            end: signed.len() as u32,
        };
        assert_ne!(key.key(&signed), key.key(&text));
        let signed = format!("{start}-\u{202f},3");
        let text = format!("{start}-\u{202f},x");
        assert!(!boundary(&signed, MAX_SPAN));
        assert!(boundary(&text, MAX_SPAN));
        let key = Suffix {
            end: signed.len() as u32,
            ..key
        };
        assert_ne!(key.key(&signed), key.key(&text));
    }

    #[test]
    fn closing_nested_prefixes_includes_every_deeper_pair() {
        let base = "persist audit checkpoint";
        let paths = [
            "branch shared state alpha",
            "alternate",
            "branch shared state beta",
            "branch alternate",
        ];
        let s = paths.map(|suffix| format!("{base} {suffix}\n")).concat();
        let keys = index(&s, &vec![false; s.len()]).unwrap();
        let listed = candidates(&s, &keys);
        for (phrase, expected) in [
            (base, 4),
            ("persist audit checkpoint branch", 3),
            ("persist audit checkpoint branch shared state", 2),
        ] {
            let hits = listed.iter().find(|r| r.1 == phrase).unwrap().2;
            assert_eq!(hits, expected);
        }
    }

    #[test]
    fn keep_normal_punctuation_boundaries() {
        for (prefix, rest) in [
            ("field", ",123"),
            ("path/to/", ".123"),
            ("path/to/file", ".rs"),
            ("value=", ",12"),
            ("value = ", "−.12"),
            ("result", ":42"),
            ("1", ", next"),
            ("output", ". done"),
        ] {
            let input = format!("{prefix}{rest}");
            assert!(boundary(&input, prefix.len()), "{input}");
        }
    }

    #[test]
    fn cuts_stay_outside_numeric_signs_and_separators() {
        for literal in [
            "-53.42",
            "+0.275",
            "-.95",
            "1.25e-3",
            "7E+08",
            "11,345",
            "3.8.2",
            ".82",
            ",73",
            "-,21",
            "+,06",
            "−.10",
            "−,28",
            "−0.39",
            "- 4",
            "− .17",
            "+\u{a0}5",
            "-\u{202f},57",
        ] {
            let input = format!(" {literal} units");
            for i in 2..literal.len() + 1 {
                assert!(!boundary(&input, i), "{literal} at {i}");
            }
            assert!(boundary(&input, 1));
            assert!(boundary(&input, 1 + literal.len()));
        }
    }
}
