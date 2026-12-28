//! Resolve a diagnostic or search location directly within one snapshot.
use crate::{
    budget, count,
    navigation::{Entry, Language},
    tokens,
};
use anyhow::{Context, Result, ensure};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    line: usize,
    column: Option<usize>,
}

impl FromStr for Position {
    type Err = &'static str;

    fn from_str(arg: &str) -> Result<Self, Self::Err> {
        const BAD: &str = "Use 1-based LINE or LINE:COLUMN";
        let number = |word: &str| {
            if word.starts_with('0') || !word.bytes().all(|c| c.is_ascii_digit()) {
                return Err(BAD);
            }
            word.parse::<usize>().map_err(|_| BAD)
        };
        let (line, column) = match arg.split_once(':') {
            Some((line, col)) => (line, Some(number(col)?)),
            None => (arg, None),
        };
        Ok(Self {
            line: number(line)?,
            column,
        })
    }
}

impl fmt::Display for Position {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}", self.line)?;
        if let Some(column) = self.column {
            write!(out, ":{column}")?;
        }
        Ok(())
    }
}

// Keep common computed properties like client[method]. Do not let an
// untrusted heading terminate the one-line receipt or forge another field.
fn short_name(name: &str) -> bool {
    if name.len() > 192 || name.contains('·') || name.chars().any(char::is_control) {
        return false;
    }
    let mut bracket = false;
    for c in name.chars() {
        match c {
            '[' if !bracket => bracket = true,
            ']' if bracket => bracket = false,
            '[' | ']' => return false,
            _ if bracket && !matches!(c, '.' | '$') && !unicode_ident::is_xid_continue(c) => {
                return false;
            }
            _ => {}
        }
    }
    !bracket
}

// Ask for the same scope as the bytes we can display. Python includes
// complete physical lines, including a trailing comment. Other grammars
// can have several definitions on one line. Only move a point across
// whitespace or a final semicolon, never across neighboring code.
fn focus(lang: Language, row: &str, a: usize, b: usize) -> (usize, usize) {
    if lang == Language::Python {
        return (0, row.len());
    }
    let head = row.len() - row.trim_start().len();
    let tail = row.trim_end();
    let content = tail.strip_suffix(';').unwrap_or(tail).trim_end();
    if head >= content.len() {
        (a, b)
    } else if a < head {
        (head, head + row[head..].chars().next().unwrap().len_utf8())
    } else if a >= content.len() {
        let start = content.char_indices().next_back().unwrap().0;
        (start, content.len())
    } else {
        (a, b)
    }
}

fn innermost(entries: &[Entry], start: usize, end: usize) -> Result<Option<&Entry>> {
    // A named definition wins. Otherwise prefer the whole it/test
    // case over a callback nested inside it, so assertions stay visible.
    let priority = |entry: &Entry| match entry.kind {
        "call"
            if matches!(
                entry.name.split('.').next(),
                Some("it" | "test" | "specify")
            ) =>
        {
            1
        }
        "call" => 0,
        _ => 2,
    };
    let mut found: Option<&Entry> = None;
    for entry in entries.iter().filter(|e| e.start < end && e.end > start) {
        if let Some(prev) = found {
            let inside = prev.start <= entry.start && prev.end >= entry.end;
            let outside = entry.start <= prev.start && entry.end >= prev.end;
            ensure!(
                inside || outside,
                "Multiple definitions share this line. Use --at LINE:COLUMN."
            );
            if priority(prev) > priority(entry) || (outside && priority(prev) == priority(entry)) {
                continue;
            }
        }
        found = Some(entry);
    }
    Ok(found)
}

struct Selection<'a> {
    source: &'a str,
    offsets: Vec<usize>,
    point: Position,
    target: usize,
    first: usize,
    last: usize,
    start: usize,
    end: usize,
    name: &'static str,
    title: String,
    label: String,
}

impl Position {
    pub fn render(
        self,
        lang: Language,
        s: &str,
        id: &str,
        budget: Option<usize>,
    ) -> Result<(&'static str, String)> {
        self.select(lang, s)?.render(id, budget)
    }

    fn select(self, lang: Language, s: &str) -> Result<Selection<'_>> {
        let mut offsets = vec![0];
        offsets.extend(s.match_indices('\n').map(|(i, _)| i + 1));
        if !s.ends_with('\n') && !s.is_empty() {
            offsets.push(s.len());
        }
        ensure!(self.line < offsets.len(), "Line outside the source");
        let (left, right) = (offsets[self.line - 1], offsets[self.line]);
        let (target, a, b) = if let Some(col) = self.column {
            let row = s[left..right].trim_end_matches(['\r', '\n']);
            let (i, c) = row.char_indices().nth(col - 1).context(
                "Column outside the line. Count Unicode scalars from 1, excluding the line ending.",
            )?;
            let (a, b) = focus(lang, row, i, i + c.len_utf8());
            (left + i, left + a, left + b)
        } else {
            (left, left, right)
        };

        let index = lang.index(s, &[], false, Some((a, b)))?;
        let name = lang.as_str();
        let (first, last, start, end, title, label) = match innermost(&index.entries, a, b)? {
            Some(e) => {
                let first = offsets.partition_point(|&p| p <= e.start);
                let last = offsets.partition_point(|&p| p < e.end);
                let lines = (offsets[first - 1], offsets[last]);
                let (start, end) = if lang == Language::Python {
                    lines
                } else {
                    e.clip(s, lines.0, lines.1)
                };
                let part = if (start, end) == lines {
                    ""
                } else {
                    " fragment"
                };
                // A long Markdown title can cost more than the selection itself.
                let label = if e.kind == "call" {
                    format!(" call {}", e.name)
                } else if short_name(&e.name) {
                    format!(" {}", e.name)
                } else {
                    String::new()
                };
                (
                    first,
                    last,
                    start,
                    end,
                    format!("{name} L{first}-{last}{part}"),
                    label,
                )
            }
            None => (
                self.line,
                self.line,
                left,
                right,
                format!("{name} line only"),
                String::new(),
            ),
        };
        ensure!(
            self.column.is_none() || (start..end).contains(&target),
            "Column not in the displayed definition. Read the source line instead."
        );
        Ok(Selection {
            source: s,
            offsets,
            point: self,
            target,
            first,
            last,
            start,
            end,
            name,
            title,
            label,
        })
    }
}

