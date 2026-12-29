//! Prefer concrete failure evidence in opt-in previews. The planner emits
//! only indices into the original rows. It never writes a diagnosis.
use crate::Row;
use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

/// Keep offsets stable when a success counter precedes a real failure.
pub fn without_empty_counts(s: &str) -> Cow<'_, str> {
    if !s.contains('0') && !s.contains("no ") && !s.contains("No ") && !s.contains("NO ") {
        return Cow::Borrowed(s);
    }
    static ZERO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i-u)\b(?:(?:0|no)[ \t]+(?:errors?|failures?|(?:tests?[ \t]+)?failed|exceptions?|warnings?|timeouts?)",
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

// Match the fixed phrases without allocating an automaton on each CLI
// launch. The first match supplies the byte length in the upper six bits.
mod phrases {
    include!(concat!(env!("OUT_DIR"), "/diagnostics.rs"));

    pub(super) fn find(s: &str) -> Option<usize> {
        let mut state = 0usize;
        for (i, b) in s.bytes().enumerate() {
            let cell = NEXT[state][CLASS[b as usize] as usize] as usize;
            if cell >= 1024 {
                return Some(i + 1 - (cell >> 10));
            }
            state = cell;
        }
        None
    }
}

fn starts(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len())
        .is_some_and(|word| word.eq_ignore_ascii_case(prefix))
}

fn extra_plain(s: &str) -> Option<usize> {
    launcher_plain(s).or_else(|| phrases::find(s))
}

/// Only for a suffix whose entire line already passed text::protect.
/// The unanchored phrases have already been checked on the full line.
pub(crate) fn launcher_failure(s: &str) -> bool {
    crate::input::diagnostic_offset(s, launcher_plain).is_some()
}

fn launcher_plain(s: &str) -> Option<usize> {
    // Additional launcher formats which don't necessarily contain a word
    // such as "error". A zero exit or a clean TAP counter isn't a failure.
    static FAILURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i-u)^(?:(?:npm|pnpm|yarn) err!|make(?:\[\d+\])?: \*\*\*",
            r"|caused by:|abort trap:|uncaught |# fail [1-9]\d*\b",
            r"|(?:process )?(?:exited with code|finished with exit code) -?[1-9]\d*\b)"
        ))
        .unwrap()
    });
    let line = s.trim_start();
    // Avoid compiling the anchored regex for unrelated, one-shot input.
    let candidate = match line.as_bytes().first().map(u8::to_ascii_lowercase) {
        Some(b'n') => starts(line, "npm "),
        Some(b'p') => starts(line, "pnpm ") || starts(line, "process "),
        Some(b'y') => starts(line, "yarn "),
        Some(b'm') => starts(line, "make"),
        Some(b'c') => starts(line, "caused "),
        Some(b'a') => starts(line, "abort "),
        Some(b'u') => starts(line, "uncaught "),
        Some(b'#') => starts(line, "# fail "),
        Some(b'e') => starts(line, "exited "),
        Some(b'f') => starts(line, "finished "),
        _ => false,
    };
    if line.starts_with("not ok ") || candidate && FAILURE.is_match(line) {
        return Some(s.len() - line.len());
    }
    None
}

#[derive(Default)]
struct Trace {
    start: usize,
    first: Option<usize>,
    last: Option<usize>,
}

fn tap_details(lines: &[Cow<'_, str>], i: usize, multiple: bool) -> Vec<usize> {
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
    // When several tests fail, show observed and expected values across
    // tests before a generic assertion code common to many of them.
    if multiple
        && let Some(slot) = hints
            .iter()
            .position(|&j| lines[j].trim().starts_with("code:"))
    {
        hints[slot..].rotate_left(1);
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
    let mut nested = Vec::new();
    let mut first_location = true;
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
            first_location = true;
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
                first_location = true;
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
                    // An imported library can add dozens of stack frames to
                    // just one failed test. Get a location for each failure
                    // before spending the rest of the cap on those frames.
                    if first_location {
                        positions.push(i);
                        first_location = false;
                    } else {
                        nested.push(i);
                    }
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
        order.extend(spread(&nested));
        return order;
    }
    // A clipped final line may omit the filename or actual value. If we
    // have a complete set of test headings, messages and locations, prefer
    // these original rows. Some short tracebacks already name the tests.
    let truncated = names.len() > 1
        && tests.len() == names.len()
        && messages.len() == tests.len()
        && positions.len() == tests.len()
        && names.iter().any(|&i| lines[i].trim_end().ends_with("..."));
    let short = !positions.is_empty() && positions.iter().all(|&i| lines[i].contains(": in "));
    // A long repeated assertion dump can crowd out every other failure.
    let verbose = short
        && !messages.is_empty()
        && names
            .iter()
            .any(|&i| lines[i].chars().take(141).count() > 140);
    if truncated || verbose {
        let mut order = spread(&positions);
        order.extend(spread(&messages));
        order.extend(outcome);
        if !short {
            order.extend(spread(&tests));
        }
        order.extend(spread(&names));
        order.extend(spread(&nested));
        return order;
    }
    let mut order = spread(&names);
    order.extend(outcome);
    order.extend(spread(&positions));
    order.extend(spread(&messages));
    order.extend(spread(&nested));
    order
}

// Allow one line of explanation before a fully formed source span.
// A standalone arrow, URL or unqualified "help:" is not a span.
fn before_span(lines: &[Cow<'_, str>], i: usize) -> bool {
    let Some(place) = lines.get(i + 1).and_then(|r| r.trim().strip_prefix("--> ")) else {
        return false;
    };
    let mut parts = place.rsplitn(3, ':');
    for _ in 0..2 {
        if !parts
            .next()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|v| v.is_ascii_digit()))
        {
            return false;
        }
    }
    parts.next().is_some_and(|p| !p.trim().is_empty())
        && lines.get(i + 2).is_some_and(|r| r.trim() == "|")
        && lines.get(i + 3).and_then(|r| suggested_line(r)).is_some()
}

