//! Explicit bounded views. A preview is an excerpt, never a full diff or
//! complete summary. Count the entire final string including recovery details.
use crate::{
    Row, count, diff, json, lines,
    rank::{self, Ranking},
    text::{critical, query_offset},
};
use anyhow::{Result, ensure};

pub const MIN: usize = 80;

pub struct Options<'a> {
    pub terms: &'a [String],
    pub context: usize,
    pub view_budget: Option<usize>,
    pub first: usize,
    pub old: Option<(&'a str, &'a str)>,
    pub missing: bool,
    pub outline: Option<&'a str>,
    pub spans: Option<&'a [(usize, usize)]>,
    pub fragments: Option<&'a [(usize, usize)]>,
    pub note: &'a str,
    pub structured: bool,
}
impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            terms: &[],
            context: 2,
            view_budget: None,
            first: 1,
            old: None,
            missing: false,
            outline: None,
            spans: None,
            fragments: None,
            note: "",
            structured: true,
        }
    }
}

struct Item {
    index: usize,
    text: String,
    clipped: bool,
    hit: bool,
    alert: bool,
}

fn header(kept: &[Item], ranked: &Ranking, id: &str, scope: &str, query: bool) -> String {
    let mut fields = vec![format!("preview {}/{}", kept.len(), ranked.marks.len())];
    if !scope.is_empty() {
        fields.push(scope.to_owned());
    }
    if query {
        fields.push(format!(
            "hits {}/{}",
            kept.iter().filter(|x| x.hit).count(),
            ranked.hits
        ));
    }
    if ranked.alerts > 0 {
        fields.push(format!(
            "alerts {}/{}",
            kept.iter().filter(|x| x.alert).count(),
            ranked.alerts
        ));
    }
    let clipped = kept.iter().filter(|x| x.clipped).count();
    if clipped > 0 {
        fields.push(format!("clipped {clipped}"));
    }
    fields.push(format!("exactfold get {id}"));
    format!("[{}]\n", fields.join(" · "))
}

pub(super) fn fragment(text: &str, pivot: usize, limit: usize) -> String {
    let ascii = text.is_ascii();
    let n = if ascii {
        text.len()
    } else {
        text.chars().count()
    };
    let pivot = pivot.min(n.saturating_sub(1));
    let (mut low, mut high, mut best) = (0, n.min(limit.saturating_mul(8)), String::new());
    let origin = |size| pivot.saturating_sub(size / 4).min(n - size);
    // All candidate windows nest inside the largest one. Even a single
    // 4 MiB line needs no index for ASCII, or only a local one for UTF-8.
    let left = origin(high);
    let mut starts = Vec::new();
    if !ascii {
        starts.extend(
            text.char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(text.len()))
                .skip(left)
                .take(high + 1),
        );
    }
    let byte = |char_index: usize| {
        if ascii {
            char_index
        } else {
            starts[char_index - left]
        }
    };
    let colors = text.as_bytes().contains(&0x1b);
    while low < high {
        let size = (low + high).div_ceil(2);
        let i = origin(size);
        let mut part = String::new();
        if i != 0 {
            part.push('…');
        }
        let (a, b) = (byte(i), byte(i + size));
        part.push_str(if colors {
            crate::input::intact(text, a, b)
        } else {
            &text[a..b]
        });
        if i + size < n {
            part.push('…');
        }
        if count(&part) <= limit {
            low = size;
            best = part;
        } else {
            high = size - 1;
        }
    }
    best
}

// Pytest can pad every test name with several dozen underscores. Under
// pressure, retain the literal title and mark both missing edges, just as
// for any other fragment. Avoid ANSI and any ambiguous title boundary.
fn title(s: &str) -> Option<&str> {
    if !s.starts_with("___") || !s.ends_with("___") || s.contains('\x1b') {
        return None;
    }
    let body = s.trim_matches('_');
    let body = body.strip_prefix(' ')?.strip_suffix(' ')?;
    (!body.is_empty()).then_some(body)
}

