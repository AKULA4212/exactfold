//! Opt-in excerpts of diagnostics and test results. A match is a clue,
//! never a claim about whether a command passed. Only the child supplies
//! the exit status. Never drop an unknown failure just because of a warning.
use crate::{Row, budget, evidence, input::strip_ansi, ranges, rank, tokens};
use anyhow::Result;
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
        let Some((key, value)) = plain
            .trim()
            .strip_prefix("# ")
            .and_then(|s| s.split_once(' '))
        else {
            continue;
        };
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let slot = match key {
            "tests" => 0,
            "pass" => 1,
            "fail" => 2,
            _ => continue,
        };
        found[slot].get_or_insert(i);
    }
    let [Some(a), Some(b), Some(c)] = found else {
        return None;
    };
    (a < b && b < c).then_some([a, b, c])
}

fn select(lines: &[&str], failed: bool) -> Option<Evidence> {
    let rows: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(i, &line)| Row::new((i + 1).to_string(), line))
        .collect();
    let mut selected = vec![false; lines.len()];
    let mut strong = false;
    for (i, row) in rows.iter().enumerate() {
        if let Some((_, severe)) = rank::diagnostic(row) {
            // In particular, never accept a zero TAP count as the cause
            // of a failed child process.
            if strip_ansi(&row.text).trim() == "# fail 0" {
                continue;
            }
            selected[i] = true;
            strong |= severe;
        }
    }
    // Tracebacks, assertion operands, compiler locations and TAP fields
    // stay in the set even with zero lines of surrounding context.
    let priority = evidence::priorities(&rows);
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
            // The compiler parser already keeps qualified spans. An
            // unrelated line between an alert and an arrow breaks the link.
            if text.starts_with("-->") && !selected[i - 1] && !lines[i - 1].trim().is_empty() {
                continue;
            }
            selected[i] = DETAIL.is_match(text);
        }
    }
    for i in tap(lines)
        .into_iter()
        .flatten()
        .chain(rank::summaries(&rows))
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

fn spans(mask: &[bool], context: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::<(usize, usize)>::new();
    for (i, &hit) in mask.iter().enumerate() {
        if !hit {
            continue;
        }
        let start = i.saturating_sub(context);
        let end = (i + 1).saturating_add(context).min(mask.len());
        if let Some((_, prev)) = out.last_mut()
            && start <= *prev
        {
            *prev = end;
        } else {
            out.push((start, end));
        }
    }
    out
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
    if let Some(evidence) = select(&lines, status.is_some()) {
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
            let blocks = spans(&evidence.selected, radius);
            let kept = blocks.iter().map(|&(a, b)| b - a).sum::<usize>();
            if kept == lines.len() {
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
            ranges::append(&mut view, &lines, &blocks);
            if tokens::within(&view, whole.map_or(cap, |n| n.saturating_sub(1))).is_some() {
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
