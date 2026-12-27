//! Evidence for explicit previews of unified Git patches. Only a completely
//! recognized patch uses this path. Unknown, incomplete, binary, combined and
//! colorized input stays on the generic path. No filenames are ever opened.
use crate::{budget, count, diff, quote, rank::spread};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;

const MAX_FILES: usize = 1024;
const MAX_NAME: usize = 4096;

#[derive(Clone, Copy)]
struct Edit<'a> {
    index: usize,
    number: usize,
    op: char,
    value: &'a str,
    no_newline: bool,
}
impl Edit<'_> {
    fn prefix(self) -> String {
        let end = if self.no_newline { "!" } else { "" };
        format!("{}{}{end}|", self.op, self.number)
    }
}

#[derive(Default)]
struct File<'a> {
    name: &'a str,
    first: usize,
    last: usize,
    removed: usize,
    added: usize,
    edits: Vec<Edit<'a>>,
    // A block is a contiguous run of removals then additions.
    blocks: Vec<usize>,
    metadata: Vec<&'a str>,
}

#[derive(Clone, Copy)]
struct Axis {
    at: usize,
    left: usize,
}
impl Axis {
    fn parse(s: &str, sign: char) -> Option<Self> {
        let span = s.strip_prefix(sign)?;
        let (first, size) = span.split_once(',').unwrap_or((span, "1"));
        if ![first, size]
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
        let at = first.parse::<usize>().ok()?;
        let left = size.parse::<usize>().ok()?;
        at.checked_add(left)?;
        (at > 0 || left == 0).then_some(Self { at, left })
    }
    fn take(&mut self) -> Option<usize> {
        self.left = self.left.checked_sub(1)?;
        let at = self.at;
        self.at += 1;
        Some(at)
    }
}

fn hunk(line: &str) -> Option<(Axis, Axis)> {
    let (ranges, tail) = line.strip_prefix("@@ ")?.split_once(" @@")?;
    if !(tail.is_empty() || tail.starts_with(' ')) {
        return None;
    }
    let (minus, plus) = ranges.split_once(' ')?;
    let old = Axis::parse(minus, '-')?;
    let new = Axis::parse(plus, '+')?;
    (old.left > 0 || new.left > 0).then_some((old, new))
}

fn name(line: &str) -> Option<&str> {
    let file = line.strip_prefix("diff --git ")?;
    if file.is_empty() || file.len() > MAX_NAME || file.contains(char::is_control) {
        return None;
    }
    // Only strip the second path if both halves are exactly the same.
    // Parse by length so a space or ' b/' within a name is unambiguous.
    if let Some(paths) = file.strip_prefix("a/") {
        let mid = paths.len().saturating_sub(3) / 2;
        if let Some((a, b)) = paths.split_at_checked(mid)
            && !a.is_empty()
            && b.strip_prefix(" b/") == Some(a)
        {
            return Some(a);
        }
    }
    Some(file)
}

