//! Structural clues in Python lint reports, Go test output and build logs.
//! All decisions refer to original lines. Proximity does not prove causation.
use std::borrow::Cow;

fn decimal(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn fraction(text: &str) -> bool {
    text.split_once('/')
        .is_some_and(|(a, b)| decimal(a) && decimal(b))
}

// An ordinary verbose CTest configuration line can occur once per test.
// Reject only the exact setting, including the numeric job and value.
pub fn timeout_setting(text: &str) -> bool {
    text.trim()
        .split_once(": Test timeout computed to be: ")
        .is_some_and(|(job, value)| decimal(job) && decimal(value))
}

fn lint_code(text: &str) -> bool {
    if !text.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && !text.starts_with("invalid-syntax:")
        && !text.starts_with("syntax-error:")
    {
        return false;
    }
    let Some((tag, detail)) = text.split_once(' ') else {
        return false;
    };
    if detail.trim().is_empty() {
        return false;
    }
    if matches!(tag, "invalid-syntax:" | "syntax-error:") {
        return true;
    }
    let letters = tag.bytes().take_while(u8::is_ascii_uppercase).count();
    (1..=6).contains(&letters)
        && (2..=4).contains(&(tag.len() - letters))
        && decimal(&tag[letters..])
}

fn python_span(text: &str) -> bool {
    let Some((path, col)) = text.rsplit_once(':') else {
        return false;
    };
    let Some((file, row)) = path.rsplit_once(':') else {
        return false;
    };
    decimal(row)
        && decimal(col)
        && (matches!(file, "-" | "stdin" | "<stdin>")
            || [".py", ".pyw", ".pyi", ".ipynb", ".toml"]
                .iter()
                .any(|ext| file.ends_with(ext)))
}

fn lint(lines: &[Cow<'_, str>], i: usize, text: &str) -> Option<Vec<usize>> {
    // Ruff's full layout has the code and location on consecutive lines.
    if lint_code(text)
        && let Some(place) = lines
            .get(i + 1)
            .and_then(|next| next.trim().strip_prefix("--> "))
        && python_span(place.trim())
    {
        let mut group = vec![i, i + 1];
        for (j, row) in lines.iter().enumerate().skip(i + 2).take(16) {
            let t = row.trim();
            if t.starts_with("help: ") || t.starts_with("= help: ") {
                group.push(j);
                break;
            }
            if t.split_once('|').is_none_or(|(left, _)| {
                let v = left.trim();
                !v.is_empty() && v != "..." && !decimal(v)
            }) {
                break;
            }
        }
        return Some(group);
    }
    // Concise output is also used by other Python linters. A standalone
    // rule identifier or an arbitrary line number is not enough.
    let (place, details) = text.split_once(": ")?;
    (lint_code(details) && python_span(place)).then(|| vec![i])
}

pub fn test_boundary(text: &str) -> bool {
    [
        "=== RUN ",
        "=== CONT ",
        "=== PAUSE ",
        "--- PASS: ",
        "--- SKIP: ",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

fn go_position(text: &str) -> bool {
    text.split_once(".go:")
        .and_then(|(file, tail)| (!file.is_empty()).then_some(tail))
        .and_then(|s| s.split_once(':'))
        .is_some_and(|(row, _)| decimal(row))
}

fn ctest(lines: &[Cow<'_, str>], i: usize, text: &str) -> Option<Vec<usize>> {
    let (progress, result) = text.split_once(" Test ")?;
    // The test number is padded to the width of the full suite.
    let (job, tail) = result.trim_start().strip_prefix('#')?.split_once(':')?;
    if !fraction(progress)
        || !decimal(job)
        || !["***Failed", "***Timeout", "***Exception:"]
            .iter()
            .any(|k| tail.contains(k))
    {
        return None;
    }
    let mut group = vec![i];
    // In verbose mode the job's output precedes its result. With
    // --output-on-failure an unnumbered message follows it instead.
    let prefix = format!("{job}: ");
    if i > 0 && lines[i - 1].trim().starts_with(&prefix) {
        for j in (0..i).rev().take(4) {
            let Some(message) = lines[j].trim().strip_prefix(&prefix) else {
                break;
            };
            if message.starts_with("Test timeout computed to be: ")
                || message.starts_with("Test command:")
                || message.starts_with("Working Directory:")
            {
                break;
            }
            group.push(j);
        }
    } else {
        for (j, row) in lines.iter().enumerate().skip(i + 1).take(4) {
            let row = row.trim();
            if row.is_empty()
                || row.starts_with("Start ")
                || row.contains(" Test ")
                || row.contains("% tests passed, ")
            {
                break;
            }
            group.push(j);
        }
    }
    Some(group)
}

fn ninja(lines: &[Cow<'_, str>], i: usize) -> Option<Vec<usize>> {
    // Require the command echoed after FAILED to match the numbered
    // progress line. Start at the tool's output after that echo.
    let step = lines.get(i.checked_sub(1)?)?.trim().strip_prefix('[')?;
    let (progress, command) = step.split_once("] ")?;
    if !fraction(progress) || lines.get(i + 1)?.trim() != command.trim() {
        return None;
    }
    let mut group = vec![i];
    for (j, row) in lines.iter().enumerate().skip(i + 2).take(4) {
        let message = row.trim();
        if message.is_empty()
            || message.starts_with("ninja:")
            || message.starts_with("FAILED:")
            || message
                .strip_prefix('[')
                .and_then(|s| s.split_once(']'))
                .is_some_and(|(prefix, _)| fraction(prefix))
        {
            break;
        }
        group.push(j);
    }
    Some(group)
}

// A syntax failure from compileall may start with "***   File", with no
// traceback. Require a numbered file followed only by indented source.
fn python_syntax(lines: &[Cow<'_, str>], i: usize) -> Option<Vec<usize>> {
    for j in (0..i).rev().take(4) {
        let text = lines[j].trim();
        if let Some((_, number)) = text
            .strip_prefix("***")
            .unwrap_or(text)
            .trim()
            .strip_prefix("File \"")
            .and_then(|r| r.rsplit_once("\", line "))
            && decimal(number)
        {
            let mut selected = vec![i, j];
            selected.extend(j + 1..i);
            return Some(selected);
        }
        if !lines[j].starts_with(char::is_whitespace) {
            break;
        }
    }
    None
}

fn script_position(place: &str) -> Option<&str> {
    let (tail, col) = place.rsplit_once(':')?;
    let (file, row) = tail.rsplit_once(':')?;
    (decimal(col)
        && decimal(row)
        && [".ts", ".js", ".tsx", ".jsx", ".mts", ".cts", ".mjs", ".cjs"]
            .iter()
            .any(|ext| file.ends_with(ext)))
    .then_some(row)
}

// A plain underline sometimes repeats a quoted identifier at the exact
// column already given by tsc. Keep the source. Omit only the redundant
// underline from the zero-context set. Tabs, Unicode display widths and
// multi-line spans make that deduction unsafe.
fn quoted_span(place: &str, detail: &str, source: &str, marker: &str) -> bool {
    if !source.is_ascii() || source.contains('\t') || marker.contains('\t') {
        return false;
    }
    let Some((_, column)) = place.rsplit_once(':') else {
        return false;
    };
    let Some((number, _)) = source.split_once(' ') else {
        return false;
    };
    let Some(start) = marker.find('~') else {
        return false;
    };
    let Ok(column) = column.parse::<usize>() else {
        return false;
    };
    if column == 0 || start.checked_sub(number.len()) != Some(column) {
        return false;
    }
    let Some(word) = source.get(start..marker.trim_end().len()) else {
        return false;
    };
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
        && detail.contains(&format!("'{word}'"))
}

fn typescript(lines: &[Cow<'_, str>], i: usize, text: &str) -> Option<Vec<usize>> {
    // Pretty tsc output numbers the source and underlines the exact span.
    let (place, code) = text.rsplit_once(" - error TS")?;
    let row = script_position(place)?;
    if !decimal(code.split_once(':')?.0) {
        return None;
    }
    for (j, line) in lines.iter().enumerate().skip(i + 1).take(8) {
        let t = line.trim();
        if t.contains(" - error TS") {
            break;
        }
        if t.strip_prefix(row).is_some_and(|s| s.starts_with(' '))
            && let Some(marker) = lines.get(j + 1)
            && !marker.trim().is_empty()
            && marker.trim().bytes().all(|b| b == b'~')
        {
            let end = if quoted_span(place, code, line, marker.trim_end()) {
                j
            } else {
                j + 1
            };
            return Some((i..=end).filter(|&k| !lines[k].trim().is_empty()).collect());
        }
    }
    None
}

fn node_spec(lines: &[Cow<'_, str>], i: usize, place: &str) -> Option<Vec<usize>> {
    script_position(place)?;
    if !lines.get(i + 1)?.trim_start().starts_with("✖ ") {
        return None;
    }
    let mut group = vec![i + 1, i];
    for (j, row) in lines.iter().enumerate().skip(i + 2).take(48) {
        let t = row.trim();
        if !t.is_empty() && !row.starts_with(char::is_whitespace) {
            break;
        }
        if t.starts_with("actual:") || t.starts_with("expected:") || t.starts_with("code:") {
            group.push(j);
        }
    }
    Some(group)
}

pub fn group<'a>(
    lines: &'a [Cow<'_, str>],
    i: usize,
    runs: &mut std::collections::HashMap<&'a str, usize>,
) -> Option<Vec<usize>> {
    let text = lines[i].trim();
    if let Some(name) = text
        .strip_prefix("=== RUN ")
        .or_else(|| text.strip_prefix("=== CONT "))
    {
        if lines.get(i + 1).is_some_and(|row| go_position(row.trim())) {
            runs.insert(name.trim(), i);
        } else {
            runs.remove(name.trim());
        }
        return None;
    }
    if let Some(test) = text.strip_prefix("--- FAIL: ") {
        let mut group = vec![i];
        // Nested Go tests can report all results together, long after
        // their output. Connect a verbose block only by its exact test ID.
        let name = test.split_whitespace().next()?;
        if let Some(start) = runs.remove(name) {
            group.extend(
                (start + 1..i)
                    .take(12)
                    .take_while(|&j| go_position(lines[j].trim())),
            );
        } else {
            // With no matching RUN block, go test places the message just
            // before or after the marker depending on verbosity.
            group.extend(
                (0..i)
                    .rev()
                    .take(12)
                    .take_while(|&j| go_position(lines[j].trim())),
            );
            group.extend(
                (i + 1..lines.len())
                    .take(12)
                    .take_while(|&j| go_position(lines[j].trim())),
            );
        }
        return Some(group);
    }
    if text.starts_with("SyntaxError:")
        || text.starts_with("IndentationError:")
        || text.starts_with("TabError:")
    {
        return python_syntax(lines, i);
    }
    if let Some(place) = text.strip_prefix("test at ") {
        return node_spec(lines, i, place);
    }
    if text.contains(" - error TS") {
        return typescript(lines, i, text);
    }
    if text.starts_with("FAILED: ") {
        return ninja(lines, i);
    }
    if text.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && let Some(group) = ctest(lines, i, text)
    {
        return Some(group);
    }
    lint(lines, i, text)
}
