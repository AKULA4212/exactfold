//! Opt-in excerpts of diagnostics and test results. A match is a clue,
//! never a claim about whether a command passed. Only the child supplies
//! the exit status. Never drop an unknown failure just because of a warning.
use crate::{Row, budget, evidence, input::strip_ansi, ranges, rank, tokens};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::sync::LazyLock;

struct Evidence {
    selected: Vec<bool>,
    title: &'static str,
}

// A clean TAP footer is meaningful as a group. Require all three
// counters before displaying it in place of the complete log.
fn tap(lines: &[&str]) -> Option<[usize; 3]> {
    let mut found = [None; 3];
    for (i, &row) in lines.iter().enumerate().rev().take(32) {
        let plain = strip_ansi(row);
        let Some((key, _)) = rank::tap_count(&plain) else {
            continue;
        };
        let Some(slot) = ["tests", "pass", "fail"]
            .iter()
            .position(|field| key.eq_ignore_ascii_case(field))
        else {
            continue;
        };
        found[slot].get_or_insert(i);
    }
    let [Some(a), Some(b), Some(c)] = found else {
        return None;
    };
    (a < b && b < c).then_some([a, b, c])
}

fn numbered<'a>(lines: &[&'a str]) -> Vec<Row<'a>> {
    lines
        .iter()
        .enumerate()
        .map(|(i, &line)| Row::new((i + 1).to_string(), line))
        .collect()
}

fn select(lines: &[&str], rows: &[Row], failed: bool) -> Option<Evidence> {
    let mut selected = vec![false; lines.len()];
    let mut strong = false;
    for (i, row) in rows.iter().enumerate() {
        if let Some((_, severe)) = rank::diagnostic(row) {
            selected[i] = true;
            strong |= severe;
        }
    }
    // Tracebacks, assertion operands, compiler locations and TAP fields
    // stay in the set even with zero lines of surrounding context.
    let priority = evidence::priorities(rows);
    if failed && !strong && priority.is_empty() {
        return None;
    }
    for i in priority {
        selected[i] = true;
    }
    let possible = selected.contains(&true);
    if possible {
        // Explicit detail fields and file locations are useful even at
        // -C 0. Check only a bounded distance from each original signal.
        static DETAIL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r"(?i-u)^(?:(?u:[^ \t:\r\n]+):\d+(?::\d+)?:|-->|",
                r"(?:actual|expected|received|left|right|got|want|reason|location|cause|note|help|hint)\b[ :=])"
            )).unwrap()
        });
        for i in (1..lines.len()).rev() {
            if selected[i] || !selected[i.saturating_sub(2)..i].contains(&true) {
                continue;
            }
            let plain = strip_ansi(lines[i]);
            let text = plain.trim_start();
            // Structured compiler and lint reports already include their
            // spans and fixes. Do not bridge unrelated output to reach
            // an unqualified location or a standalone help message.
            if (text.starts_with("-->") || text.starts_with("help:"))
                && !selected[i - 1]
                && !lines[i - 1].trim().is_empty()
            {
                continue;
            }
            if DETAIL.is_match(text) {
                let prior = strip_ansi(lines[i - 1]);
                selected[i] = !crate::toolchains::test_boundary(prior.trim());
            }
        }
    }
    for i in tap(lines)
        .into_iter()
        .flatten()
        .chain(rank::summaries(rows))
    {
        selected[i] = true;
    }
    if !selected.contains(&true) {
        return None;
    }
    // Many runners add a final status or a second message after the trace.
    if let Some(i) = lines.iter().rposition(|row| !row.trim().is_empty()) {
        selected[i] = true;
    }
    Some(Evidence {
        selected,
        title: if possible { "issues" } else { "summary" },
    })
}

/// In a tight evidence-only view, keep the first literal at its exact
/// coordinate. A nearby byte-identical line can point directly at it.
/// Never reorder messages, chain references, or cite a previous reply.
/// All literals, including strings such as "L3=L1", get a numeric prefix.
fn cited(
    head: &str,
    lines: &[&str],
    blocks: &[(usize, usize)],
    kept: usize,
    cap: usize,
) -> Option<String> {
    use std::fmt::Write;
    const WINDOW: usize = 32;
    if kept < 2 || kept > cap {
        return None;
    }
    let mut anchors = [None; WINDOW];
    let mut out = format!("{} · Lx=Ly identical lines]\n", head.strip_suffix("]\n")?);
    let mut any = false;
    for (row, index) in blocks.iter().flat_map(|&(a, b)| a..b).enumerate() {
        let line = lines[index];
        let pos = out.len();
        let eligible = line.len() >= 20;
        let slot = row % WINDOW;
        if eligible
            && let Some(&(n, _, _)) = anchors
                .iter()
                .flatten()
                .find(|&&(_, at, text)| pos - at <= 4096 && line == text)
        {
            writeln!(out, "L{}=L{n}", index + 1).unwrap();
            anchors[slot] = None;
            any = true;
        } else {
            write!(out, "{}|{line}", index + 1).unwrap();
            anchors[slot] = eligible.then_some((index + 1, pos, line));
        }
    }
    (any && !tokens::exceeds(&out, cap)).then_some(out)
}