fn parse(s: &str) -> Option<Vec<File<'_>>> {
    if !s.starts_with("diff --git ") || !s.ends_with('\n') || s.contains('\x1b') {
        return None;
    }
    let mut files = Vec::<File>::new();
    let mut coordinates: Option<(Axis, Axis)> = None;
    let (mut before, mut after, mut started, mut contiguous) = (false, false, false, false);
    let mut marker = false;
    let (mut git_path, mut from_path) = ("", "");
    let (mut old_end, mut new_end) = (0, 0);
    let mut changed = false;
    for (i, row) in s.split_terminator('\n').enumerate() {
        if row == "\\ No newline at end of file" {
            if !marker {
                return None;
            }
            if contiguous {
                files.last_mut()?.edits.last_mut()?.no_newline = true;
            }
            marker = false;
            files.last_mut()?.last = i + 1;
            continue;
        }
        marker = false;
        if let Some((old, new)) = coordinates.as_mut() {
            let file = files.last_mut()?;
            file.last = i + 1;
            let sign = row.as_bytes().first()?;
            if *sign == b' ' {
                old.take()?;
                new.take()?;
                contiguous = false;
            } else {
                let (op, number) = match sign {
                    b'-' => {
                        // A new removal after additions is a distinct block.
                        if file.edits.last().is_some_and(|e| e.op == '+') {
                            contiguous = false;
                        }
                        file.removed += 1;
                        ('-', old.take()?)
                    }
                    b'+' => {
                        file.added += 1;
                        ('+', new.take()?)
                    }
                    _ => return None,
                };
                changed = true;
                if !contiguous {
                    file.blocks.push(file.edits.len());
                }
                file.edits.push(Edit {
                    op,
                    number,
                    index: i + 1,
                    value: &row[1..],
                    no_newline: false,
                });
                contiguous = true;
            }
            marker = true;
            if old.left == 0 && new.left == 0 {
                if !changed {
                    return None;
                }
                coordinates = None;
            }
            continue;
        }
        contiguous = false;
        if row.starts_with("diff --git ") {
            if files.len() == MAX_FILES || before != after || (after && !started) {
                return None;
            }
            git_path = row.strip_prefix("diff --git ")?;
            files.push(File {
                name: name(row)?,
                first: i + 1,
                last: i + 1,
                ..Default::default()
            });
            (before, after, started) = (false, false, false);
            continue;
        }
        let file = files.last_mut()?;
        file.last = i + 1;
        if row.starts_with("@@ ") && before && after {
            let (old, new) = hunk(row)?;
            // A zero-size axis names the line before the insertion point.
            let start = |a: Axis| a.at.checked_add(usize::from(a.left == 0));
            let (from, to) = (start(old)?, start(new)?);
            if started && (from < old_end || to < new_end) {
                return None;
            }
            (old_end, new_end) = (from.checked_add(old.left)?, to.checked_add(new.left)?);
            coordinates = Some((old, new));
            changed = false;
            started = true;
        } else if started {
            return None;
        } else if !before && row.starts_with("--- ") && row.len() > 4 {
            from_path = row[4..].trim_end_matches('\t');
            before = true;
        } else if before && !after && row.starts_with("+++ ") && row.len() > 4 {
            let to_path = row[4..].trim_end_matches('\t');
            // A mismatched header must not attribute an edit to another name.
            if from_path.is_empty()
                || to_path.is_empty()
                || (from_path == "/dev/null" && to_path == "/dev/null")
            {
                return None;
            }
            let agrees = if from_path == "/dev/null" {
                git_path.ends_with(&format!(" {to_path}"))
            } else if to_path == "/dev/null" {
                git_path.starts_with(&format!("{from_path} "))
            } else {
                git_path == format!("{from_path} {to_path}")
            };
            if !agrees {
                return None;
            }
            after = true;
        } else if !before && row.starts_with("index ") {
            continue;
        } else if !before
            && row.len() <= MAX_NAME
            && file.metadata.len() < 8
            && [
                "old mode ",
                "new mode ",
                "new file mode ",
                "deleted file mode ",
                "similarity index ",
                "dissimilarity index ",
                "rename from ",
                "rename to ",
                "copy from ",
                "copy to ",
            ]
            .iter()
            .any(|key| row.starts_with(key))
        {
            file.metadata.push(row);
        } else {
            return None;
        }
    }
    if coordinates.is_some()
        || before != after
        || (after && !started)
        || files.is_empty()
        || files
            .iter()
            .any(|f| f.edits.is_empty() && f.metadata.is_empty())
    {
        return None;
    }
    Some(files)
}

type Pick<'a> = (Edit<'a>, Option<Edit<'a>>);

impl<'a> File<'a> {
    fn title(&self) -> String {
        let mut line = format!(
            "L{}:{} {} -{} +{}",
            self.first,
            self.last,
            quote(self.name),
            self.removed,
            self.added
        );
        for field in &self.metadata {
            write!(line, " · {}", quote(field)).unwrap();
        }
        line.push('\n');
        line
    }

