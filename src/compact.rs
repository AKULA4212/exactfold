//! Self-contained views with explicit, local substitution rules.
//!
//! The input is never edited. These are candidates, so even the legend and
//! recovery ID have to earn their space in the final token comparison.
use crate::{count, quote, text};
use aho_corasick::{AhoCorasickBuilder, MatchKind};
use std::collections::HashMap;
use std::fmt::Write as _;

const PREFIXES: usize = 8192;
const ALIASES: [&str; 8] = ["@A/", "@B/", "@C/", "@D/", "@E/", "@F/", "@G/", "@H/"];

/// Keep an explicit legend for a few long paths shared by *different* rows.
/// Avoid replacing text on diagnostic lines, even when they share a path.
/// Alias tokens have a fixed width and must not occur in the original text.
pub fn paths(s: &str) -> Option<String> {
    if s.len() < 160 || !s.contains('/') || s.matches('/').take(6).count() < 6 {
        return None;
    }
    let mut freq = HashMap::<&str, usize>::new();
    let mut work = 0;
    for chunk in s.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '<'
                    | '>'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '('
                    | ')'
                    | ','
                    | '|'
                    | '='
                    | ';'
                    | '\\'
                    | '?'
            )
    }) {
        if chunk.len() < 14 || !chunk.contains('/') {
            continue;
        }
        let path = if chunk.starts_with("https://") || chunk.starts_with("http://") {
            chunk
        } else {
            // rg:102:/workspace/directory/file:line
            let i = chunk.find('/')?;
            let start = chunk[..i].rfind(':').map_or(0, |j| j + 1);
            &chunk[start..]
        };
        let mut depth = 0;
        for (i, _) in path.match_indices('/').take(32) {
            if i > 512 {
                break;
            }
            if i == 0 || path.as_bytes()[i - 1] == b'/' {
                continue;
            }
            depth += 1;
            if i < 13 || depth < 2 {
                continue;
            }
            // Bound total hashing even on constructed inputs with deep paths.
            work += i + 1;
            if work > 8 * 1024 * 1024 || freq.len() >= PREFIXES {
                return None;
            }
            *freq.entry(&path[..=i]).or_default() += 1;
        }
    }
    let mut candidates: Vec<_> = freq
        .into_iter()
        .filter(|&(_, n)| n >= 3)
        .map(|(p, n)| ((p.len() - 3) * (n - 1), p, n))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_unstable_by(|a, b| b.cmp(a));
    candidates.truncate(48);
    for (score, prefix, occurrences) in &mut candidates {
        let n = count(prefix);
        *score = (n.saturating_sub(2) * *occurrences).saturating_sub(n + 7);
    }
    candidates.sort_unstable_by(|a, b| b.cmp(a));

    let mut paths: Vec<&str> = Vec::new();
    let mut aliases = Vec::new();
    let mut available = ALIASES.iter().copied().filter(|a| !s.contains(a));
    for (score, prefix, _) in candidates {
        if score < 6 || paths.len() == 4 {
            break;
        }
        if paths
            .iter()
            .any(|q| q.contains(prefix) || prefix.contains(q))
        {
            continue;
        }
        let Some(alias) = available.next() else { break };
        paths.push(prefix);
        aliases.push(alias);
    }
    if paths.is_empty() {
        return None;
    }
    let matcher = AhoCorasickBuilder::new()
        .match_kind(MatchKind::LeftmostLongest)
        .build(&paths)
        .ok()?;
    let mut body = String::new();
    let mut used = [0_usize; 4];
    for line in s.split_inclusive('\n') {
        if !line.contains('/') || text::critical(line).is_some() {
            body.push_str(line);
            continue;
        }
        let mut end = 0;
        for mat in matcher.find_iter(line) {
            let k = mat.pattern().as_usize();
            body.push_str(&line[end..mat.start()]);
            body.push_str(aliases[k]);
            used[k] += 1;
            end = mat.end();
        }
        body.push_str(&line[end..]);
    }
    if used.iter().sum::<usize>() < 3 {
        return None;
    }
    let mut out = String::new();
    for (i, (name, value)) in aliases.iter().zip(paths).enumerate() {
        if used[i] != 0 {
            writeln!(out, "{name} = {}", quote(value)).unwrap();
        }
    }
    out.push_str("--\n");
    out.push_str(&body);
    (out.len() < s.len()).then_some(out)
}

#[derive(Clone, Copy)]
enum Field<'a> {
    Fixed(&'a str),
    Integer { start: i64, step: i64, width: usize },
}

impl<'a> Field<'a> {
    fn from_pair(first: &'a str, second: &str) -> Option<Self> {
        if first == second {
            return Some(Self::Fixed(first));
        }
        // Reject signs on zero and unconventional spellings. Only decimal
        // integers with an exactly verified display format can be generated.
        let start = first.parse::<i64>().ok()?;
        let step = second.parse::<i64>().ok()?.checked_sub(start)?;
        if step == 0 {
            return None;
        }
        let width = if first.trim_start_matches('-').starts_with('0') && first.len() > 1 {
            first.len()
        } else {
            0
        };
        let field = Self::Integer { start, step, width };
        (field.matches(0, first) && field.matches(1, second)).then_some(field)
    }

