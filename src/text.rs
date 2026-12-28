use crate::lines;
use caseless::Caseless;
#[cfg(test)]
use regex::Regex;
use std::borrow::Cow;
use std::fmt::Write as _;
#[cfg(test)]
use std::sync::LazyLock;

pub fn fold_case(s: &str) -> String {
    if s.is_ascii() {
        s.to_ascii_lowercase()
    } else {
        s.chars().default_case_fold().collect()
    }
}

// Equivalent to the reference's case-insensitive word rules. Scan once
// instead of building a Unicode regex automaton for every short CLI call.
fn word_char(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    use unicode_general_category::{GeneralCategory::*, get_general_category};
    matches!(
        get_general_category(c),
        LowercaseLetter
            | UppercaseLetter
            | TitlecaseLetter
            | ModifierLetter
            | OtherLetter
            | DecimalNumber
            | LetterNumber
            | OtherNumber
    )
}

fn phrase(tail: &str, needle: &str) -> bool {
    let mut chars = tail.chars();
    for x in needle.chars() {
        if !chars
            .next()
            .is_some_and(|c| c.to_lowercase().next() == Some(x))
        {
            return false;
        }
    }
    !chars.next().is_some_and(word_char)
}

pub(crate) fn plain_alert(s: &str, strong: bool) -> Option<usize> {
    let mut base = 0;
    for raw in s.split(|c| !word_char(c)) {
        let start = base;
        base += raw.len();
        let rest = &s[base..];
        base += rest.chars().next().map_or(0, char::len_utf8);
        if raw.len() < 4 {
            continue;
        }
        let lower;
        let w = if raw.is_ascii() {
            if raw.bytes().any(|b| b.is_ascii_uppercase()) {
                lower = raw.to_ascii_lowercase();
                lower.as_str()
            } else {
                raw
            }
        } else {
            lower = raw
                .chars()
                .map(|c| match c {
                    'ı' | 'İ' => 'i',
                    'ſ' => 's',
                    _ => c.to_lowercase().next().unwrap(),
                })
                .collect::<String>();
            &lower
        };
        let hit = matches!(
            w,
            "panic" | "fatal" | "critical" | "segfault" | "traceback" | "exception" | "denied"
        ) || w.starts_with("fail")
            || w.starts_with("ошиб")
            || w.starts_with("отказ")
            || if strong {
                w.contains("error")
            } else {
                matches!(
                    w,
                    "aborted" | "timeout" | "unreachable" | "unauthorized" | "forbidden"
                ) || w.starts_with("error")
                    || w.starts_with("warn")
                    || w.starts_with("assert")
                    || w.starts_with("предупрежд")
                    || w.ends_with("error")
                    || w.ends_with("exception")
                    || w == "timed" && phrase(rest, " out")
                    || w == "не" && phrase(rest, " удалось")
            };
        if hit {
            return Some(start);
        }
    }
    None
}

pub fn critical(s: &str) -> Option<usize> {
    crate::input::diagnostic_offset(s, |t| plain_alert(t, false))
}
pub fn severe(s: &str) -> Option<usize> {
    crate::input::diagnostic_offset(s, |t| plain_alert(t, true))
}

/// A routine transform may not refer a recognized failure to a previous
/// invocation or substitute a template for the decisive text.
pub(crate) fn protect(s: &str) -> bool {
    critical(s).is_some() || crate::evidence::extra_failure(s).is_some()
}

pub fn query_offset(s: &str, terms: &[String]) -> Option<usize> {
    if terms.is_empty() {
        return None;
    }
    let folded = fold_case(s);
    let at = terms.iter().filter_map(|q| folded.find(q)).min()?;
    if s.is_ascii() {
        return Some(at);
    }
    let mut total = 0;
    for (i, c) in s.char_indices() {
        total += std::iter::once(c)
            .default_case_fold()
            .map(char::len_utf8)
            .sum::<usize>();
        if total > at {
            return Some(i);
        }
    }
    None
}

pub fn select(s: &str, terms: &[String], context: usize) -> String {
    matches_up_to(s, terms, context, usize::MAX).expect("unbounded selection")
}

