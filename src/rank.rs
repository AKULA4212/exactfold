//! Rank evidence for opt-in previews only. Rules affect which original
//! records are shown. They never substitute text from another record.
use crate::{
    Row,
    input::strip_ansi,
    text::{critical, fold_case, numbers, plain_alert, query_offset, severe as hard},
};
use regex::Regex;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;

macro_rules! re {
    ($s:expr) => {{
        static RX: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*RX
    }};
}

const OUTCOME: &str = concat!(
    r"(?i)^(?:",
    r"=*\s*\d+ (?:passed|failed|skipped|errors?|xfailed|xpassed|deselected|warnings?)\b.*\bin [0-9.]+s.*",
    r"|\d+% tests passed, \d+ tests failed out of \d+",
    r"|test result: (?:ok|failed)\.\s+\d+ passed;\s+\d+ failed;.*",
    r"|tests run:\s*\d+,\s*failures:\s*\d+,\s*errors:\s*\d+.*",
    r"|(?:tests|test suites):\s+\d+ (?:passed|failed|skipped|total)\b.*",
    r"|(?:(?:test files|tests)\s+)\d+ (?:passed|failed|skipped)\b.*",
    r"|found \d+ errors?\b.*|all checks passed!?",
    r"|(?:process )?(?:exited with code|finished with exit code) -?\d+)$"
);

// Full Unicode regexes are expensive to initialize in a one-shot CLI.
// Only skip one if a required literal is absent. Leave the Unicode case to
// the regex, including digits and non-ASCII case folds.
fn possible_outcome(text: &str) -> bool {
    if !text.contains(' ') {
        return false;
    }
    if !text.is_ascii() {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.starts_with("test ")
        || lower.starts_with("tests")
        || lower.starts_with("found ")
        || lower.contains("% tests passed, ")
        || lower.starts_with("all ")
        || lower.contains(" code ")
        || lower.contains("in ")
}

pub fn summaries(rows: &[Row]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut ok = None;
    for i in (0..rows.len()).rev().take(32) {
        let row = &rows[i];
        if !row.label.bytes().all(|c| c.is_ascii_digit()) || row.text.chars().count() > 512 {
            continue;
        }
        let clean = strip_ansi(&row.text);
        let text = clean.trim();
        // A cheap first-character guard avoids compiling the outcome patterns
        // for ordinary logs. The non-ASCII path also handles Unicode digits.
        let Some(first) = text.chars().next() else {
            continue;
        };
        if !first.is_numeric() && !"=ortfape".contains(first.to_ascii_lowercase()) {
            continue;
        }
        if text.starts_with("OK") && re!(r"^OK(?: \(.+\))?$").is_match(text) {
            ok = Some(i);
        } else if text
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("Ran "))
            && re!(r"(?i)^Ran \d+ tests? in [0-9.]+s$").is_match(text)
        {
            if let Some(pos) = ok
                && pos - i <= 3
            {
                found.push(pos);
            }
            found.push(i);
        } else if possible_outcome(text) && re!(OUTCOME).is_match(text) {
            found.push(i);
        }
        if found.len() >= 3 {
            break;
        }
    }
    found.truncate(3);
    found
}

// TAP counters may use aligned columns. A trailing message makes the
// row ambiguous, so only accept exactly three fields and decimal digits.
pub(crate) fn tap_count(text: &str) -> Option<(&str, &str)> {
    let mut fields = text.split_whitespace();
    if fields.next()? != "#" {
        return None;
    }
    let key = fields.next()?;
    let value = fields.next()?;
    (fields.next().is_none() && value.bytes().all(|b| b.is_ascii_digit())).then_some((key, value))
}