    /// Interleave blocks within a file. Pair only equal-sized replacement
    /// blocks, solely to keep both sides of an edit together when space is
    /// scarce. The display always uses original +/- line numbers.
    fn picks(&self) -> VecDeque<Pick<'a>> {
        let mut blocks = VecDeque::new();
        for j in spread(&(0..self.blocks.len()).collect::<Vec<_>>()) {
            let from = self.blocks[j];
            let to = self.blocks.get(j + 1).copied().unwrap_or(self.edits.len());
            let edits = &self.edits[from..to];
            let minus = edits.partition_point(|e| e.op == '-');
            let paired = minus * 2 == edits.len();
            let n = if paired { minus } else { edits.len() };
            let choices = spread(&(0..n).collect::<Vec<_>>())
                .into_iter()
                .map(|i| (edits[i], paired.then(|| edits[i + minus])))
                .collect::<VecDeque<_>>();
            blocks.push_back(choices);
        }
        let mut order = VecDeque::new();
        while let Some(mut block) = blocks.pop_front() {
            if let Some(pair) = block.pop_front() {
                order.push_back(pair);
            }
            if !block.is_empty() {
                blocks.push_back(block);
            }
        }
        let mut order = promote_rare(order);
        // Keep punctuation-only changes eligible but avoid using the first
        // and sometimes only slot for a blank line or a closing brace.
        if order.len() > 1 {
            let substantial = |e: Edit<'_>| {
                e.value
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .take(4)
                    .count()
                    >= 4
            };
            if let Some(i) = order
                .iter()
                .position(|&(a, b)| substantial(a) || b.is_some_and(substantial))
                && i > 0
            {
                let first = order.remove(i).unwrap();
                order.push_front(first);
            }
        }
        order
    }
}

/// A mechanical rename can fill an entire file. Isolate the middle that
/// changed, mask decimal runs, and favor distinct edits over repeated ones.
/// This changes selection only. Raw spelling, order and coordinates survive.
fn pattern((old, next): Pick<'_>) -> (Vec<u8>, Vec<u8>) {
    let a = old.value.as_bytes();
    let b = next.map_or(&[][..], |new| new.value.as_bytes());
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let a = &a[prefix..];
    let b = &b[prefix..];
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let key = |piece: &[u8]| {
        let mut out = Vec::new();
        let mut digit = false;
        for &c in piece.iter().take(128) {
            if c.is_ascii_digit() {
                if !digit {
                    out.push(b'#');
                }
                digit = true;
            } else {
                out.push(c);
                digit = false;
            }
        }
        out
    };
    (key(&a[..a.len() - suffix]), key(&b[..b.len() - suffix]))
}

fn promote_rare(order: VecDeque<Pick<'_>>) -> VecDeque<Pick<'_>> {
    if order.len() < 4 {
        return order;
    }
    let mut counts = HashMap::new();
    let mut group = Vec::new();
    let mut freq = Vec::new();
    for &entry in &order {
        let i = *counts.entry(pattern(entry)).or_insert_with(|| {
            freq.push(0usize);
            freq.len() - 1
        });
        freq[i] += 1;
        group.push(i);
    }
    let (mut rare, mut common) = (VecDeque::new(), VecDeque::new());
    for (pick, i) in order.into_iter().zip(group) {
        if freq[i] <= 2 {
            rare.push_back(pick);
        } else {
            common.push_back(pick);
        }
    }
    rare.append(&mut common);
    rare
}

struct Piece {
    index: usize,
    text: String,
    clipped: bool,
    no_newline: bool,
}
fn piece(edit: Edit<'_>, pivot: usize, cap: usize) -> Piece {
    let prefix = edit.prefix();
    let mut text = format!("{prefix}{}\n", edit.value);
    let clipped = crate::tokens::exceeds(&text, cap);
    if clipped {
        let room = cap.saturating_sub(count(&prefix) + 1);
        let focus = budget::fragment(edit.value, pivot, room);
        let focus = if focus.is_empty() { "…" } else { &focus };
        text = format!("{prefix}{focus}\n");
    }
    Piece {
        index: edit.index,
        text,
        clipped,
        no_newline: edit.no_newline,
    }
}
fn pair(pick: Pick<'_>, cap: usize) -> Vec<Piece> {
    let (a, b) = pick;
    let pivot = b.map_or(0, |other| diff::first_difference(a.value, other.value));
    let mut parts = vec![piece(a, pivot, cap)];
    if let Some(other) = b {
        parts.push(piece(other, pivot, cap));
        // A short row can donate space to its mate. Prefer an intact new
        // value where possible, while retaining the old side of the change.
        let available = cap.saturating_mul(2);
        if parts[1].clipped {
            let spare = available.saturating_sub(count(&parts[0].text));
            if spare > cap {
                parts[1] = piece(other, pivot, spare);
            } else if parts[0].clipped && cap > 14 {
                let next = piece(other, pivot, available - 13);
                if !next.clipped {
                    parts[0] = piece(a, pivot, available - count(&next.text));
                    parts[1] = next;
                }
            }
        }
        if parts[0].clipped {
            let spare = available.saturating_sub(count(&parts[1].text));
            if spare > cap {
                parts[0] = piece(a, pivot, spare);
            }
        }
    }
    parts
}
struct Choice<'a> {
    file: usize,
    source: Option<Pick<'a>>,
    parts: Vec<Piece>,
}

