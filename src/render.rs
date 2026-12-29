//! Choose the smallest eligible view. Ordinary filtering never trades
//! correctness for an arbitrary size target. Only -b permits clipping.
use crate::{
    budget::{self, Options},
    compact, count, diff, json,
    navigation::{Language, Source},
    repeat,
    storage::Fingerprint,
    text,
};
use anyhow::{Context, Result};
use std::borrow::Cow;

pub struct View<'a> {
    pub mode: &'static str,
    pub text: Cow<'a, str>,
    pub source: usize,
    ceiling: usize,
    pub shown: usize,
}

impl<'a> View<'a> {
    fn consider(&mut self, original: &str, id: &str, kind: &'static str, body: String) {
        if body == original {
            return;
        }
        let caption = match kind {
            "locations" => "locations · bare line numbers repeat last path",
            "hits" => "hits · bare N: repeats last path",
            "directories" => "directories · =/ repeats last directory",
            _ => kind,
        };
        let text = format!("[{caption} · exactfold get {id}]\n{body}");
        let limit = self.ceiling.min(self.shown.saturating_sub(1));
        if let Some(n) = crate::tokens::within(&text, limit) {
            self.mode = kind;
            self.shown = n;
            self.text = Cow::Owned(text);
        }
    }

    fn compare(&mut self, s: &str, id: &str, before: &str, old: &str, context: usize) {
        if let Some(view) = diff::inline(before, s, old) {
            self.consider(s, id, "inline diff", view);
        }
        if let Some(view) = crate::edits::sparse(before, s, old) {
            self.consider(s, id, "inline edits", view);
        }
        if self.comparison() && !s.strip_suffix('\n').unwrap_or(s).contains('\n') {
            return;
        }
        self.consider(s, id, "diff", diff::delta(before, s, old, context));
    }

    fn may_alias(&self, budget: Option<usize>) -> bool {
        self.source >= 150
            && self.shown > self.source / 2
            && budget.is_none_or(|limit| limit > self.source / 6)
    }

    fn try_aliases(
        &mut self,
        s: &str,
        id: &str,
        budget: Option<usize>,
        literal: &[std::ops::Range<usize>],
    ) {
        if self.may_alias(budget)
            && !s.starts_with("diff --git ")
            && !matches!(literal, [r] if r.start == 0 && r.end == s.len())
            && let Some(body) = crate::aliases::except(s, literal)
        {
            self.consider(s, id, "aliases", body);
        }
    }

    fn comparison(&self) -> bool {
        matches!(self.mode, "diff" | "inline diff" | "inline edits")
    }

    pub fn replace(&mut self, mode: &'static str, value: String) {
        self.mode = mode;
        self.shown = count(&value);
        self.text = Cow::Owned(value);
    }
}

/// A changed pack item or a snapshot comparison asks for a diff even for
/// very short files. Try full changes first, then let the pack share space.
pub fn full_comparison(
    s: &str,
    id: &str,
    before: &str,
    old: &str,
    context: usize,
    cap: usize,
) -> Option<String> {
    let mut best = View {
        mode: "raw",
        text: Cow::Borrowed(""),
        source: 0,
        ceiling: cap,
        shown: usize::MAX,
    };
    best.compare(s, id, before, old, context);
    best.comparison().then(|| best.text.into_owned())
}

/// Before dropping edits, try smaller unified-diff context windows.
/// Keep every hunk and coordinate. This is only used under an explicit cap.
pub fn tighter_diff(
    s: &str,
    id: &str,
    before: &str,
    old: &str,
    context: usize,
    cap: usize,
) -> Option<String> {
    for n in (0..context.min(2)).rev() {
        let body = diff::delta(before, s, old, n);
        let view = format!("[diff · exactfold get {id}]\n{body}");
        if crate::tokens::within(&view, cap).is_some() {
            return Some(view);
        }
    }
    None
}

