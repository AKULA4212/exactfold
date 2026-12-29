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

#[derive(Clone)]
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
    if ranked.diagnostic_log {
        return format!("[{} · exactfold get {id}]\n", fields.join(" "));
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

/// A source example can take the last room before a compiler's next
/// location or suggested replacement. At zero context, exchange only
/// unmarked examples that --issues --after-preview can recover in full.
fn compiler_details(
    rows: &[Row],
    ranked: &Ranking,
    items: &[Item],
    slack: usize,
) -> Option<Vec<Item>> {
    let text = |i: usize| rows[i].text.trim();
    let evidence = |i: usize| ranked.marks[i].evidence;
    let error = |t: &str| t.starts_with("error: ") || t.starts_with("error[");
    let location = |t: &str| t.starts_with("--> ");
    if items.iter().any(|r| r.clipped)
        || !items.iter().any(|r| error(text(r.index)))
        || !(1..rows.len()).any(|i| evidence(i) && location(text(i)) && error(text(i - 1)))
    {
        return None;
    }
    let source = |i: usize| {
        text(i).split_once(" |").is_some_and(|(field, _)| {
            let n = field.trim_end();
            n == "LL" || !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
        })
    };
    let marker = |i: usize| {
        i < rows.len()
            && text(i)
                .strip_prefix('|')
                .is_some_and(|v| v.trim_start().starts_with('+'))
    };
    // Keep the example carrying a compiler's operands. For a type error
    // the highlighted line may be the only copy of the value supplied.
    let annotated = |i: usize| {
        marker(i + 1)
            || rows
                .iter()
                .enumerate()
                .skip(i + 1)
                .take(4)
                .take_while(|(_, row)| {
                    crate::input::strip_ansi(&row.text)
                        .trim_start()
                        .starts_with('|')
                })
                .any(|(j, _)| evidence(j))
    };
    let mut have = vec![false; rows.len()];
    let mut spare = Vec::new();
    let mut room = slack;
    for r in items {
        let i = r.index;
        have[i] = true;
        if evidence(i) && !ranked.marks[i].important() && source(i) && !annotated(i) {
            let cost = count(&r.text);
            spare.push((i, cost));
            room += cost;
        }
    }
    if room < 5 {
        return None;
    }
    let literal = |i: usize| {
        let row = &rows[i];
        let raw = row.text.strip_suffix('\n').unwrap_or(&row.text);
        Item {
            index: i,
            text: format!("{}|{}\n", row.label, raw.strip_suffix('\r').unwrap_or(raw)),
            clipped: false,
            hit: false,
            alert: ranked.marks[i].alert.is_some(),
        }
    };
    let mut candidates = Vec::new();
    // Bound extra work on long compiler logs. Consider each replacement
    // and its insertion marker together. Prefer shorter complete details
    // of equal priority, breaking ties in source order.
    for &i in ranked.order.iter().take(256).filter(|&&i| evidence(i)) {
        let t = text(i);
        let class = if i > 0 && marker(i) && evidence(i - 1) && source(i - 1) {
            0
        } else if error(t) {
            1
        } else if location(t)
            || t.strip_prefix('=')
                .unwrap_or(t)
                .trim_start()
                .starts_with("help:")
        {
            2
        } else {
            continue;
        };
        let start = i - usize::from(class == 0);
        let cost = (start..=i).filter(|&j| !have[j]).try_fold(0, |spent, j| {
            if rows[j].text.len() > 4096 {
                return None;
            }
            crate::tokens::within(&literal(j).text, room - spent).map(|n| spent + n)
        });
        if let Some(cost) = cost
            && cost > 0
        {
            candidates.push((class, cost, start, i));
        }
    }
    candidates.sort_unstable();
    let mut extra = Vec::new();
    for (_, cost, a, b) in candidates {
        if cost <= room {
            room -= cost;
            extra.extend((a..=b).filter(|&j| !have[j]).map(literal));
        }
    }
    if extra.is_empty() {
        return None;
    }
    // Restore spare rows in their original priority order whenever possible.
    for (i, cost) in spare {
        if cost <= room {
            room -= cost;
        } else {
            have[i] = false;
        }
    }
    extra.extend(items.iter().filter(|r| have[r.index]).cloned());
    Some(extra)
}

pub(crate) fn excerpt(
    rows: &[Row],
    id: &str,
    limit: usize,
    scope: &str,
    opts: &Options,
) -> Result<String> {
    let ranked = rank::rank(rows, opts.terms, opts.context, opts.old.is_some());
    Ok(ranked_excerpt(rows, id, limit, scope, opts, &ranked)?.0)
}

// Keep the final selection next to the text. Reconstructing it by parsing
// labels in tool output would confuse user content with our own markers.
fn ranked_excerpt(
    rows: &[Row],
    id: &str,
    limit: usize,
    scope: &str,
    opts: &Options,
    ranked: &Ranking,
) -> Result<(String, Vec<Item>)> {
    let terms = opts.terms;
    let changed = opts.old.is_some();
    let build = |items: &[Item]| {
        let mut text = header(items, ranked, id, scope, !terms.is_empty());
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
    // The first fragment changes the header too. Charge it once, while
    // selecting rows, so a nearly full view doesn't lose its final row
    // when the renderer adds the clipping notice.
    let clip_cost = if ranked.diagnostic_log {
        count(" clipped 1")
    } else {
        0
    };
    let mut first_clip = clip_cost;
    let tolerance = if ranked.diagnostic_log { 0 } else { 2 };
    let mut messages = ranked.messages;
    // Keep room for a short outcome, except when even the assertion
    // operands would be cut. These are preferences, not extra allowances.
    const OUTCOME: usize = 8;
    const ASSERTION: usize = 26;
    let mut pending = messages > 0 && ranked.marks.iter().any(|m| m.footer);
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
        if mark.footer {
            pending = false;
        }
        if messages > 0 && plain.starts_with("E ") {
            // A verbose assertion diff in one failure must not consume
            // the entire budget before the next test can show its cause.
            let left = room.saturating_sub(spent);
            if ranked.messages > 1 && left > 22 * messages {
                cap = cap.min((left.saturating_sub(OUTCOME + clip_cost) / messages).max(22));
            }
            messages -= 1;
            if pending && messages == 0 {
                cap = cap.min(left.saturating_sub(OUTCOME + first_clip).max(ASSERTION));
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
        let mut cost = count(&text) + usize::from(oversized) * first_clip;
        if mark.footer && spent > 0 && ranked.failure_evidence && spent + cost > room {
            let left = room.saturating_sub(spent + first_clip);
            if left >= OUTCOME {
                let pivot = plain[..mark.alert.unwrap_or(0).min(plain.len())]
                    .chars()
                    .count();
                let part = fragment(plain, pivot, left.saturating_sub(count(&prefix) + 1));
                if !part.is_empty() {
                    text = format!("{prefix}{part}\n");
                    oversized = true;
                    cost = count(&text) + first_clip;
                }
            }
        }
        if !items.is_empty() && spent + cost > room.saturating_add(tolerance) && !changed {
            skipped += 1;
            if skipped >= 16 || room.saturating_sub(spent) < 5 {
                break;
            }
            continue;
        }
        if oversized {
            first_clip = 0;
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
    let actual = count(&full);
    if actual <= limit {
        if opts.context == 0
            && ranked.failure_evidence
            && ranked.messages == 0
            && (scope.is_empty() || scope.starts_with("exit ") || scope.starts_with("signal "))
            && let Some(improved) = compiler_details(rows, ranked, &items, limit - actual)
        {
            let view = build(&improved);
            if count(&view) <= limit {
                return Ok((view, improved));
            }
        }
        return Ok((full, items));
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
    items.truncate(low);
    Ok((build(&items), items))
}

/// A preview may come from a successful read or from a child that exited
/// with an error or signal. Their status labels change the space for rows.
/// Replay both header widths. If both were emitted, only an identical row
/// in both replies can be treated as known.
fn confirmed_rows(
    rows: &[Row],
    id: &str,
    limit: usize,
    context: usize,
    mut confirm: impl FnMut(&str, bool) -> Result<bool>,
) -> Result<(Vec<Item>, bool)> {
    ensure!(limit >= MIN, "Previous budget must be at least {MIN}");
    let ranking = rank::rank(rows, &[], context, false);
    let opts = Options {
        context,
        structured: false,
        ..Default::default()
    };
    let mut matched: Option<Vec<Item>> = None;
    let mut failed = false;
    for label in ["", "exit 1"] {
        let (display, items) = ranked_excerpt(rows, id, limit, label, &opts, &ranking)?;
        if !confirm(&display, !label.is_empty())? {
            continue;
        }
        failed |= !label.is_empty();
        if let Some(known) = &mut matched {
            let other: std::collections::HashMap<_, _> =
                items.iter().map(|r| (r.index, r)).collect();
            known.retain(|r| {
                other
                    .get(&r.index)
                    .is_some_and(|x| x.clipped == r.clipped && x.text == r.text)
            });
        } else {
            matched = Some(items);
        }
    }
    matched.map(|items| (items,failed)).ok_or_else(|| anyhow::anyhow!(
        "No matching numbered preview. Match the ID, mode, -b and -C settings or read exactfold get {id}"
    ))
}

pub(crate) fn covered(
    rows: &[Row],
    id: &str,
    limit: usize,
    context: usize,
    confirm: impl FnMut(&str, bool) -> Result<bool>,
) -> Result<(Vec<bool>, bool)> {
    let mut present = vec![false; rows.len()];
    let (items, failed) = confirmed_rows(rows, id, limit, context, confirm)?;
    for item in items {
        present[item.index] = !item.clipped;
    }
    Ok((present, failed))
}

/// Called on generated, full-source ordinary previews only. Git and JSON
/// scopes use other coordinates. The receipt check below is still required.
pub fn numbered_preview(display: &str) -> bool {
    display.split_once('\n').is_some_and(|(header, _)| {
        header
            .strip_prefix("[preview ")
            .is_some_and(|s| s.as_bytes().first().is_some_and(u8::is_ascii_digit))
            && !header.contains("JSON --pointer")
    })
}

/// Reconstruct only a plain full-source preview. A structured view,
/// another selector or a changed ranking cannot silently stand in for it.
/// Reuse complete rows only with a known line ending. A continuation
/// must follow the exact verified prefix, never a middle fragment.
pub fn after_preview(
    s: &str,
    id: &str,
    previous: usize,
    context: usize,
    limit: Option<usize>,
    confirm: impl FnMut(&str, bool) -> Result<bool>,
) -> Result<(String, usize)> {
    ensure!(
        previous >= MIN && limit.is_none_or(|n| n >= MIN),
        "Budget must be at least {MIN}"
    );
    let lines = lines(s);
    let mut rows: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(i, &s)| Row::new((i + 1).to_string(), s))
        .collect();
    let opts = Options {
        context,
        structured: false,
        ..Default::default()
    };
    let (shown, _) = confirmed_rows(&rows, id, previous, context, confirm)?;
    let crlf = s.contains('\r')
        && lines
            .iter()
            .all(|l| !l.ends_with('\n') || l.ends_with("\r\n"));
    let mut missing = vec![true; lines.len()];
    let mut tails = std::collections::BTreeMap::new();
    for item in shown {
        let i = item.index;
        let (_, body) = item.text.split_once('|').expect("numeric label");
        let line = lines[i];
        if !item.clipped {
            // The preview normalizes every terminator to LF. Preserve mixed
            // endings and an unterminated final row by sending them again.
            let exact = body == line
                || (crlf
                    && line.ends_with("\r\n")
                    && line.strip_suffix("\r\n") == body.strip_suffix('\n'));
            missing[i] = !exact;
        } else if let Some(prefix) = body.strip_suffix("…\n")
            && !prefix.starts_with('…')
            && !line.contains('\x1b')
            && let Some(suffix) = line.strip_prefix(prefix)
            && !suffix.is_empty()
            && crate::tokens::exceeds(prefix, 32)
            && !crate::text::protect(line)
        {
            tails.insert(i, suffix);
        }
    }
    let left = missing.iter().filter(|&&b| b).count();
    let mut note = String::new();
    if crlf && left < lines.len() {
        note.push_str(" · retained rows use CRLF");
    }
    if !tails.is_empty() {
        note.push_str(" · N+| replaces final … on line N");
    }
    let mut out = format!("[rest {left}/{}{note}]\n", lines.len());
    for (a, b) in crate::ranges::spans(&missing, 0) {
        use std::fmt::Write as _;
        let mut start = a;
        for (&i, &suffix) in tails.range(a..b) {
            crate::ranges::compact(&mut out, &lines, &[(start, i)]);
            write!(out, "{}+|{suffix}", i + 1).unwrap();
            start = i + 1;
            rows[i] = Row::new(format!("{}+", i + 1), suffix);
        }
        crate::ranges::compact(&mut out, &lines, &[(start, b)]);
    }
    // After a tiny preview, the range labels can cost more than the
    // retained text. Prefer the literal original if it is no longer.
    let cap = limit.unwrap_or(usize::MAX);
    let cost = crate::tokens::within(&out, cap);
    let full = format!("[full]\n{s}");
    if let Some(n) = crate::tokens::within(&full, cost.unwrap_or(cap)) {
        return Ok((full, n));
    }
    if let Some(n) = cost {
        return Ok((out, n));
    }
    let remaining: Vec<_> = rows
        .into_iter()
        .zip(missing)
        .filter_map(|(row, keep)| keep.then_some(row))
        .collect();
    let scope = format!("after -b {previous} -C {context}{note}");
    let body = excerpt(&remaining, id, cap, &scope, &opts)?;
    let n = count(&body);
    ensure!(n <= cap, "Budget exceeded");
    Ok((body, n))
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
    fn exit_and_signal_headers_have_the_same_token_cost_for_all_codes() {
        let cases = [
            ("empty", "9999999999999999"),
            ("error: module absent", "adeb2761ab14383a"),
            ("error\nnote\nwarning\nerror", "fffffefefffeffef"),
        ];
        for (raw, id) in cases {
            let rows: Vec<_> = raw.lines().map(|s| Row::new("1".into(), s)).collect();
            let ranking = rank::rank(&rows, &[], 2, false);
            let clipped = Item {
                index: 0,
                text: "1|sample…\n".to_string(),
                clipped: true,
                hit: false,
                alert: true,
            };
            for entries in [&[][..], std::slice::from_ref(&clipped)] {
                let expected = count(&header(entries, &ranking, id, "exit 1", false));
                for code in 1..=255 {
                    for label in ["exit", "signal"] {
                        let scope = format!("{label} {code}");
                        assert_eq!(
                            count(&header(entries, &ranking, id, &scope, false)),
                            expected
                        );
                    }
                }
            }
        }
    }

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