    fn matches(self, i: usize, actual: &str) -> bool {
        match self {
            Self::Fixed(value) => actual == value,
            Self::Integer { start, step, width } => {
                let Some(v) = step
                    .checked_mul(i as i64)
                    .and_then(|d| start.checked_add(d))
                else {
                    return false;
                };
                // Match Rust's zero padding without allocating a temporary
                // decimal string for each cell. The sign counts toward width.
                let digits = v
                    .unsigned_abs()
                    .checked_ilog10()
                    .map_or(1, |n| n as usize + 1);
                actual.len() == width.max(digits + usize::from(v < 0))
                    && actual.starts_with('-') == (v < 0)
                    && !actual.starts_with('+')
                    && actual.parse::<i64>() == Ok(v)
            }
        }
    }
}

/// Build both views during the same number scan. Copy untouched input only
/// if the candidate actually shortens at least one group.
#[derive(Default)]
struct Edits {
    out: String,
    copied: usize,
}

impl Edits {
    fn replace(&mut self, s: &str, start: usize, end: usize, replacement: &str) {
        self.out.push_str(&s[self.copied..start]);
        self.out.push_str(replacement);
        self.copied = end;
    }
    fn finish(mut self, s: &str) -> Option<String> {
        if self.copied == 0 {
            return None;
        }
        self.out.push_str(&s[self.copied..]);
        Some(self.out)
    }
}

fn combine(s: &str, shape: &[&str], rows: &[Vec<&str>], offsets: &[usize], out: &mut Edits) {
    let mut i = 0;
    let mut fields = Vec::with_capacity(rows[0].len());
    while i + 6 <= rows.len() {
        fields.clear();
        let mut varies = false;
        for (&a, &b) in rows[i].iter().zip(&rows[i + 1]) {
            let Some(field) = Field::from_pair(a, b) else {
                break;
            };
            let j = fields.len();
            // The sixth row must match before this can pay off. This is a
            // cheap early rejection for oscillating fields such as worker IDs.
            if !field.matches(5, rows[i + 5][j]) {
                break;
            }
            varies |= matches!(field, Field::Integer { .. });
            fields.push(field);
        }
        if !varies || fields.len() != rows[i].len() {
            i += 1;
            continue;
        }
        let mut end = i + 2;
        while end < rows.len()
            && fields
                .iter()
                .zip(&rows[end])
                .all(|(field, &data)| field.matches(end - i, data))
        {
            end += 1;
        }
        if end - i < 6 {
            i += 1;
            continue;
        }
        let mut section = format!("[{} lines", end - i);
        for (j, field) in fields.iter().enumerate() {
            if let Field::Integer { step, .. } = field {
                write!(
                    section,
                    " · #{}={}..{} step {step:+}",
                    j + 1,
                    rows[i][j],
                    rows[end - 1][j]
                )
                .unwrap();
            }
        }
        section.push_str("]\n");
        section.push_str(shape[0]);
        for (j, field) in fields.iter().enumerate() {
            match field {
                Field::Fixed(text) => section.push_str(text),
                Field::Integer { .. } => write!(section, "#{}", j + 1).unwrap(),
            }
            section.push_str(shape[j + 1]);
        }
        let raw = &s[offsets[i]..offsets[end]];
        if section.len() < raw.len() && crate::tokens::exceeds(raw, count(&section)) {
            out.replace(s, offsets[i], offsets[end], &section);
        }
        i = end;
    }
}

/// Compress only exact arithmetic progressions. A row outside the sequence
/// always ends that sequence. Preserve constant spellings and line endings.
pub fn series(s: &str) -> Option<String> {
    number_views(s, false, true).1
}

pub(crate) fn number_views(
    s: &str,
    table: bool,
    progression: bool,
) -> (Option<String>, Option<String>) {
    if (!table && !progression) || !s.bytes().any(|b| b.is_ascii_digit()) {
        return (None, None);
    }
    let mut shape = Vec::new();
    let mut values = Vec::new();
    let mut offsets = vec![0];
    let mut end = 0;
    let (mut charts, mut series) = (Edits::default(), Edits::default());
    let (mut chart_start, mut series_start) = (None, None);
    for line in s.split_inclusive('\n').chain(std::iter::once("")) {
        let mut can_series = progression
            && line.len() <= 2048
            && line.ends_with('\n')
            && !line.trim_end_matches("\r\n").contains('\r');
        let mut can_table = table
            && line.len() >= 16
            && (16..=2048).contains(&line.chars().count())
            && !line.contains("\r\r");
        let (next, row) = if (can_series || can_table) && !line.contains(['#', '\x1b']) {
            text::numbers(line)
                .filter(|_| text::critical(line).is_none())
                .unwrap_or_default()
        } else {
            (Vec::new(), Vec::new())
        };
        can_series &= !row.is_empty();
        can_table = can_table
            && !row.is_empty()
            && next.iter().map(|x| x.chars().count()).sum::<usize>() >= 12;
        let different = next != shape || values.len() >= 100_000;
        if (different || !can_table)
            && let Some(from) = chart_start.take()
            && let Some(view) = text::numeric_group(&shape, &values[from..])
            && view.chars().count() < s[offsets[from]..end].chars().count()
        {
            charts.replace(s, offsets[from], end, &view);
        }
        if (different || !can_series)
            && let Some(from) = series_start.take()
            && values.len() - from >= 6
        {
            combine(s, &shape, &values[from..], &offsets[from..], &mut series);
        }
        if different {
            shape = next;
            values.clear();
            offsets.clear();
            offsets.push(end);
        }
        if can_table {
            chart_start.get_or_insert(values.len());
        }
        if can_series {
            series_start.get_or_insert(values.len());
        }
        end += line.len();
        if !row.is_empty() {
            values.push(row);
            offsets.push(end);
        }
    }
    (charts.finish(s), series.finish(s))
}