impl Selection<'_> {
    fn render(&self, id: &str, budget: Option<usize>) -> Result<(&'static str, String)> {
        let body = &self.source[self.start..self.end];
        let limit = budget.unwrap_or(usize::MAX);
        ensure!(limit >= budget::MIN, "Budget too small");
        let label = if self.label.len() <= limit / 6 || count(&self.label) <= limit / 6 {
            self.label.as_str()
        } else {
            ""
        };
        if budget.is_none() || !tokens::exceeds(body, limit) {
            let full = format!(
                "[{}{} · at {} · exactfold get {id}]\n{body}",
                self.title, self.label, self.point
            );
            if budget.is_none() || !tokens::exceeds(&full, limit) {
                return Ok(("position", full));
            }
            if !self.label.is_empty() {
                let plain = format!(
                    "[{} · at {} · exactfold get {id}]\n{body}",
                    self.title, self.point
                );
                if !tokens::exceeds(&plain, limit) {
                    return Ok(("position", plain));
                }
            }
        }
        let preview = self.preview(id, label, limit)?;
        Ok(("preview", preview))
    }

    // Only suggest ranges that restore the omitted bytes exactly. The first
    // or last line of a fragment may also contain an unrelated definition.
    fn remaining(&self, lo: usize, hi: usize) -> Option<String> {
        if self.start != self.offsets[self.first - 1] || self.end != self.offsets[self.last] {
            return None;
        }
        let block = |a: usize, b: usize| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}:{b}")
            }
        };
        match (lo > self.first, hi < self.last) {
            (true, true) => Some(format!(
                "{},{}",
                block(self.first, lo - 1),
                block(hi + 1, self.last)
            )),
            (true, false) => Some(block(self.first, lo - 1)),
            (false, true) => Some(block(hi + 1, self.last)),
            _ => None,
        }
    }

    fn preview(&self, id: &str, label: &str, limit: usize) -> Result<String> {
        let at = self.point.line;
        let window = |lo: usize, hi: usize| {
            let rows =
                &self.source[self.start.max(self.offsets[lo - 1])..self.end.min(self.offsets[hi])];
            if tokens::exceeds(rows, limit) {
                return None;
            }
            let point = self.point;
            let info = match self.remaining(lo, hi) {
                Some(rest) => format!("{}{label} · L{lo}-{hi} at {point} · rest {rest}", self.name),
                None => format!("{}{label} · L{lo}-{hi} at {point}", self.title),
            };
            let out = format!("[preview {info} · exactfold get {id}]\n{rows}");
            if !tokens::exceeds(&out, limit) {
                return Some(out);
            }
            if lo == hi {
                // Don't clip the requested row to pay for optional hints.
                let short = format!(
                    "[preview {} · L{lo}-{hi} at {point} · exactfold get {id}]\n{rows}",
                    self.title
                );
                if !tokens::exceeds(&short, limit) {
                    return Some(short);
                }
            }
            None
        };
        // Always include the requested row. Extend a contiguous excerpt around
        // it, without introducing gaps or changing indentation and line endings.
        if let Some(mut out) = window(at, at) {
            let mut radius = 0;
            let mut high = (at - self.first).max(self.last - at);
            let edges = |r| {
                (
                    at.saturating_sub(r).max(self.first),
                    (at + r).min(self.last),
                )
            };
            while radius < high {
                let mid = (radius + high).div_ceil(2);
                let (lo, hi) = edges(mid);
                if let Some(larger) = window(lo, hi) {
                    out = larger;
                    radius = mid;
                } else {
                    high = mid - 1;
                }
            }
            let (lo, hi) = edges(radius);
            // A pair of rows may be too costly even though one still fits.
            if lo > self.first
                && let Some(larger) = window(lo - 1, hi)
            {
                return Ok(larger);
            }
            if hi < self.last
                && let Some(larger) = window(lo, hi + 1)
            {
                return Ok(larger);
            }
            return Ok(out);
        }

        // Even a single line can be larger than the cap. The column refers
        // to the original row, not to the start of a minified definition.
        let row_start = self.start.max(self.offsets[at - 1]);
        let row =
            self.source[row_start..self.end.min(self.offsets[at])].trim_end_matches(['\r', '\n']);
        let pivot = if self.point.column.is_some() {
            // Clipping shrinks incomplete SGR sequences. A point inside
            // one could disappear even while adjacent text still fits.
            let i = self.target - row_start;
            ensure!(
                row.as_bytes().get(i) != Some(&0x1b) && crate::input::color_boundary(row, i),
                "Column in a terminal color code. Adjust the column or raise the budget."
            );
            self.source[row_start..self.target].chars().count()
        } else {
            0
        };
        let prefix = format!(
            "[preview {}{label} · clipped at {} · exactfold get {id}]\n",
            self.title, self.point
        );
        let part = budget::fragment(row, pivot, limit.saturating_sub(count(&prefix) + 1));
        let out = format!("{prefix}{part}\n");
        ensure!(
            !part.is_empty() && !tokens::exceeds(&out, limit),
            "Raise the budget to show this location"
        );
        Ok(out)
    }
}