fn expand(choices: &mut [Choice<'_>], mut left: usize) {
    // Reinvest spare space only after the round-robin pass. Do not trade
    // an already selected file for a longer excerpt from an earlier file.
    for entry in choices {
        let Some((old, new)) = entry.source else {
            continue;
        };
        for row in entry.parts.iter_mut().rev() {
            if left < 2 {
                return;
            }
            if !row.clipped {
                continue;
            }
            let origin = new.filter(|e| e.index == row.index).unwrap_or(old);
            let extra = count(&row.text);
            let text = format!("{}{}\n", origin.prefix(), origin.value);
            if let Some(cost) = crate::tokens::within(&text, left + extra) {
                left = left + extra - cost;
                row.text = text;
                row.clipped = false;
            }
        }
    }
}

/// All signed rows in patch order. A block names the first line on each
/// participating side. Only signed rows advance that side. Keeping numbers
/// out of the actual edits makes long runs cheap and directly comparable
/// to the original. The output is intended for review only.
pub(super) fn changes(s: &str, id: &str) -> Option<String> {
    let files = parse(s)?;
    let mut out = format!("[git changes · no context · exactfold get {id}]\n");
    for file in files {
        out.push_str(&file.title());
        for (i, &start) in file.blocks.iter().enumerate() {
            let end = file.blocks.get(i + 1).copied().unwrap_or(file.edits.len());
            let edits = &file.edits[start..end];
            out.push_str("@@");
            for sign in ['-', '+'] {
                if let Some(first) = edits.iter().find(|row| row.op == sign) {
                    write!(out, " {sign}{}", first.number).unwrap();
                }
            }
            out.push('\n');
            for edit in edits {
                writeln!(out, "{}{}", edit.op, edit.value).unwrap();
                if edit.no_newline {
                    out.push_str("\\ No newline at end of file\n");
                }
            }
        }
    }
    Some(out)
}

/// Names are literal keys from a parsed patch, never paths to read.
/// Select whole sections in source order. A miss or ambiguous match fails
/// before returning anything, even when some of the requested paths exist.
pub(super) fn selection(s: &str, names: &[String]) -> anyhow::Result<crate::navigation::Source> {
    use anyhow::{Context, ensure};
    use std::collections::HashSet;
    let files =
        parse(s).context("Expected a complete uncolored Git patch. Try -q or a line range.")?;
    let mut out = crate::navigation::Source::default();
    if names.is_empty() {
        for file in files {
            out.body.push_str(&file.title());
        }
        return Ok(out);
    }
    let wanted = names.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut found = HashSet::new();
    let rows = crate::lines(s);
    for f in files {
        if wanted.contains(f.name) {
            ensure!(
                found.insert(f.name),
                "Ambiguous patch path. Use --outline and a line range."
            );
            out.spans.push((f.first, f.last));
            for row in &rows[f.first - 1..f.last] {
                out.body.push_str(row);
            }
        }
    }
    ensure!(
        wanted.len() == found.len(),
        "Path missing from patch. Use the exact name from --outline."
    );
    Ok(out)
}

struct Scope {
    files: usize,
    edits: usize,
    selected: bool,
}

fn header(
    id: &str,
    files: usize,
    edits: usize,
    scope: &Scope,
    clipped: usize,
    markers: bool,
) -> String {
    let part = if scope.selected { " selected" } else { "" };
    let mut label = format!(
        "[preview git · {files}/{}{part} files · {edits}/{} edits",
        scope.files, scope.edits
    );
    if clipped > 0 {
        write!(label, " · clipped {clipped}").unwrap();
    }
    if markers {
        label.push_str(" · ! no LF");
    }
    writeln!(label, " · exactfold get {id}]").unwrap();
    label
}

fn build(id: &str, titles: &[String], choices: &[Choice], scope: &Scope) -> String {
    let mut groups = std::collections::BTreeMap::<usize, Vec<&Piece>>::new();
    let mut n = 0;
    let mut clipped = 0;
    let mut markers = false;
    for choice in choices {
        let group = groups.entry(choice.file).or_default();
        for part in &choice.parts {
            n += 1;
            clipped += usize::from(part.clipped);
            markers |= part.no_newline;
            group.push(part);
        }
    }
    let mut output = header(id, groups.len(), n, scope, clipped, markers);
    for (i, mut group) in groups {
        output.push_str(&titles[i]);
        group.sort_unstable_by_key(|row| row.index);
        for part in group {
            output.push_str(&part.text);
        }
    }
    output
}

pub(super) fn preview(s: &str, id: &str, limit: usize) -> Option<String> {
    display(parse(s)?, id, limit, false)
}

/// Keep the original patch coordinates. Parsing a sliced patch on its own
/// could accept a truncated section and would restart file ranges at 1.
pub(super) fn selected(
    s: &str,
    id: &str,
    limit: usize,
    spans: &[(usize, usize)],
) -> Option<String> {
    let mut files = parse(s)?;
    files.retain(|f| spans.binary_search(&(f.first, f.last)).is_ok());
    if files.is_empty() || files.len() != spans.len() {
        return None;
    }
    display(files, id, limit, true)
}

fn display(files: Vec<File<'_>>, id: &str, limit: usize, selected: bool) -> Option<String> {
    let scope = Scope {
        files: files.len(),
        edits: files.iter().map(|f| f.edits.len()).sum::<usize>(),
        selected,
    };
    let titles = files.iter().map(File::title).collect::<Vec<_>>();
    let mut plans = files.iter().map(File::picks).collect::<Vec<_>>();
    let mut todo = VecDeque::from(spread(&(0..files.len()).collect::<Vec<_>>()));
    let mut included = vec![false; files.len()];
    let mut used = count(&header(id, 0, 0, &scope, 0, false));
    let mut choices = Vec::new();
    let mut skipped = 0;
    while let Some(i) = todo.pop_front() {
        let left = limit.saturating_sub(used);
        if left < 5 || skipped >= 32 {
            break;
        }
        let title = if included[i] { 0 } else { count(&titles[i]) };
        let space = left.saturating_sub(title);
        if left < title {
            skipped += 1;
            continue;
        }
        let source = plans[i].pop_front();
        let parts = if let Some(pick) = source {
            let lines = 1 + usize::from(pick.1.is_some());
            if space < 8 * lines {
                skipped += 1;
                continue;
            }
            let per_line = if files.len() == 1 {
                96
            } else {
                ((limit.saturating_sub(40) / files.len()).saturating_sub(title) / lines)
                    .clamp(17, 72)
            };
            let mut rows = pair(pick, per_line);
            let mut cost = rows.iter().map(|r| count(&r.text)).sum::<usize>();
            if cost > space {
                let cap = space.saturating_sub(4) / lines;
                if cap < 9 {
                    skipped += 1;
                    continue;
                }
                rows = pair(pick, cap);
                cost = rows.iter().map(|r| count(&r.text)).sum();
            }
            if cost > space {
                skipped += 1;
                continue;
            }
            used += cost;
            rows
        } else {
            Vec::new()
        };
        skipped = 0;
        included[i] = true;
        used += title;
        choices.push(Choice {
            file: i,
            source,
            parts,
        });
        if !plans[i].is_empty() {
            todo.push_back(i);
        }
    }
    // Count the joined, final UTF-8 output. Never split a chosen old/new
    // pair just to fit the last token. Fall back if even one cannot fit.
    if choices.is_empty() {
        return None;
    }
    if choices.iter().flat_map(|x| &x.parts).any(|p| p.clipped) {
        let used = count(&build(id, &titles, &choices, &scope));
        expand(&mut choices, limit.saturating_sub(used + 1));
    }
    let whole = build(id, &titles, &choices, &scope);
    if count(&whole) <= limit {
        return Some(whole);
    }
    let (mut lo, mut hi) = (0, choices.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if crate::tokens::exceeds(&build(id, &titles, &choices[..mid], &scope), limit) {
            hi = mid - 1;
        } else {
            lo = mid;
        }
    }
    (lo > 0).then(|| build(id, &titles, &choices[..lo], &scope))
}