/// Try complete evidence with the requested context first. Only an explicit
/// budget permits a partial preview. The fallback covers the *original*
/// lines, so its counts and coordinates refer to the unfiltered source.
pub fn render(
    s: &str,
    id: &str,
    context: usize,
    limit: Option<usize>,
    receipt: bool,
    status: Option<&str>,
) -> Result<(&'static str, String)> {
    let tail = if receipt {
        format!(" · exactfold get {id}")
    } else {
        String::new()
    };
    let label = status.unwrap_or("full");
    let full = if receipt {
        format!("[{label}{tail}]\n{s}")
    } else {
        s.to_owned()
    };
    let cap = limit.unwrap_or(usize::MAX);
    let whole = tokens::within(&full, cap);
    let lines = crate::lines(s);
    if let Some(evidence) = select(&lines, &numbered(&lines), status.is_some()) {
        let prefix = status.map_or(String::new(), |v| format!("{v} · "));
        let mut radii = vec![context];
        // Under a hard cap, spare context can give way before evidence does.
        if whole.is_none() {
            if context > 1 {
                radii.push(1);
            }
            if context > 0 {
                radii.push(0);
            }
        }
        for radius in radii {
            let blocks = ranges::spans(&evidence.selected, radius);
            let kept = blocks.iter().map(|&(a, b)| b - a).sum::<usize>();
            if kept == lines.len() && (whole.is_some() || radius > 0) {
                continue;
            }
            let reduced = if radius == context {
                String::new()
            } else {
                format!(" · -C {radius}")
            };
            let mut view = format!(
                "[{prefix}{} {kept}/{} lines{reduced}{tail}]\n",
                evidence.title,
                lines.len()
            );
            let header = view.len();
            if radius == 0 && whole.is_none() {
                ranges::compact(&mut view, &lines, &blocks);
            } else {
                ranges::append(&mut view, &lines, &blocks);
            }
            if tokens::within(&view, whole.map_or(cap, |n| n.saturating_sub(1))).is_some() {
                return Ok(("issues", view));
            }
            if radius == 0
                && whole.is_none()
                && let Some(view) = cited(&view[..header], &lines, &blocks, kept, cap)
            {
                return Ok(("issues", view));
            }
        }
    }
    if whole.is_some() {
        return Ok(("issues/full", full));
    }
    let view = budget::preview(
        s,
        id,
        cap,
        budget::Options {
            note: status.unwrap_or_default(),
            context,
            structured: false,
            ..Default::default()
        },
    )?;
    Ok(("issues/preview", view))
}

/// A stateless second read of a saved log. Compare with a standard issue
/// preview under this build, previous cap and context. Retain all recognized
/// evidence except rows that were guaranteed to be present in full. An
/// explicit new cap can preview that remainder with the original coordinates.
pub fn after_preview(
    s: &str,
    id: &str,
    previous: usize,
    context: usize,
    limit: Option<usize>,
) -> Result<(&'static str, String)> {
    checked_after_preview(s, id, previous, context, limit, |_, _| Ok(true))
}

/// A command-line follow-up accepts only a matching delivered issue preview.
pub fn checked_after_preview(
    s: &str,
    id: &str,
    previous: usize,
    context: usize,
    limit: Option<usize>,
    confirm: impl FnMut(&str, bool) -> Result<bool>,
) -> Result<(&'static str, String)> {
    ensure!(
        limit.is_none_or(|n| n >= budget::MIN),
        "Budget must be at least {}",
        budget::MIN
    );
    let lines = crate::lines(s);
    let rows = numbered(&lines);
    // Only a positively identified ordinary preview may use a warning
    // or a success summary as its sole signal. If the same log has also
    // been seen on failure, keep the stricter interpretation.
    let (covered, failed) = budget::covered(&rows, id, previous, context, confirm)?;
    let mut evidence = select(&lines, &rows, failed).with_context(|| {
        format!("No reliable issue selection. Inspect the original with exactfold get {id}")
    })?;
    let total = evidence.selected.iter().filter(|&&b| b).count();
    for (hit, seen) in evidence.selected.iter_mut().zip(covered) {
        *hit &= !seen;
    }
    let left = evidence.selected.iter().filter(|&&b| b).count();
    let note = format!("issues after {previous} -C {context}");
    let mut out = format!("[{note} · {left}/{total} evidence lines]\n");
    let header = out.len();
    let blocks = ranges::spans(&evidence.selected, 0);
    ranges::compact(&mut out, &lines, &blocks);
    let ceiling = limit.unwrap_or(usize::MAX);
    let whole = tokens::within(&out, ceiling);
    // If the literal evidence already fits, require the ordinary savings
    // threshold before introducing a second notation.
    let target = whole.map_or(ceiling, |n| n.saturating_sub(36.max(n.div_ceil(10))));
    if let Some(view) = cited(&out[..header], &lines, &blocks, left, target) {
        return Ok(("issues/remainder", view));
    }
    if let Some(cap) = limit
        && whole.is_none()
    {
        let remaining: Vec<_> = rows
            .into_iter()
            .zip(evidence.selected)
            .filter_map(|(r, keep)| keep.then_some(r))
            .collect();
        let opts = budget::Options {
            context: 0,
            structured: false,
            ..Default::default()
        };
        out = budget::excerpt(&remaining, id, cap, &note, &opts)?;
        ensure!(!tokens::exceeds(&out, cap), "Budget exceeded");
        return Ok(("issues/remainder-preview", out));
    }
    Ok(("issues/remainder", out))
}