/// No complete selection can fit if its literal lines already exceed this
/// byte bound. build.rs checks the longest vocabulary entry (128 bytes).
/// This only rules out impossible candidates. Count the final view exactly.
pub(super) fn matches_up_to(
    s: &str,
    terms: &[String],
    context: usize,
    cap: usize,
) -> Option<String> {
    let max_bytes = cap.saturating_mul(128);
    let rows = lines(s);
    let hits: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| query_offset(row, terms).map(|_| i))
        .collect();
    let mut outside = Vec::new();
    let mut end = 0;
    let mut body = String::new();
    let mut omit = |a: usize, b: usize, out: &mut String| {
        if a < b {
            writeln!(out, "… {} lines omitted …", b - a).unwrap();
            outside.extend((a..b).filter(|&i| protect(rows[i])).map(|i| i + 1));
        }
    };
    for &i in &hits {
        let a = i.saturating_sub(context);
        let b = (i + 1).saturating_add(context).min(rows.len());
        omit(end, a, &mut body);
        for (j, line) in rows.iter().enumerate().take(b).skip(a.max(end)) {
            if body.len() + line.len() > max_bytes {
                return None;
            }
            write!(body, "{}|{}", j + 1, line).unwrap();
        }
        end = b;
    }
    omit(end, rows.len(), &mut body);
    let mut note = String::new();
    if !outside.is_empty() {
        let positions = outside
            .iter()
            .take(8)
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        note = format!(
            "; {} possible diagnostics omitted at L{positions}",
            outside.len()
        );
        if outside.len() > 8 {
            note.push('…');
        }
    }
    Some(if hits.is_empty() {
        format!("0 literal matches in {} lines{note}\n", rows.len())
    } else {
        format!("{} matching lines{note}\n{body}", hits.len())
    })
}

/// Return the literal text between numbers plus the unmodified number spellings.
pub fn numbers(line: &str) -> Option<(Vec<&str>, Vec<&str>)> {
    let b = line.as_bytes();
    let mut at = 0;
    let mut fragments = Vec::new();
    let mut fields = Vec::new();
    while let Some(p) = b[at..].iter().position(u8::is_ascii_digit) {
        if fields.len() == 12 {
            return None;
        }
        let first = at + p;
        let mut i = first;
        // A sign in "n-10", a version or a date belongs to the literal
        // separator. Keep the original value spelling in every other case.
        if first > at
            && matches!(b[first - 1], b'+' | b'-')
            && !line[..first - 1]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))
        {
            i -= 1;
        }
        let mut j = first + 1;
        if b[first] == b'0'
            && matches!(b.get(j), Some(b'x' | b'X'))
            && b.get(j + 1).is_some_and(u8::is_ascii_hexdigit)
        {
            j += 2;
            while b.get(j).is_some_and(u8::is_ascii_hexdigit) {
                j += 1;
            }
        } else {
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
            if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
                j += 2;
                while b.get(j).is_some_and(u8::is_ascii_digit) {
                    j += 1;
                }
            }
            if matches!(b.get(j), Some(b'e' | b'E')) {
                let digits = j + 1 + usize::from(matches!(b.get(j + 1), Some(b'+' | b'-')));
                if b.get(digits).is_some_and(u8::is_ascii_digit) {
                    j = digits + 1;
                    while b.get(j).is_some_and(u8::is_ascii_digit) {
                        j += 1;
                    }
                }
            }
        }
        fragments.push(&line[at..i]);
        fields.push(&line[i..j]);
        at = j;
    }
    if fields.is_empty() {
        return None;
    }
    fragments.push(&line[at..]);
    Some((fragments, fields))
}

pub(crate) fn numeric_group(shape: &[&str], rows: &[Vec<&str>]) -> Option<String> {
    if rows.len() < 5 || !shape.last()?.ends_with('\n') {
        return None;
    }
    let varying: Vec<_> = (0..rows[0].len())
        .filter(|&i| rows[1..].iter().any(|r| r[i] != rows[0][i]))
        .collect();
    if varying.is_empty() {
        return None;
    }
    let mut out = format!(
        "[{} rows · substitute # left to right]\n{}",
        rows.len(),
        shape[0]
    );
    for (i, part) in shape[1..].iter().enumerate() {
        out.push_str(if varying.contains(&i) {
            "#"
        } else {
            rows[0][i]
        });
        out.push_str(part);
    }
    for row in rows {
        for (k, &i) in varying.iter().enumerate() {
            if k > 0 {
                out.push(' ');
            }
            out.push_str(row[i]);
        }
        out.push('\n');
    }
    Some(out)
}

pub fn numeric(s: &str) -> Option<String> {
    crate::compact::number_views(s, true, false).0
}

pub fn runs(s: &str) -> Cow<'_, str> {
    let mut iter = s.split_inclusive('\n').peekable();
    let mut out = String::new();
    let mut start = 0;
    let mut end = 0;
    while let Some(line) = iter.next() {
        let mut n = 1;
        while iter.next_if_eq(&line).is_some() {
            n += 1;
        }
        if n >= 3 {
            out.push_str(&s[start..end]);
            write!(out, "[×{n} identical lines] {line}").unwrap();
            start = end + line.len() * n;
        }
        end += line.len() * n;
    }
    if start == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[start..]);
    Cow::Owned(out)
}