// A successful test may be named after the error it is checking.
// Require a complete result row. Keep ambiguous or appended diagnostics.
fn passed_test(line: &str) -> bool {
    let candidate = line.trim_start();
    if !(candidate.starts_with("ok ")
        || candidate.starts_with("--- PASS: ")
        || candidate.starts_with("PASS ")
        || line.contains(" ... ok")
        || line.contains('\x1b'))
        || line.chars().count() >= 1200
    {
        return false;
    }
    let clean = strip_ansi(line);
    let text = clean.trim();
    if let Some((number, name)) = text.strip_prefix("ok ").and_then(|s| s.split_once(" - ")) {
        // Stick to simple TAP titles. A colon or a directive may introduce
        // another message on the same row.
        return !number.is_empty()
            && !number.starts_with('0')
            && number.bytes().all(|b| b.is_ascii_digit())
            && name.starts_with(char::is_alphanumeric)
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.'));
    }
    if text.starts_with("--- PASS: ") {
        return re!(r"(?-u)^--- PASS: (?:Test|Fuzz|Example)\w*(?:/[\w.=-]+)* \(\d+\.\d+s\)$")
            .is_match(text);
    }
    if text.starts_with("PASS ") {
        return re!(r"(?-u)^PASS +[\w./-]+\.(?:spec|test)\.[cm]?[jt]sx?$").is_match(text);
    }
    if !text.ends_with(" ... ok") {
        return false;
    }
    if let Some(path) = text
        .strip_prefix("test ")
        .and_then(|s| s.strip_suffix(" ... ok"))
    {
        return path.split("::").all(|word| {
            let mut chars = word.strip_prefix("r#").unwrap_or(word).chars();
            chars
                .next()
                .is_some_and(|c| c == '_' || unicode_ident::is_xid_start(c))
                && chars.all(unicode_ident::is_xid_continue)
        });
    }
    re!(r"^(?:test\w+|runTest)(?: \([^()]*\))? \.\.\. ok$").is_match(text)
}

