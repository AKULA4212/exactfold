//! Prefer concrete failure evidence in opt-in previews. The planner emits
//! only indices into the original rows. It never writes a diagnosis.
use crate::Row;
use aho_corasick::AhoCorasick;
use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

/// Keep offsets stable when a success counter precedes a real failure.
pub fn without_empty_counts(s: &str) -> Cow<'_, str> {
    if !s.contains('0') && !s.contains("no ") && !s.contains("No ") && !s.contains("NO ") {
        return Cow::Borrowed(s);
    }
    static ZERO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i-u)\b(?:(?:0|no)[ \t]+(?:errors?|failures?|failed|exceptions?|warnings?|timeouts?)",
        r"|(?:errors?|failures?|failed|exceptions?|warnings?|timeouts?)[ \t]*[:=][ \t]*0)\b"
    )).unwrap()
    });
    ZERO.replace_all(s, |m: &regex::Captures<'_>| {
        let at = m.get(0).unwrap();
        let before = &s[..at.start()];
        let after = &s[at.end()..];
        // Do not mistake a fractional measurement or an identifier for zero.
        if before.ends_with('.')
            || after.starts_with('.') && after.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
            || before.ends_with(char::is_alphanumeric)
            || after.starts_with(char::is_alphanumeric)
        {
            at.as_str().to_owned()
        } else {
            " ".repeat(at.len())
        }
    })
}

pub fn extra_failure(s: &str) -> Option<usize> {
    crate::input::diagnostic_offset(s, extra_plain)
}

fn extra_plain(s: &str) -> Option<usize> {
    // Check phrases, not isolated words like "file" or "missing".
    static RX: LazyLock<AhoCorasick> = LazyLock::new(|| {
        AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build([
                "command not found",
                "no such file or directory",
                "undefined reference to",
                "undefined symbol:",
                "undefined symbols for architecture",
                "could not resolve host",
                "connection refused",
                "connection reset by peer",
                "no space left on device",
                "read-only file system",
                "too many open files",
                "out of memory",
                "not enough memory",
                "segmentation fault",
                "killed by signal",
                "stack overflow",
                "panicked at ",
                "cannot find module",
                "cannot find package",
                "cannot import name",
                "cannot open shared object",
                "не найден файл",
                "не удается найти",
                "нет места на диске",
                "Не найден файл",
                "Не удается найти",
                "Нет места на диске",
            ])
            .unwrap()
    });
    if s.trim_start().starts_with("not ok ") {
        return Some(s.len() - s.trim_start().len());
    }
    RX.find(s).map(|m| m.start())
}

#[derive(Default)]
struct Trace {
    start: usize,
    first: Option<usize>,
    last: Option<usize>,
}

