//! Choose the smallest eligible view. Ordinary filtering never trades
//! correctness for an arbitrary size target. Only -b permits clipping.
use crate::{
    budget::{self, Options},
    compact, count, diff, json, python, repeat,
    storage::Fingerprint,
    text,
};
use anyhow::Result;
use std::borrow::Cow;

pub struct View<'a> {
    pub mode: &'static str,
    pub text: Cow<'a, str>,
    pub source: usize,
    pub shown: usize,
}

impl<'a> View<'a> {
    fn consider(&mut self, original: &str, id: &str, kind: &'static str, body: String) {
        if body == original {
            return;
        }
        let text = format!("[{kind} · exactfold get {id}]\n{body}");
        let n = count(&text);
        if n < self.shown && self.source - n >= 36 && (self.source - n) * 10 >= self.source {
            self.mode = kind;
            self.shown = n;
            self.text = Cow::Owned(text);
        }
    }

    pub fn replace(&mut self, mode: &'static str, value: String) {
        self.mode = mode;
        self.shown = count(&value);
        self.text = Cow::Owned(value);
    }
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
        shown: a,
    };
    if !opts.terms.is_empty() {
        let body = text::select(s, opts.terms, opts.context);
        best.replace("matches", format!("[matches · exactfold get {id}]\n{body}"));
        return best;
    }
    if let Some((old, before)) = opts.old {
        if let Some(view) = diff::inline(before, s, old) {
            best.consider(s, id, "inline diff", view);
        }
        if best.mode == "inline diff" && !s.strip_suffix('\n').unwrap_or(s).contains('\n') {
            return best;
        }
        best.consider(s, id, "diff", diff::delta(before, s, old, 2));
        if matches!(best.mode, "diff" | "inline diff") {
            return best;
        }
    } else if a < 100 {
        return best;
    }
    if let Some(paths) = compact::paths(s) {
        best.consider(s, id, "paths", paths);
    }
    if s.trim_start().starts_with(['[', '{'])
        && json::candidates(s, |mode, v| best.consider(s, id, mode, v))
    {
        return best;
    }
    let n = s.bytes().filter(|&b| b == b'\n').count();
    if (3..=100000).contains(&n) {
        let run = text::runs(s);
        if let Cow::Owned(ref v) = run {
            best.consider(s, id, "runs", v.clone());
        }
        if let Some(v) = text::prefixes(&run) {
            best.consider(s, id, "prefix", v);
        }
        if n >= 6
            && let Some(v) = compact::series(s)
        {
            best.consider(s, id, "series", v);
        }
        if (matches!(run, Cow::Borrowed(_)) || run.chars().count() * 2 > s.chars().count())
            && let Some(v) = text::numeric(s)
        {
            best.consider(s, id, "numeric", v);
        }
        if n < 10000 && s.chars().count() < 500000 {
            if let Some(v) = text::numbered(s) {
                best.consider(s, id, "numbered", v);
            }
            if let Some(v) = repeat::fold(s, previous, salt) {
                best.consider(s, id, "repeat", v);
            }
        }
    }
    best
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

pub fn python_selection(
    s: &str,
    id: &str,
    names: &[String],
    related: bool,
    budget: Option<usize>,
) -> Result<(&'static str, String)> {
    let data = python::source(s, names, related)?;
    let mode = if names.is_empty() {
        "python outline"
    } else {
        "python subset"
    };
    let complete = format!("[{mode} · exactfold get {id}]\n{}{}", data.body, data.hints);
    let Some(limit) = budget.filter(|&b| count(&complete) > b) else {
        return Ok((mode, complete));
    };
    let mut note = String::new();
    if !data.hints.is_empty() {
        let core = format!(
            "[{mode} · hints omitted · exactfold get {id}]\n{}",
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
        outline: names.is_empty().then_some(&data.body),
        spans: (!names.is_empty()).then_some(&data.spans),
        ..Default::default()
    };
    Ok(("preview", budget::preview(s, id, limit, opts)?))
}
