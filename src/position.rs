//! Resolve a diagnostic or search location directly within one snapshot.
use crate::{
    budget, count,
    navigation::{Entry, Language},
    tokens,
};
use anyhow::{Context, Result, ensure};
use std::{
    fmt::{self, Write as _},
    str::FromStr,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

fn line_offsets(s: &str) -> Vec<usize> {
    let mut offsets = vec![0];
    offsets.extend(s.match_indices('\n').map(|(i, _)| i + 1));
    if !s.ends_with('\n') && !s.is_empty() {
        offsets.push(s.len());
    }
    offsets
}

struct Selection<'a> {
    source: &'a str,
    offsets: &'a [usize],
    line_only: bool,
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
        let offsets = line_offsets(s);
        let (target, a, b) = self.locate(lang, s, &offsets)?;
        let index = lang.index(s, &[], false, Some(&[(a, b)]))?;
        let entry = innermost(&index.entries, a, b)?;
        self.select(lang, s, &offsets, target, entry)?
            .render(id, budget)
    }

    fn locate(self, lang: Language, s: &str, offsets: &[usize]) -> Result<(usize, usize, usize)> {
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

        Ok((target, a, b))
    }

    fn select<'a>(
        self,
        lang: Language,
        s: &'a str,
        offsets: &'a [usize],
        target: usize,
        entry: Option<&Entry>,
    ) -> Result<Selection<'a>> {
        let name = lang.as_str();
        let (first, last, start, end, title, label) = match entry {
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
                offsets[self.line - 1],
                offsets[self.line],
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
            line_only: entry.is_none(),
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

const MAX_POINTS: usize = 64;

/// Keep the original argument order for cost modeling. Coordinate validation
/// and rendering share one source snapshot regardless of the number of points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Positions(Vec<Position>);

impl FromStr for Positions {
    type Err = &'static str;

    fn from_str(arg: &str) -> Result<Self, Self::Err> {
        let mut points = Vec::new();
        for word in arg.split(',') {
            if points.len() == MAX_POINTS {
                return Err("Use at most 64 comma-separated locations");
            }
            points.push(word.parse()?);
        }
        Ok(Self(points))
    }
}

impl fmt::Display for Positions {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, point) in self.0.iter().enumerate() {
            if i > 0 {
                out.write_str(",")?;
            }
            point.fmt(out)?;
        }
        Ok(())
    }
}

type Span = (usize, usize);

// Byte intervals, not line numbers: two unrelated methods can share a row.
fn union(mut spans: Vec<Span>, join_at: impl Fn(usize) -> bool) -> Vec<Span> {
    spans.sort_unstable();
    let mut out = Vec::<Span>::with_capacity(spans.len());
    for (a, b) in spans {
        if let Some(last) = out.last_mut()
            && (a < last.1 || (a == last.1 && join_at(a)))
        {
            last.1 = last.1.max(b);
        } else {
            out.push((a, b));
        }
    }
    out
}