fn tap_details(lines: &[Cow<'_, str>], i: usize) -> Vec<usize> {
    let mut hints = vec![i];
    let mut detail = Vec::new();
    for (j, line) in lines.iter().enumerate().skip(i + 1).take(100) {
        let t = line.trim();
        if t == "..."
            || t.starts_with("not ok ")
            || t.starts_with("ok ")
            || t.starts_with("# Subtest:")
        {
            break;
        }
        if ["location:", "code:", "actual:", "expected:"]
            .iter()
            .any(|k| t.starts_with(k))
        {
            hints.push(j);
        } else if t.starts_with("error:") || t.starts_with("message:") {
            detail.push(j);
            if t.ends_with('|') || t.ends_with("|-") {
                detail.extend(
                    (j + 1..(j + 6).min(lines.len()))
                        .filter(|&k| !lines[k].trim().is_empty())
                        .take(2),
                );
            }
        }
        if hints.len() >= 8 {
            break;
        }
    }
    hints.extend(detail.into_iter().take(3));
    hints
}

/// pytest often repeats the same failure four times. Its final FAILED
/// row can combine the test name and both operands in a single source line.
/// Prefer these rows to progress updates. Keep traceback locations separate
/// because the failure list need not be in traceback order.
fn pytest(lines: &[Cow<'_, str>]) -> Vec<usize> {
    if !lines.iter().any(|s| s.contains("===")) {
        return Vec::new();
    }
    let mut names = Vec::new();
    let mut positions = Vec::new();
    let mut messages = Vec::new();
    let mut tests = Vec::new();
    let mut outcome = None;
    let (mut summary, mut details, mut capture, mut first_error) = (false, false, false, false);
    for (i, s) in lines.iter().enumerate() {
        let t = s.trim();
        let banner = t.starts_with("===") && t.ends_with("===");
        if (summary || details)
            && t.contains(" in ")
            && (t.contains(" failed") || t.contains(" error"))
            && (banner || t.as_bytes().first().is_some_and(u8::is_ascii_digit))
        {
            outcome = Some(i);
        }
        if banner {
            let section = t.trim_matches('=').trim();
            summary = section == "short test summary info";
            details = matches!(section, "FAILURES" | "ERRORS");
            capture = false;
            first_error = true;
        } else if summary {
            if (t.starts_with("FAILED ") || t.starts_with("ERROR "))
                && (t.contains("::") || t.contains(".py"))
            {
                names.push(i);
            }
        } else if details {
            if t.starts_with("___") && t.ends_with("___") {
                tests.push(i);
                capture = false;
                first_error = true;
            } else if t.starts_with("---") && t.contains("Captured ") {
                capture = true;
            } else if !capture {
                if first_error && s.starts_with("E ") && !s[2..].trim().is_empty() {
                    messages.push(i);
                    first_error = false;
                }
                if !s.starts_with(char::is_whitespace)
                    && t.split_once(".py:")
                        .and_then(|(_, after)| after.split_once(':'))
                        .is_some_and(|(n, _)| {
                            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
                        })
                {
                    positions.push(i);
                }
            }
        }
    }
    use crate::rank::spread;
    if names.is_empty() {
        // -rN omits the detailed failure list. Keep the actual assertion
        // operands, including mismatches that contain no word like "error".
        if messages.is_empty() || tests.is_empty() || positions.is_empty() {
            return Vec::new();
        }
        let mut order = spread(&messages);
        order.extend(spread(&tests));
        order.extend(outcome);
        order.extend(spread(&positions));
        return order;
    }
    // A long repeated assertion dump can crowd out every other failure.
    // In short traceback mode, source locations already include the test
    // names. Prefer those and the first exception rows to the repeated dump.
    if !positions.is_empty()
        && !messages.is_empty()
        && positions.iter().all(|&i| lines[i].contains(": in "))
        && names
            .iter()
            .any(|&i| lines[i].chars().take(141).count() > 140)
    {
        let mut order = spread(&positions);
        order.extend(spread(&messages));
        order.extend(outcome);
        order.extend(spread(&names));
        return order;
    }
    let mut order = spread(&names);
    order.extend(outcome);
    order.extend(spread(&positions));
    order.extend(spread(&messages));
    order
}

/// One set of evidence per failure. Cover different failures before adding
/// context to a single one. The final renderer preserves original line order.
pub fn priorities(rows: &[Row]) -> Vec<usize> {
    if !rows
        .iter()
        .all(|row| row.label.as_bytes().first().is_some_and(u8::is_ascii_digit))
    {
        return Vec::new();
    }
    let mut trace: Option<Trace> = None;
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    let mut summaries = Vec::new();
    let lines = rows
        .iter()
        .map(|r| crate::input::strip_ansi(&r.text))
        .collect::<Vec<_>>();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        if t.starts_with("Traceback (most recent call last)") {
            trace = Some(Trace {
                start: i,
                ..Default::default()
            });
        } else if let Some(tr) = &mut trace {
            if t.starts_with("File \"") && t.contains("\", line ") {
                tr.first.get_or_insert(i);
                tr.last = Some(i);
            } else if !line.starts_with(char::is_whitespace) && !t.is_empty() {
                if let Some(loc) = tr.last {
                    let mut group = vec![i, loc];
                    if loc + 1 < i {
                        group.push(loc + 1);
                    }
                    if let Some(first) = tr.first.filter(|&x| x != loc) {
                        group.push(first);
                    }
                    if let Some(extra) = lines
                        .iter()
                        .enumerate()
                        .skip(i + 1)
                        .take(6)
                        .find(|(_, s)| s.trim_start().starts_with(": "))
                    {
                        group.push(extra.0);
                    }
                    group.push(tr.start);
                    blocks.push(group);
                }
                trace = None;
            }
        }
        if t.starts_with("not ok ") {
            blocks.push(tap_details(&lines, i));
        } else if t.starts_with("# fail ") || t.starts_with("# tests ") {
            summaries.push(i);
        } else if t.starts_with("thread ") && t.contains("panicked at ") {
            let mut group = vec![i];
            let mut message = false;
            for (j, part) in lines.iter().enumerate().skip(i + 1).take(9) {
                let v = part.trim();
                if v.is_empty()
                    || v.starts_with("thread ")
                    || v.starts_with("stack backtrace:")
                    || v.starts_with("note: ")
                {
                    break;
                }
                if !message
                    || v.starts_with("left:")
                    || v.starts_with("right:")
                    || v.starts_with("assertion ")
                {
                    group.push(j);
                    message = true;
                }
            }
            blocks.push(group);
        } else if t.starts_with("error[") || t.starts_with("error: ") {
            let mut ahead = lines.iter().enumerate().skip(i + 1).take(10);
            if let Some((j, at)) = ahead.next()
                && at.trim_start().starts_with("-->")
            {
                let mut group = vec![i, j];
                for (k, v) in ahead {
                    let v = v.trim();
                    if v.is_empty() || v.starts_with("error") {
                        break;
                    }
                    if v.starts_with(|c: char| c.is_ascii_digit()) && v.contains('|')
                        || v.starts_with('|') && (v.contains("expected") || v.contains("found"))
                    {
                        group.push(k);
                    }
                }
                blocks.push(group);
            }
        }
    }
    let mut order = pytest(&lines);
    if blocks.is_empty() {
        return order;
    }
    let ids = crate::rank::spread(&(0..blocks.len()).collect::<Vec<_>>());
    for depth in 0..blocks.iter().map(Vec::len).max().unwrap_or(0) {
        for &idx in &ids {
            if let Some(&j) = blocks[idx].get(depth) {
                order.push(j);
            }
        }
    }
    order.extend(summaries.into_iter().rev().take(2));
    order
}