pub(crate) fn diagnostic(row: &Row) -> Option<(usize, bool)> {
    let line = row.text.as_ref();
    let pointer = row.label.starts_with('/');
    if row.label.bytes().all(|b| b.is_ascii_digit()) && passed_test(line) {
        return None;
    }
    if !pointer && line.contains("timeout") && crate::toolchains::timeout_setting(&strip_ansi(line))
    {
        return None;
    }
    let scan = if pointer {
        // Ignore an empty JSON diagnostic field for ranking. Keep all byte offsets.
        re!(r#"(?i)"(?:errors?|exceptions?|warnings?|failed|failures?|timeout)":(?:null|false|0|""|\[\]|\{\})[,}]"#)
            .replace_all(line,|m:&regex::Captures<'_>|" ".repeat(m[0].len()))
    } else {
        Cow::Borrowed(line)
    };
    // A style transition can separate a zero from "failed" or split the word.
    // Mask on visible text, then map just the chosen location back to raw bytes.
    let mut severe = false;
    if let Some(at) = crate::input::diagnostic_offset(&scan, |plain| {
        let first = plain_alert(plain, false)?;
        if !pointer
            && plain.trim_start().starts_with('#')
            && tap_count(plain).is_some_and(|(key, value)| {
                key.eq_ignore_ascii_case("fail") && value.bytes().all(|b| b == b'0')
            })
        {
            return None;
        }
        let cleaned = if pointer {
            Cow::Borrowed(plain)
        } else {
            crate::evidence::without_empty_counts(plain)
        };
        let pos = if matches!(cleaned, Cow::Borrowed(_)) {
            first
        } else {
            plain_alert(&cleaned, false)?
        };
        let strong = plain_alert(&cleaned, true);
        severe = strong.is_some();
        Some(strong.unwrap_or(pos))
    }) {
        return Some((at, severe));
    }
    if !pointer && let Some(pos) = crate::evidence::extra_failure(&scan) {
        return Some((pos, true));
    }
    if pointer
        && !matches!(line, "null" | "false" | "0" | "\"\"" | "[]" | "{}")
        && critical(&row.label).is_some()
    {
        return Some((0, hard(&row.label).is_some()));
    }
    None
}

// Endpoints then breadth-first midpoints. Render in original order later.
pub(super) fn spread(items: &[usize]) -> Vec<usize> {
    if items.len() < 3 {
        return items.to_vec();
    }
    let mut out = Vec::with_capacity(items.len());
    out.push(items[0]);
    out.push(items[items.len() - 1]);
    let mut pending = VecDeque::from([(0, items.len() - 1)]);
    while let Some((i, j)) = pending.pop_front() {
        let k = (i + j) / 2;
        out.push(items[k]);
        if k - i > 1 {
            pending.push_back((i, k));
        }
        if j - k > 1 {
            pending.push_back((k, j));
        }
    }
    out
}

fn mask(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut number = false;
    if s.is_ascii() {
        for b in s.bytes() {
            if b.is_ascii_digit() {
                if !number {
                    out.push('#');
                }
                number = true;
            } else {
                out.push(char::from(b.to_ascii_lowercase()));
                number = false;
            }
        }
    } else {
        for c in fold_case(s).chars() {
            if c.is_ascii_digit() {
                if !number {
                    out.push('#');
                }
                number = true;
            } else {
                out.push(c);
                number = false;
            }
        }
    }
    out
}

fn unusual(rows: &[Row]) -> Vec<usize> {
    let mut index = HashMap::new();
    let mut groups: Vec<Vec<_>> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        if r.text.chars().count() > 512 {
            continue;
        }
        let Some((shape, nums)) = numbers(&r.text) else {
            continue;
        };
        let group = *index.entry(shape).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push((i, nums));
    }
    let mut scores = vec![0.0f64; rows.len()];
    let mut out = Vec::new();
    for group in groups {
        let n = group.len();
        if n < 12 {
            continue;
        }
        for k in 0..group[0].1.len() {
            let xs: Result<Vec<f64>, _> = group.iter().map(|(_, nums)| nums[k].parse()).collect();
            let Ok(values) = xs else {
                continue;
            };
            if !values.iter().all(|x| x.is_finite()) {
                continue;
            }
            let mut sorted = values.clone();
            sorted.sort_unstable_by(f64::total_cmp);
            let (q1, q3) = (sorted[n / 4], sorted[3 * n / 4]);
            let width = q3 - q1;
            if !width.is_finite() {
                continue;
            }
            for ((i, _), v) in group.iter().zip(values) {
                let diff = (q1 - v).max(v - q3);
                if diff > 3. * width {
                    let score = if width == 0. { 4. } else { diff / width };
                    if scores[*i] == 0. {
                        out.push(*i);
                    }
                    scores[*i] = scores[*i].max(score);
                }
            }
        }
    }
    out.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    out
}

fn rare_rows(rows: &[Row]) -> Vec<usize> {
    let shapes: Vec<_> = rows
        .iter()
        .map(|r| {
            let text = r.text.as_ref();
            let prefix = if text.len() <= 120 {
                text
            } else if text.is_ascii() {
                &text[..120]
            } else {
                &text[..text.char_indices().nth(120).map_or(text.len(), |x| x.0)]
            };
            mask(prefix.trim())
        })
        .collect();
    let mut freqs = HashMap::new();
    for s in &shapes {
        *freqs.entry(s).or_insert(0) += 1;
    }
    if freqs.len() * 2 > rows.len() {
        return Vec::new();
    }
    let rare = shapes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.chars().count() >= 3 && freqs[s] <= 2)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    let mut picks = unusual(rows);
    picks.splice(picks.len().min(2)..picks.len().min(2), spread(&rare));
    picks
}

#[derive(Clone, Copy, Default)]
pub struct Mark {
    pub hit: Option<usize>,
    pub alert: Option<usize>,
    pub footer: bool,
    pub evidence: bool,
    severe: bool,
}
impl Mark {
    pub fn important(self) -> bool {
        self.hit.is_some() || self.alert.is_some() || self.footer
    }
}