fn excerpt(rows: &[Row], id: &str, limit: usize, scope: &str, opts: &Options) -> Result<String> {
    let terms = opts.terms;
    let changed = opts.old.is_some();
    let ranked = rank::rank(rows, terms, opts.context, changed);
    let build = |items: &[Item]| {
        let mut text = header(items, &ranked, id, scope, !terms.is_empty());
        let mut ordered = items.iter().collect::<Vec<_>>();
        ordered.sort_unstable_by_key(|r| r.index);
        for item in ordered {
            text.push_str(&item.text);
        }
        text
    };
    let room = limit.saturating_sub(count(&build(&[])));
    ensure!(room > 0, "Budget cannot fit the retrieval header");
    let important = ranked.marks.iter().filter(|m| m.important()).count();
    let target = 10.max(room / important.clamp(1, 3));
    let mut items = Vec::new();
    let mut spent = 0;
    let mut skipped = 0;
    let mut messages = ranked.messages;
    for &i in &ranked.order {
        let row = &rows[i];
        let mark = ranked.marks[i];
        let plain = row.text.strip_suffix('\n').unwrap_or(&row.text);
        let plain = plain.strip_suffix('\r').unwrap_or(plain);
        let prefix = format!("{}|", row.label);
        let mut cap = 12.max(room.saturating_sub(4));
        if row.mate.is_some() {
            cap = cap.min(10.max(room.saturating_sub(5) / 2));
        } else if important > 1 && mark.important() {
            // A compiler location and its message form a single piece of
            // evidence. Prefer it to two incidental context lines.
            let diagnostic = terms.is_empty()
                && mark.alert.is_some()
                && (plain.contains(": error:")
                    || plain.contains(": fatal error:")
                    || plain.contains("): error "));
            let floor = if diagnostic || (ranked.failure_evidence && plain.starts_with("E ")) {
                room.saturating_mul(2) / 3
            } else if terms.is_empty()
                && ranked.failure_evidence
                && plain.contains("::")
                && plain.contains(" - ")
            {
                // A pytest summary includes both a test ID and its operands.
                // At small budgets keep two intact instead of three names.
                room.saturating_sub(3) / 2
            } else {
                16
            };
            cap = cap.min(floor.max(target));
        }
        if messages > 0 && plain.starts_with("E ") {
            // A verbose assertion diff in one failure must not consume
            // the entire budget before the next test can show its cause.
            let left = room.saturating_sub(spent);
            if ranked.messages > 1 && left > 22 * messages {
                cap = cap.min((left.saturating_sub(14) / messages).max(22));
            }
            messages -= 1;
        }
        if mark.footer && spent > 0 && ranked.failure_evidence {
            let left = room.saturating_sub(spent);
            if left >= 14 && left < cap {
                cap = left.saturating_sub(4);
            }
        }
        let long = plain.chars().count() > cap.saturating_mul(8);
        let mut text = if long {
            String::new()
        } else {
            format!("{prefix}{plain}\n")
        };
        let mut oversized = long || crate::tokens::exceeds(&text, cap);
        if oversized {
            let pivot = if let Some(other) = row.mate
                && terms.is_empty()
            {
                diff::first_difference(&row.text, &rows[other].text)
            } else {
                let offset = mark.hit.or(mark.alert).unwrap_or(0);
                row.text[..offset].chars().count()
            };
            let part = fragment(plain, pivot, 4.max(cap.saturating_sub(count(&prefix) + 2)));
            if part.is_empty() {
                continue;
            }
            text = format!("{prefix}{part}\n");
        }
        if !oversized
            && ranked.messages >= 2
            && let Some(title) = title(plain)
        {
            let shorter = format!("{prefix}…{title}…\n");
            if count(&shorter) + 1 < count(&text) {
                text = shorter;
                oversized = true;
            }
        }
        let cost = count(&text);
        if !items.is_empty() && spent + cost > room.saturating_add(2) && !changed {
            skipped += 1;
            if skipped >= 16 || room.saturating_sub(spent) < 5 {
                break;
            }
            continue;
        }
        spent += cost;
        let body = &text[prefix.len()..];
        let hit = mark.hit.is_some() && (!oversized || query_offset(body, terms).is_some());
        let alert = mark.alert.is_some()
            && (!oversized
                || critical(body).is_some()
                || crate::evidence::extra_failure(body).is_some());
        items.push(Item {
            index: i,
            text,
            clipped: oversized,
            hit,
            alert,
        });
        if spent > room.saturating_add(8) {
            break;
        }
    }
    let full = build(&items);
    if count(&full) <= limit {
        return Ok(full);
    }
    let (mut low, mut high) = (0, items.len().saturating_sub(1));
    while low < high {
        let n = (low + high).div_ceil(2);
        if count(&build(&items[..n])) <= limit {
            low = n;
        } else {
            high = n - 1;
        }
    }
    Ok(build(&items[..low]))
}