pub fn render<'a>(
    s: &'a str,
    id: &str,
    previous: &[Vec<Fingerprint>],
    salt: &[u8],
    opts: &Options,
) -> View<'a> {
    let a = count(s);
    let mut best = View {
        mode: "raw",
        text: Cow::Borrowed(s),
        source: a,
        ceiling: a
            .saturating_sub(36.max(a.div_ceil(10)))
            .min(opts.view_budget.unwrap_or(usize::MAX)),
        shown: a,
    };
    if !opts.terms.is_empty() {
        let body = text::select(s, opts.terms, opts.context);
        best.replace("matches", format!("[matches · exactfold get {id}]\n{body}"));
        return best;
    }
    if let Some((old, before)) = opts.old {
        best.compare(s, id, before, old, opts.context);
        if best.comparison() {
            return best;
        }
    } else if a < 100 {
        return best;
    }
    let locations = crate::locations::fold(s);
    // Keep capped previews, comparisons and their receipts unchanged.
    let alternative =
        if opts.old.is_none() && !opts.missing && opts.view_budget.is_none_or(|cap| a <= cap) {
            crate::locations::alternative(s, locations.as_deref())
        } else {
            None
        };
    if let Some(locations) = locations {
        best.consider(s, id, "locations", locations);
    }
    if let Some(paths) = compact::paths(s) {
        best.consider(s, id, "paths", paths);
    }
    if s.trim_start().starts_with(['[', '{'])
        // Considering JSON can only decrease shown. If aliases are already
        // ineligible, no later candidate can make them eligible again.
        && let Some(literal) = json::guarded(s, best.may_alias(opts.view_budget), |mode, v| best.consider(s, id, mode, v))
    {
        // The literal legend also works on nested JSON that cannot be
        // tabulated. Don't apply line-based log transforms to valid JSON.
        best.try_aliases(s, id, opts.view_budget, &literal);
        return best;
    }
    let mut mixed = None;
    let n = s.bytes().filter(|&b| b == b'\n').count();
    if (3..=100000).contains(&n) {
        let run = text::runs(s);
        if let Cow::Owned(ref v) = run {
            best.consider(s, id, "runs", v.clone());
        }
        if let Some(v) = text::prefixes(&run) {
            best.consider(s, id, "prefix", v);
        }
        let allow_table =
            matches!(run, Cow::Borrowed(_)) || run.chars().count() * 2 > s.chars().count();
        let (table, series) = compact::number_views(s, allow_table, n >= 6);
        if let Some(v) = series {
            best.consider(s, id, "series", v);
        }
        if let Some(v) = table {
            best.consider(s, id, "numeric", v);
        }
        if n < 10000 && s.chars().count() < 500000 {
            if let Some(v) = text::numbered(s) {
                best.consider(s, id, "numbered", v);
            }
            if let Some(v) = repeat::fold(s, previous, salt) {
                if opts.old.is_none()
                    && !opts.missing
                    && best.may_alias(opts.view_budget)
                    && let Some(alias) = crate::aliases::repeated_phrases(s, &v)
                {
                    mixed = Some(alias);
                }
                best.consider(s, id, "repeat", v);
            }
        }
    }
    best.try_aliases(s, id, opts.view_budget, &[]);
    // Compare last so an improved candidate cannot rule out the existing
    // phrase dictionary by crossing its eligibility threshold.
    if let Some(body) = mixed {
        best.consider(s, id, "repeat+aliases", body);
    }
    if let Some((kind, body)) = alternative {
        best.consider(s, id, kind, body);
    }
    best
}

/// A complete literal selection or a marked preview. The initial command
/// includes an ID even on a short match. A get caller already has that ID.
pub fn matches(
    s: &str,
    id: &str,
    opts: Options,
    receipt: bool,
) -> Result<(&'static str, String, usize)> {
    let cap = opts.view_budget.unwrap_or(usize::MAX);
    if let Some(body) = text::matches_up_to(s, opts.terms, opts.context, cap) {
        let out = if receipt {
            format!("[matches · exactfold get {id}]\n{body}")
        } else {
            body
        };
        if let Some(n) = crate::tokens::within(&out, cap) {
            return Ok(("matches", out, n));
        }
    }
    let out = budget::preview(s, id, cap, opts)?;
    let n = count(&out);
    Ok(("preview", out, n))
}