pub struct Ranking {
    pub marks: Vec<Mark>,
    pub hits: usize,
    pub alerts: usize,
    pub diagnostic_log: bool,
    pub failure_evidence: bool,
    pub messages: usize,
    pub order: Vec<usize>,
}

fn neighbours(i: usize, d: usize, n: usize) -> impl Iterator<Item = usize> {
    [i.checked_sub(d), Some(i + d).filter(|&v| v < n)]
        .into_iter()
        .flatten()
}

pub fn rank(rows: &[Row], terms: &[String], context: usize, changed: bool) -> Ranking {
    let n = rows.len();
    let mut eligible = vec![terms.is_empty(); n];
    let (mut stop, mut hits, mut alerts) = (0, 0, 0);
    let mut marks = Vec::with_capacity(n);
    for (i, row) in rows.iter().enumerate() {
        let hit = query_offset(&row.text, terms);
        if hit.is_some() {
            hits += 1;
            let begin = stop.max(i.saturating_sub(context));
            stop = n.min((i + 1).saturating_add(context));
            eligible[begin..stop].fill(true);
        }
        let info = diagnostic(row);
        if info.is_some() {
            alerts += 1;
        }
        marks.push(Mark {
            hit,
            alert: info.map(|v| v.0),
            severe: info.is_some_and(|v| v.1),
            footer: false,
            evidence: false,
        });
    }
    let mut groups: [Vec<usize>; 10] = Default::default();
    let mut categories = HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        if !eligible[i] {
            continue;
        }
        let m = marks[i];
        let priority = if m.hit.is_some() {
            usize::from(m.alert.is_none())
        } else if m.alert.is_some() {
            if m.severe { 2 } else { 3 }
        } else if changed {
            4
        } else {
            continue;
        };
        let offset = m.hit.or(m.alert).unwrap_or(0);
        let text = row.text.as_ref();
        let start = text[..offset]
            .char_indices()
            .rev()
            .nth(7)
            .map_or(0, |p| p.0);
        let end = text[offset..]
            .char_indices()
            .nth(110)
            .map_or(text.len(), |p| p.0 + offset);
        let family = (
            priority,
            if changed { row.label.as_bytes()[0] } else { 0 },
            mask(&text[start..end]),
        );
        let bucket = priority + if categories.insert(family) { 0 } else { 5 };
        groups[bucket].push(i);
    }
    let footers = if terms.is_empty() && !changed {
        summaries(rows)
    } else {
        Vec::new()
    };
    for &i in &footers {
        marks[i].footer = true;
    }
    let groups = groups.map(|x| spread(&x));
    let diagnostic_log = !changed
        && terms.is_empty()
        && alerts > 0
        && rows
            .first()
            .is_some_and(|r| r.label.as_bytes().first().is_some_and(u8::is_ascii_digit));
    let mut queue = if diagnostic_log {
        crate::evidence::priorities(rows)
    } else {
        Vec::new()
    };
    let failure_evidence = !queue.is_empty();
    for &i in &queue {
        marks[i].evidence = true;
    }
    let messages = queue
        .iter()
        .filter(|&&i| rows[i].text.starts_with("E "))
        .count();
    queue.extend_from_slice(&groups[0]);
    queue.extend_from_slice(&groups[1]);
    if queue.is_empty() || !terms.is_empty() {
        queue.extend(groups[2].first());
    }
    queue.extend_from_slice(&footers);
    queue.extend_from_slice(&groups[2]);
    if context > 0 {
        for &i in &groups[2] {
            queue.extend(neighbours(i, 1, n).filter(|&k| marks[k].alert.is_some()));
        }
        for &i in &groups[2] {
            queue.extend(neighbours(i, 1, n));
        }
    }
    queue.extend_from_slice(&groups[3]);
    if changed {
        queue.extend_from_slice(&groups[4]);
    }
    if terms.is_empty() && n >= 12 {
        queue.extend(rare_rows(rows));
    }
    for group in &groups[5..8] {
        queue.extend_from_slice(group);
    }
    if n > 0 {
        queue.extend([0, n - 1]);
    }
    for group in &groups[8..] {
        queue.extend(group.iter().take(2));
    }
    for d in 1..=context.min(3) {
        for group in &groups[..4] {
            for &i in group {
                queue.extend(neighbours(i, d, n));
            }
        }
    }
    for group in &groups[8..] {
        queue.extend_from_slice(group);
    }
    queue.extend(spread(&(0..n).collect::<Vec<_>>()));
    let mut order = Vec::new();
    let mut decoration = Vec::new();
    let mut seen = vec![false; n];
    for i in queue {
        if seen[i] || !eligible[i] {
            continue;
        }
        seen[i] = true;
        if (alerts > 0 || !footers.is_empty())
            && !changed
            && terms.is_empty()
            && marks[i].alert.is_none()
        {
            let t = rows[i].text.trim();
            if t.is_empty() || t.len() >= 5 && t.trim_matches(['-', '=', '_', '*']).is_empty() {
                decoration.push(i);
                continue;
            }
        }
        order.push(i);
        if let Some(j) = rows[i].mate
            && !seen[j]
            && terms.is_empty()
        {
            order.push(j);
            seen[j] = true;
        }
    }
    order.extend(decoration);
    Ranking {
        marks,
        hits,
        alerts,
        diagnostic_log,
        failure_evidence,
        messages,
        order,
    }
}