fn suggested_line(row: &str) -> Option<&str> {
    let (label, code) = row.trim().split_once('|')?;
    let number = label.trim_end();
    (!code.trim().is_empty()
        && (number == "LL" || !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())))
    .then_some(number)
}

fn insertion(row: &str) -> bool {
    row.trim_start()
        .strip_prefix('|')
        .is_some_and(|p| p.trim_start().starts_with('+'))
}

// A rustc suggestion or a second source location may follow a long
// explanation. Only use these secondary clues after a diagnostic with a
// compiler layout, so that a standalone "help:" cannot imply failure.
fn compiler_followups(lines: &[Cow<'_, str>], order: &mut Vec<usize>) {
    let (mut hints, mut locations, mut details) = (Vec::new(), Vec::new(), Vec::new());
    let mut alternatives = Vec::new();
    for (i, row) in lines.iter().enumerate() {
        let text = row.trim_start();
        if text.starts_with("error[") || text.starts_with("error: ") {
            order.push(i);
        } else if text
            .strip_prefix('=')
            .unwrap_or(text)
            .trim_start()
            .starts_with("help:")
        {
            hints.push(i);
            // rustc often puts its proposed replacement after a blank
            // gutter. Keep the first source row and any insertion marker.
            for (j, row) in lines.iter().enumerate().skip(i + 1).take(4) {
                let t = row.trim();
                if t == "|" || t.starts_with("-->") {
                    continue;
                }
                if let Some(number) = suggested_line(t) {
                    details.push(j);
                    if lines.get(j + 1).is_some_and(|r| insertion(r)) {
                        details.push(j + 1);
                        // One hint can offer several alternatives at the
                        // same location. Keep a later version only with its
                        // own marker and never bridge unrelated output.
                        for pair in (j + 2..lines.len().saturating_sub(1)).step_by(2) {
                            if suggested_line(&lines[pair]) != Some(number)
                                || !insertion(&lines[pair + 1])
                            {
                                break;
                            }
                            alternatives.extend([pair, pair + 1]);
                        }
                    }
                }
                break;
            }
        } else if text.starts_with("-->") {
            locations.push(i);
            if i > 0 && lines[i - 1].trim_start().starts_with("note:") {
                details.push(i - 1);
            }
        }
    }
    for group in [hints, locations, details] {
        order.extend(crate::rank::spread(&group));
    }
    order.extend(alternatives);
}

// GNU make prints a recipe's exit status *after* the command's own
// output. Preserve the adjacent line as a clue. It may belong to another
// job in a parallel build, so never describe it as a cause.
fn recipe_failure(text: &str) -> bool {
    if !text.starts_with("make") && !text.starts_with("gmake") {
        return false;
    }
    let Some((launcher, target)) = text.split_once(": *** [") else {
        return false;
    };
    let Some((name, status)) = target.rsplit_once("] Error ") else {
        return false;
    };
    let Some(level) = launcher.trim_start_matches('g').strip_prefix("make") else {
        return false;
    };
    let decimal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    !name.is_empty()
        && decimal(status)
        && !status.starts_with('0')
        && (level.is_empty()
            || level
                .strip_prefix('[')
                .and_then(|v| v.strip_suffix(']'))
                .is_some_and(decimal))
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
    let mut compiler = false;
    let mut summaries = Vec::new();
    let mut multiple_tap = None;
    let mut go_runs = std::collections::HashMap::new();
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
            let multiple = *multiple_tap.get_or_insert_with(|| {
                lines[i + 1..]
                    .iter()
                    .any(|r| r.trim().starts_with("not ok "))
            });
            blocks.push(tap_details(&lines, i, multiple));
        } else if t.starts_with("# fail ") || t.starts_with("# tests ") {
            summaries.push(i);
        } else if let Some(group) = crate::toolchains::group(&lines, i, &mut go_runs) {
            blocks.push(group);
        } else if recipe_failure(t) {
            let mut group = vec![i];
            if i > 0 {
                let prior = lines[i - 1].trim();
                if !prior.is_empty() && !recipe_failure(prior) && prior.len() <= 2048 {
                    group.push(i - 1);
                }
            }
            blocks.push(group);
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
            // Some macro diagnostics put a note and blank lines before
            // the first location. Never scan past other output or a new
            // diagnostic to attach its address to the current message.
            let Some((j, at)) = ahead.find(|&(k, line)| {
                let t = line.trim();
                if t.is_empty() || t.starts_with("= note:") || t.starts_with("= help:") {
                    return false;
                }
                k != i + 1
                    || t.starts_with(['-', '|', '='])
                    || t.starts_with("error:")
                    || t.starts_with("error[")
                    || t.starts_with("warning:")
                    || t.starts_with("warning[")
                    || !before_span(&lines, k)
            }) else {
                continue;
            };
            // A crate-level lint may have no source location at all.
            if at.trim() == "|"
                && lines
                    .get(j + 1)
                    .is_some_and(|s| s.trim_start().starts_with("= help:"))
            {
                compiler = true;
                // Queue help with the other suggestions only after all
                // error headings, including the final build failure.
                blocks.push(vec![i]);
            } else if at.trim_start().starts_with("-->") {
                compiler = true;
                let mut group = vec![i, j];
                group.extend((i + 1..j).filter(|&k| !lines[k].trim().is_empty()));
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
    let mut tail: Vec<_> = summaries.into_iter().rev().take(2).collect();
    for depth in 0..blocks.iter().map(Vec::len).max().unwrap_or(0) {
        // Keep the failure count ahead of a multi-line assertion dump.
        if depth == 4
            && let Some(slot) = tail
                .iter()
                .position(|&j| lines[j].trim().starts_with("# fail "))
        {
            order.push(tail.remove(slot));
        }
        for &idx in &ids {
            if let Some(&j) = blocks[idx].get(depth) {
                order.push(j);
            }
        }
    }
    order.extend(tail);
    if compiler {
        compiler_followups(&lines, &mut order);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/diagnostic_phrases.rs"));

    #[test]
    fn embedded_diagnostic_table_matches_the_runtime_search() {
        let reference = aho_corasick::AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build(TERMS)
            .unwrap();
        let check = |s: &str| {
            let at = phrases::find(s);
            assert_eq!(at, reference.find(s).map(|m| m.start()), "{s:?}");
            if let Some(i) = at {
                assert!(s.is_char_boundary(i));
            }
        };
        for term in TERMS {
            for other in TERMS {
                let s = format!("α 📚 {} {}", term.to_ascii_uppercase(), other);
                check(&s);
                let mut cut = term.len() / 2;
                while !term.is_char_boundary(cut) {
                    cut -= 1;
                }
                check(&format!("👋{}{}", &term[..cut], other));
            }
        }
        check("Привет! Завершено. ❤️");
        check("");
    }

    #[test]
    fn launcher_only_check_after_a_search_prefix_is_equivalent() {
        for message in TERMS.iter().copied().chain([
            "npm ERR! bad input",
            "  \x1b[34mnot ok 2 - bad\x1b[m",
            "Caused by: no config",
            "process exited with code 7",
            "done",
        ]) {
            let line = format!("src/example.log:32:4:{message}");
            let full = crate::text::protect(&line);
            assert_eq!(
                full || launcher_failure(message),
                full || extra_failure(message).is_some(),
                "{message}"
            );
        }
    }

    #[test]
    fn launchers_match_at_the_start_and_clean_counters_do_not() {
        for s in [
            "npm ERR! missing input",
            "PNPM err! bad config",
            "Yarn ERR! no route",
            "Caused by: Runtime",
            "abort trap: 6",
            "Uncaught exit",
            "MAKE[12]: *** [x]",
            "make: ***",
            "Process finished with exit code 127",
            "exited with code -2",
            "finished with exit code 1",
            "# fail 17",
            "not ok 2 - bad",
        ] {
            assert_eq!(extra_failure(&format!(" \t{s}")), Some(2), "{s}");
        }
        for s in [
            "# fail 0",
            "exited with code 0",
            "PROCESS exited with code 0",
            "make something",
            "npm install",
            "not okay",
            "sample: uncaught exception",
        ] {
            assert_eq!(extra_failure(s), None, "{s}");
        }
    }
}