/// Apply the same full-view or preview decision for display and dry runs.
pub fn bounded<'a>(
    s: &'a str,
    id: &str,
    past: &[Vec<Fingerprint>],
    salt: &[u8],
    opts: Options,
) -> Result<View<'a>> {
    if !opts.terms.is_empty() && opts.old.is_none() && !opts.missing {
        let (mode, body, shown) = matches(s, id, opts, true)?;
        return Ok(View {
            mode,
            text: Cow::Owned(body),
            source: count(s),
            ceiling: shown,
            shown,
        });
    }
    let mut view = render(s, id, past, salt, &opts);
    let old = opts.old;
    let watch = old.is_some() || opts.missing;
    if !view.comparison()
        && let Some((old_id, before)) = old
        && let Some(cap) = opts.view_budget
        && view.source > cap
        && let Some(complete) = tighter_diff(s, id, before, old_id, opts.context, cap)
    {
        view.replace("diff", complete);
    }
    if watch && !view.comparison() {
        let msg = if let Some((old_id, before)) = old {
            format!(
                "[changed vs {old_id}, {} → {} lines; current view, no diff · exactfold get {id}]\n",
                before.split_inclusive('\n').count(),
                s.split_inclusive('\n').count()
            )
        } else {
            format!("[no prior baseline; new baseline {id}]\n")
        };
        view.replace(view.mode, msg + &view.text);
    }
    // A short template for the new version is still not a comparison.
    // Within a budget, keep old/new evidence when the full diff did not fit.
    if let Some(limit) = opts.view_budget
        && (view.shown > limit || old.is_some() && view.source > limit && !view.comparison())
    {
        view.replace("preview", budget::preview(s, id, limit, opts)?);
    }
    Ok(view)
}

/// Use a file-aware Git preview only when the caller supplied an exact
/// section boundary in a fully recognized patch.
pub fn patch_section(s: &str, id: &str, limit: usize, first: usize, last: usize) -> Option<String> {
    crate::patch::selected(s, id, limit, &[(first, last)])
}

/// Explicit Git change selection. Never silently reinterpret arbitrary text
/// as a patch. Only an explicit cap may turn it into a partial preview.
pub fn git_changes(s: &str, id: &str, limit: Option<usize>) -> Result<(&'static str, String)> {
    let changes = crate::patch::changes(s, id)
        .context("Expected a complete uncolored Git patch. Try --no-color or a line range.")?;
    if let Some(cap) = limit
        && crate::tokens::exceeds(&changes, cap)
    {
        let view = budget::preview(s, id, cap, Options::default())?;
        return Ok(("preview", view));
    }
    Ok(("git changes", changes))
}

/// Keep batches machine-readable. Only array projections can be paged and
/// a page never cuts a cell or conflates a missing value with JSON null.
pub fn json_fields(
    s: &str,
    id: &str,
    fields: json::Projection<'_>,
    budget: Option<usize>,
    header: bool,
) -> Result<(&'static str, String)> {
    if fields.each.is_none()
        && fields.skip == 0
        && let [path] = fields.paths
    {
        return json_selection(s, id, path, budget, header);
    }
    let data = fields.project(s)?;
    let name = if fields.each.is_some() {
        "JSON rows"
    } else {
        "JSON fields"
    };
    let mut full = data.body;
    let prefix = if header {
        format!("[{name} · exactfold get {id}]\n")
    } else {
        String::new()
    };
    if header {
        full.insert_str(0, &prefix);
    }
    let Some(cap) = budget.filter(|&n| crate::tokens::exceeds(&full, n)) else {
        return Ok((name, full));
    };
    anyhow::ensure!(
        fields.each.is_some(),
        "JSON fields exceed budget. Select fewer fields or raise the budget."
    );
    // Grow the page from one row. Token costs need not be monotone, so
    // retain only prefixes actually checked with their own final header.
    let total = fields.skip + data.ends.len();
    let mut lo = 1;
    let mut hi = data.ends.len().saturating_sub(1);
    let mut best = None;
    while lo <= hi {
        let n = if best.is_none() {
            1
        } else {
            lo + (hi - lo) / 2
        };
        let next = fields.skip + n;
        let mut page =
            format!("[preview JSON rows {n}/{total} · --skip-rows {next} · exactfold get {id}]\n");
        page.push_str(&full[prefix.len()..prefix.len() + data.ends[n - 1]]);
        page.push_str("]}\n");
        if crate::tokens::exceeds(&page, cap) {
            hi = n - 1;
        } else {
            best = Some(page);
            lo = n + 1;
        }
    }
    Ok((
        "preview",
        best.context(
            "A complete JSON row and header do not fit. Select fewer fields or raise the budget.",
        )?,
    ))
}