#[cfg(test)]
mod tests {
    use super::{OUTCOME, possible_outcome, summaries};
    use crate::Row;
    use regex::Regex;

    #[test]
    fn zero_counts_do_not_move_a_colored_diagnostic() {
        for (marker, strong) in [("warning", false), ("error", true)] {
            let raw =
                format!("雪 \x1b[32m0\x1b[0m fai\x1b[1mled\x1b[0m Δ \x1b[31m{marker}\x1b[0m: text");
            let row = Row::new("1".into(), raw.as_str());
            assert_eq!(
                super::diagnostic(&row),
                Some((raw.find(marker).unwrap(), strong))
            );
        }
        for clean in [
            "# fail  0",
            "# FAIL\t0",
            "# fail 00",
            "0 \x1b[31merr\x1b[0mors",
        ] {
            assert_eq!(super::diagnostic(&Row::new("1".into(), clean)), None);
        }
        for real in [
            "# fail  2",
            "# fail 01",
            "# fail  0 error: disk",
            "errors: 0.1",
        ] {
            assert!(
                super::diagnostic(&Row::new("1".into(), real)).is_some_and(|(_, strong)| strong)
            );
        }
    }

    #[test]
    fn fast_summary_gate_keeps_the_supported_formats() {
        let pattern = Regex::new(OUTCOME).unwrap();
        for sample in [
            "=== 4 failed, 23 passed in 1.3s ===",
            "9 passed in 0.1s",
            "4 failed, 5 passed\tin 0.31s",
            "４ passed in 0.1s",
            "test result: ok. 8 passed; 0 failed; 1 ignored",
            "Tests run: 27, Failures: 6, Errors: 0",
            "Test Suites: 4 failed",
            "Tests: 42 total",
            "Test Files  2 passed",
            "Tests 14 skipped",
            "found 7 errors",
            "All checks passed!",
            "exited with code -2",
            "Process exited with code 0",
            "finished with exit code 127",
        ] {
            for s in [sample.to_owned(), sample.to_ascii_uppercase()] {
                assert!(pattern.is_match(&s), "{s}");
                assert!(possible_outcome(&s), "{s}");
                assert_eq!(summaries(&[Row::new("1".into(), s.as_str())]), [0], "{s}");
            }
        }
        let rows = ["RAN 26 TESTS IN 0.1S", "", "OK"].map(|s| Row::new("1".into(), s));
        assert_eq!(summaries(&rows), [2, 0]);
    }
}