pub fn prefixes(s: &str) -> Option<String> {
    let rows = lines(s);
    let mut i = 0;
    let mut start = 0;
    let mut out = String::new();
    while i + 4 <= rows.len() {
        let mut prefix = rows[i].as_bytes();
        for row in &rows[i + 1..i + 4] {
            let end = prefix
                .iter()
                .zip(row.as_bytes())
                .take_while(|(a, b)| a == b)
                .count();
            prefix = &prefix[..end];
            if end < 10 {
                break;
            }
        }
        let end = prefix
            .iter()
            .rposition(|c| b"/: \t=|]".contains(c))
            .map_or(0, |p| p + 1);
        let p = &rows[i][..end];
        // An SGR parameter can itself contain a colon. Never cut that
        // sequence or remove styling that applies to the remaining text.
        let color = p.contains('\x1b');
        if end < 10
            || p.trim().chars().count() < 10
            || (color && !crate::input::color_boundary(rows[i], end))
        {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < rows.len() && rows[j].starts_with(p) && !protect(rows[j]) {
            let tail = &rows[j][end..];
            if color && !(tail.starts_with("\x1b[0m") || tail.starts_with("\x1b[m")) {
                break;
            }
            j += 1;
        }
        if j - i < 4 {
            // A protected row or a color that can bleed into a later row.
            i = j + 1;
            continue;
        }
        for row in &rows[start..i] {
            out.push_str(row);
        }
        writeln!(
            out,
            "[prefix next {} lines: {}]",
            j - i,
            serde_json::to_string(p).unwrap()
        )
        .unwrap();
        for row in &rows[i..j] {
            out.push_str(&row[end..]);
        }
        i = j;
        start = j;
    }
    if start == 0 {
        return None;
    }
    for row in &rows[start..] {
        out.push_str(row);
    }
    Some(out)
}

pub fn numbered(s: &str) -> Option<String> {
    let rows = lines(s);
    let mut i = 0;
    let mut start = 0;
    let mut out = String::new();
    while i + 8 <= rows.len() {
        let line = rows[i];
        let begin = line.len() - line.trim_start_matches(' ').len();
        let width = begin
            + line.as_bytes()[begin..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
        let Some(&sep @ (b':' | b'|' | b'\t')) = line.as_bytes().get(width) else {
            i += 1;
            continue;
        };
        let num = &line[begin..width];
        if num.is_empty() || num.len() > 9 || num.starts_with('0') {
            i += 1;
            continue;
        }
        if protect(line) {
            i += 1;
            continue;
        }
        let a = num.parse::<usize>().unwrap();
        let sep = sep as char;
        let mut j = i + 1;
        while j < rows.len()
            && rows[j].starts_with(&format!("{:width$}{sep}", a + j - i))
            && !protect(rows[j])
        {
            j += 1;
        }
        if j - i >= 8 {
            for row in &rows[start..i] {
                out.push_str(row);
            }
            writeln!(
                out,
                "[L{a}:{} consecutive, separator {sep:?}, width {width}]",
                a + j - i - 1
            )
            .unwrap();
            for (k, row) in rows[i..j].iter().enumerate() {
                let n = width.max((a + k).to_string().len()) + 1;
                out.push_str(&row[n..]);
            }
            start = j;
        }
        i = j;
    }
    if start == 0 {
        return None;
    }
    for row in &rows[start..] {
        out.push_str(row);
    }
    Some(out)
}

#[cfg(test)]
fn reference_numbers(line: &str) -> Option<(Vec<&str>, Vec<&str>)> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[+-]?(?:0[xX][0-9a-fA-F]+|[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?)").unwrap()
    });
    if !line.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut fragments = Vec::new();
    let mut values = Vec::new();
    let mut prev = 0;
    for m in NUMBER.find_iter(line) {
        if values.len() == 12 {
            return None;
        }
        let mut i = m.start();
        // Keep separators in dates, labels and version strings outside a number.
        if m.as_str().starts_with(['+', '-'])
            && line[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))
        {
            i += 1;
        }
        fragments.push(&line[prev..i]);
        values.push(&line[i..m.end()]);
        prev = m.end();
    }
    fragments.push(&line[prev..]);
    if values.is_empty() {
        return None;
    }
    Some((fragments, values))
}

#[test]
fn number_scanner_matches_the_reference() {
    // Decimal/hex prefix collisions, incomplete exponents, signs in
    // versions, numbered paths and Unicode are deliberately interleaved.
    let alphabet = [
        "0", "1", "03", "123", "x", "0X", "0x03ef", "2e-6", "-4E+1", "e", "f", "X", "x99", "-",
        "+", "=", ".", "0.35", "1.3.4", "/", " ", ":", "_", "\n", "Ф", "②", "ž", "漢", "٢", "💡",
    ];
    let mut state = 0x9acd_e2b1_u32;
    let mut sample = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize
    };
    for _ in 0..15_000 {
        let s = (0..1 + sample() % 54)
            .map(|_| alphabet[sample() % alphabet.len()])
            .collect::<String>();
        assert_eq!(numbers(&s), reference_numbers(&s), "{s:?}");
    }
}