fn windows(points: &[Selection<'_>], full: &[Span], radius: usize) -> Vec<Span> {
    union(
        points
            .iter()
            .map(|p| {
                let row = p.point.line;
                let lo = row.saturating_sub(radius).max(p.first);
                let hi = row.saturating_add(radius).min(p.last);
                (p.start.max(p.offsets[lo - 1]), p.end.min(p.offsets[hi]))
            })
            .collect(),
        // Adjacent target rows in one scope need a single label. Keep
        // independent scopes separate, even when they touch on the same row.
        |a| full.binary_search_by_key(&a, |&(start, _)| start).is_err(),
    )
}

// Subtract the shown bytes before converting gaps back to line ranges.
// A partial edge cannot be recovered with a line selector. Avoid hints that
// would pull unrelated code into a subsequent get or exceed its range limit.
fn remainder(full: &[Span], shown: &[Span], offsets: &[usize]) -> Option<String> {
    let mut gaps = Vec::<Span>::new();
    let mut gap = |from: usize, to: usize| {
        if from < to {
            if let Some(last) = gaps.last_mut()
                && last.1 == from
            {
                last.1 = to;
            } else {
                gaps.push((from, to));
            }
        }
    };
    let mut visible = shown.iter().copied().peekable();
    for &(start, end) in full {
        let mut cursor = start;
        while let Some((a, b)) = visible.next_if(|&(a, _)| a < end) {
            gap(cursor, a);
            cursor = b;
        }
        gap(cursor, end);
    }
    if gaps.is_empty() || gaps.len() > MAX_POINTS {
        return None;
    }
    let mut rest = String::new();
    for (from, to) in gaps {
        let first = offsets.binary_search(&from).ok()? + 1;
        let last = offsets.binary_search(&to).ok()?;
        if !rest.is_empty() {
            rest.push(',');
        }
        write!(rest, "{first}").ok()?;
        if first != last {
            write!(rest, ":{last}").ok()?;
        }
    }
    Some(rest)
}

impl Positions {
    pub fn render(
        &self,
        lang: Language,
        s: &str,
        id: &str,
        budget: Option<usize>,
    ) -> Result<(&'static str, String)> {
        if self.0.len() == 1 {
            return self.0[0].render(lang, s, id, budget);
        }
        let mut coords = self.clone();
        coords.0.sort_unstable();
        coords.0.dedup();
        if coords.0.len() == 1 {
            return coords.0[0].render(lang, s, id, budget);
        }
        let offsets = line_offsets(s);
        let queries = coords
            .0
            .iter()
            .map(|&point| {
                point
                    .locate(lang, s, &offsets)
                    .with_context(|| format!("Invalid location {point}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let focus = union(queries.iter().map(|&(_, a, b)| (a, b)).collect(), |_| true);
        let index = lang.index(s, &[], false, Some(&focus))?;
        let mut points = Vec::with_capacity(queries.len());
        for (&point, (target, a, b)) in coords.0.iter().zip(queries) {
            let entry = innermost(&index.entries, a, b)
                .with_context(|| format!("Ambiguous location {point}. Use --at LINE:COLUMN."))?;
            points.push(point.select(lang, s, &offsets, target, entry)?);
        }
        let limit = budget.unwrap_or(usize::MAX);
        ensure!(limit >= budget::MIN, "Budget too small");
        let name = lang.as_str();
        let full = union(points.iter().map(|p| (p.start, p.end)).collect(), |_| false);
        let locations = format!("at {coords}");
        let compact = format!("{} locations", points.len());
        let display = |blocks: &[Span], preview: bool, rest: Option<&str>| {
            let mut rows = String::new();
            for &(a, b) in blocks {
                let body = &s[a..b];
                if budget.is_some() && tokens::exceeds(body, limit) {
                    return None;
                }
                let first = offsets.partition_point(|&v| v <= a);
                let last = offsets.partition_point(|&v| v < b);
                if !rows.is_empty() && !rows.ends_with('\n') {
                    rows.push('\n');
                }
                rows.push('[');
                crate::ranges::span(&mut rows, first - 1, last);
                if a != offsets[first - 1] || b != offsets[last] {
                    rows.push_str(" fragment");
                } else if first == last && points.iter().any(|p| p.line_only && p.first == first) {
                    rows.push_str(" line only");
                }
                rows.push_str("]\n");
                rows.push_str(body);
            }
            let prefix = if preview { "preview " } else { "" };
            let hint = rest.map(|r| format!(" · rest {r}")).unwrap_or_default();
            for label in [&locations, &compact] {
                let out = format!("[{prefix}{name} · {label}{hint} · exactfold get {id}]\n{rows}");
                if budget.is_none() || !tokens::exceeds(&out, limit) {
                    return Some(out);
                }
            }
            None
        };
        if let Some(out) = display(&full, false, None) {
            return Ok(("position", out));
        }
        // Every point gets its requested row before any point gets context.
        // Never skip an expensive location or clip between two columns.
        let center = windows(&points, &full, 0);
        let rest = remainder(&full, &center, &offsets);
        // A single N| prefix per row is cheaper for scattered targets.
        // Never number a partial source row as though it were complete.
        let requested = |rest: Option<&str>| {
            let hint = rest.map(|r| format!(" · rest {r}")).unwrap_or_default();
            let mut out = format!("[preview {name} · {compact}{hint} · exactfold get {id}]\n");
            for &(a, b) in &center {
                let first = offsets.binary_search(&a).ok()? + 1;
                offsets.binary_search(&b).ok()?;
                if tokens::exceeds(&s[a..b], limit) {
                    return None;
                }
                for (i, row) in s[a..b].split_inclusive('\n').enumerate() {
                    write!(out, "{}|{row}", first + i).ok()?;
                }
            }
            (!tokens::exceeds(&out, limit)).then_some(out)
        };
        let preferred = rest
            .as_deref()
            .and_then(|r| display(&center, true, Some(r)).or_else(|| requested(Some(r))));
        let mut hints = preferred.is_some();
        let mut out = preferred
            .or_else(|| display(&center, true, None))
            .or_else(|| requested(None))
            .context("Raise the budget or split --at to show every location")?;
        let mut low = 0;
        let mut high = points
            .iter()
            .map(|p| (p.point.line - p.first).max(p.last - p.point.line))
            .max()
            .unwrap();
        while low < high {
            let mid = (low + high).div_ceil(2);
            let visible = windows(&points, &full, mid);
            // As windows merge, the remaining ranges can get shorter.
            // Try the hint again, even if it did not fit around the center.
            let rest = remainder(&full, &visible, &offsets);
            let better = rest
                .as_deref()
                .and_then(|r| display(&visible, true, Some(r)));
            if better.is_some() {
                hints = true;
            }
            if let Some(view) = better.or_else(|| {
                if hints {
                    None
                } else {
                    display(&visible, true, None)
                }
            }) {
                low = mid;
                out = view;
            } else {
                high = mid - 1;
            }
        }
        Ok(("preview", out))
    }
}
