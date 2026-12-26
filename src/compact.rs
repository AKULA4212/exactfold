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
                format!("{v:0width$}") == actual
            }
        }
    }
}

type Parts<'a> = (Vec<&'a str>, Vec<&'a str>);

fn parts(row: &str) -> Option<Parts<'_>> {
    if row.len() > 2048
        || !row.ends_with('\n')
        || row.contains(['#', '\x1b'])
        || row.trim_end_matches("\r\n").contains('\r')
        || !row.bytes().any(|b| b.is_ascii_digit())
        || text::critical(row).is_some()
    {
        return None;
    }
    text::numbers(row)
}

fn combine(shape: &[&str], rows: &[Vec<&str>], out: &mut String) {
    let literal = |row: &[&str], out: &mut String| {
        out.push_str(shape[0]);
        for (i, num) in row.iter().enumerate() {
            out.push_str(num);
            out.push_str(shape[i + 1]);
        }
    };
    let mut i = 0;
    while i + 6 <= rows.len() {
        let fields = rows[i]
            .iter()
            .zip(&rows[i + 1])
            .map(|(&a, &b)| Field::from_pair(a, b))
            .collect::<Option<Vec<_>>>();
        let Some(fields) = fields.filter(|f| f.iter().any(|x| matches!(x, Field::Integer { .. })))
        else {
            literal(&rows[i], out);
            i += 1;
            continue;
        };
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
            literal(&rows[i], out);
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
        let previous = out.len();
        for row in &rows[i..end] {
            literal(row, out);
        }
        if section.len() < out.len() - previous && count(&section) < count(&out[previous..]) {
            out.truncate(previous);
            out.push_str(&section);
        }
        i = end;
    }
    for row in &rows[i..] {
        literal(row, out);
    }
}

/// Compress only exact arithmetic progressions. A row outside the sequence
/// always ends that sequence. Preserve constant spellings and line endings.
pub fn series(s: &str) -> Option<String> {
    if !s.bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut out = String::new();
    let mut shape = Vec::new();
    let mut rows = Vec::new();
    let (mut begin, mut end) = (0, 0);
    for line in s.split_inclusive('\n').chain(std::iter::once("")) {
        let (next, row) = parts(line).unwrap_or_default();
        if shape != next || rows.len() == 100_000 {
            if rows.len() >= 6 {
                combine(&shape, &rows, &mut out);
            } else {
                out.push_str(&s[begin..end]);
            }
            begin = end;
            rows.clear();
            shape = next;
        }
        if !row.is_empty() {
            rows.push(row);
        }
        end += line.len();
    }
    out.push_str(&s[begin..end]);
    (out.len() < s.len()).then_some(out)
}