pub fn preview(s: &str, id: &str, limit: usize, opts: Options) -> Result<String> {
    ensure!(limit >= MIN, "--budget must be at least {MIN}");
    if opts.first == 1
        && opts.structured
        && opts.terms.is_empty()
        && opts.old.is_none()
        && !opts.missing
        && opts.note.is_empty()
        && opts.outline.is_none()
        && opts.spans.is_none()
        && s.starts_with("diff --git ")
        && let Some(view) = crate::patch::preview(s, id, limit)
    {
        ensure!(count(&view) <= limit, "Budget exceeded");
        return Ok(view);
    }
    let mut scope = String::new();
    let mut pointers = false;
    let rows = if let Some((old_id, before)) = opts.old {
        scope = format!("changes -{old_id} +current");
        diff::rows(before, s)
    } else if let Some(outline) = opts.outline {
        scope = "outline".into();
        outline
            .split_inclusive('\n')
            .enumerate()
            .map(|(i, x)| Row::new(format!("~{}", i + 1), x))
            .collect()
    } else if let Some(ranges) = opts.spans {
        scope = "definition excerpt".into();
        let mut rows = Vec::new();
        if let Some(clips) = opts.fragments {
            ensure!(ranges.len() == clips.len(), "Invalid selection ranges");
            for (&(a, _), &(i, j)) in ranges.iter().zip(clips) {
                let body = s
                    .get(i..j)
                    .ok_or_else(|| anyhow::anyhow!("Invalid selection bounds"))?;
                rows.extend(
                    body.split_inclusive('\n')
                        .enumerate()
                        .map(|(k, line)| Row::new((a + k).to_string(), line)),
                );
            }
        } else {
            let data = lines(s);
            let mut last = 0;
            for &(a, b) in ranges {
                ensure!(
                    a >= 1 && a <= b && b <= data.len(),
                    "Invalid selection ranges"
                );
                let start = last.max(a - 1);
                rows.extend((start..b).map(|i| Row::new((i + 1).to_string(), data[i])));
                last = last.max(b);
            }
        }
        rows
    } else {
        let data = if opts.structured && opts.terms.is_empty() && opts.first == 1 {
            json::rows(s)
        } else {
            None
        };
        let views = if let Some(items) = data {
            scope = "JSON --pointer".into();
            pointers = true;
            items
        } else {
            s.split_inclusive('\n')
                .enumerate()
                .map(|(i, x)| Row::new((i + opts.first).to_string(), x))
                .collect()
        };
        if opts.missing {
            scope = format!("no prior baseline {scope}").trim_end().to_owned();
        }
        views
    };
    scope.push_str(opts.note);
    let result = excerpt(&rows, id, limit, &scope, &opts)?;
    if pointers && result.bytes().filter(|&b| b == b'\n').count() == 1 {
        return preview(
            s,
            id,
            limit,
            Options {
                structured: false,
                ..opts
            },
        );
    }
    ensure!(count(&result) <= limit, "Budget exceeded");
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipped_windows_stay_on_original_boundaries() {
        for s in [
            "a text log ",
            "🤖ёжcafe\u{301}日。",
            "\x1b[38:5:27m🔔test\x1b[m ",
        ] {
            let raw = s.repeat(140);
            let n = raw.chars().count();
            for pivot in [0, 1, n / 2, n - 2, n - 1, n, usize::MAX] {
                for cap in [0, 1, 3, 7, 9, 16, 41, 125, 8192] {
                    let sample = fragment(&raw, pivot, cap);
                    assert!(count(&sample) <= cap);
                    crate::input::validate(&sample).unwrap();
                    let inner = sample.trim_matches('…');
                    assert!(raw.contains(inner));
                    if cap >= 41 {
                        assert!(!inner.is_empty())
                    }
                }
            }
        }
        let colored = "a\x1b[35m文b\x1b[m";
        for (a, _) in colored.char_indices() {
            for (b, _) in colored.char_indices().filter(|(i, _)| *i >= a) {
                let piece = crate::input::intact(colored, a, b);
                assert!(colored[a..b].contains(piece));
                crate::input::validate(piece).unwrap();
            }
        }
    }
}