pub fn json_selection(
    s: &str,
    id: &str,
    path: &str,
    budget: Option<usize>,
    header: bool,
) -> Result<(&'static str, String)> {
    let value = json::pointer(s, path)?;
    let display = if header {
        format!("[JSON selection · exactfold get {id}]\n{value}")
    } else {
        value.clone()
    };
    if let Some(limit) = budget
        && count(&display) > limit
    {
        let v = budget::preview(
            &value,
            id,
            limit,
            Options {
                structured: false,
                note: "JSON selection",
                ..Default::default()
            },
        )?;
        return Ok(("preview", v));
    }
    Ok(("JSON selection", display))
}

/// Apply the same complete/preview rules to every language and to packs.
/// The source is parsed once even if a pack needs a smaller final allocation.
pub struct Selection {
    pub lang: Language,
    pub data: Source,
    pub outline: bool,
}
impl Selection {
    pub fn parse(lang: Language, s: &str, names: &[String], related: bool) -> Result<Self> {
        Ok(Self {
            lang,
            data: lang.source(s, names, related)?,
            outline: names.is_empty(),
        })
    }

    pub fn render(
        &self,
        s: &str,
        id: &str,
        budget: Option<usize>,
    ) -> Result<(&'static str, String)> {
        let mode = match (self.lang, self.outline) {
            (Language::Python, true) => "python outline",
            (Language::Python, false) => "python subset",
            (Language::Diff, true) => "diff outline",
            (Language::Diff, false) => "diff subset",
            (Language::Markdown, true) => "markdown outline",
            (Language::Markdown, false) => "markdown subset",
            (_, true) => "code outline",
            (_, false) => "code subset",
        };
        let kind = if self.outline { "outline" } else { "subset" };
        let title = format!("{} {kind}", self.lang.as_str());
        let data = &self.data;
        let complete = format!(
            "[{title} · exactfold get {id}]\n{}{}",
            data.body, data.hints
        );
        let Some(limit) = budget.filter(|&b| count(&complete) > b) else {
            return Ok((mode, complete));
        };
        if self.lang == Language::Diff && !self.outline {
            let view = crate::patch::selected(s, id, limit, &data.spans)
                .ok_or_else(||anyhow::anyhow!("Cannot fit a selected file and edit. Raise the budget or use get ID FIRST:LAST."))?;
            return Ok(("preview", view));
        }
        let mut note = String::new();
        if !data.hints.is_empty() {
            let core = format!(
                "[{title} · hints omitted · exactfold get {id}]\n{}",
                data.body
            );
            if count(&core) <= limit {
                return Ok((mode, core));
            }
            note.push_str(" · hints omitted");
        }
        if data.missing > 0 {
            note.push_str(&format!(" · {} missing", data.missing));
        }
        let opts = Options {
            note: &note,
            outline: self.outline.then_some(&data.body),
            spans: (!self.outline).then_some(&data.spans),
            fragments: (!data.fragments.is_empty()).then_some(&data.fragments),
            ..Default::default()
        };
        Ok(("preview", budget::preview(s, id, limit, opts)?))
    }
}
