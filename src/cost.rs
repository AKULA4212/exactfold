//! Measure emitted output with the real renderer and no snapshot store.
//! A hypothetical pipeline cost is displayed separately from measured text.
use super::Args;
use anyhow::{Result, ensure};
use clap::Parser;
use exactfold::{
    budget::{self, Options},
    count, input,
    navigation::Language,
    render,
    storage::digest,
    text,
};
use serde_json::json;
use std::fmt::Write as _;

pub(super) const PIPE: &str = " | exactfold";

#[derive(Parser)]
#[command(
    name = "exactfold cost",
    bin_name = "exactfold cost",
    about = "Compare actual view sizes and modeled readback cost without saving the input.",
    after_help = "The full and capped views are always measured independently of past calls. Add --issues, -q, -L, -s, --at, --pointer, --changes or --outline to compare a targeted view as well. Positive net values mean less text after a modeled pipe suffix. Negative values mean the original is cheaper. No filenames, input text or query values appear in the report."
)]
struct Cost {
    /// Compare these views at this token ceiling, including any retrieval header.
    #[arg(short, long, value_name = "N", default_value_t = 400)]
    budget: usize,
    /// Compare a case-insensitive, literal search. Repeat for OR.
    #[arg(short = 'q', value_name = "TEXT", group = "focus")]
    query: Vec<String>,
    /// Compare diagnostic excerpts and test summaries.
    #[arg(long, group = "focus")]
    issues: bool,
    /// Context lines for literal matches, --issues and previews.
    #[arg(short = 'C', value_name = "N", default_value_t = 2)]
    context: usize,
    /// Compare a code or document outline.
    #[arg(long, group = "focus", conflicts_with = "demo")]
    outline: bool,
    /// Compare enclosing definitions or Markdown sections at up to 64 locations.
    #[arg(
        long,
        group = "focus",
        value_name = "LINE[:COLUMN],...",
        conflicts_with = "demo"
    )]
    at: Option<super::Positions>,
    /// Compare selection by definition name or heading.
    #[arg(
        short,
        long,
        group = "focus",
        value_name = "NAME",
        conflicts_with = "demo"
    )]
    symbol: Vec<String>,
    /// Include static same-file references with a definition.
    #[arg(long, requires = "symbol")]
    related: bool,
    /// Override filename-based language detection for --outline, --at or -s.
    #[arg(long, value_enum)]
    lang: Option<Language>,
    /// Compare exact line blocks. Use a larger budget if they do not fit.
    #[arg(
        short = 'L',
        long,
        group = "focus",
        value_name = "LIST",
        conflicts_with = "demo"
    )]
    lines: Option<String>,
    /// Compare a JSON Pointer selection. Repeat for distinct fields.
    #[arg(
        short,
        long,
        group = "focus",
        value_name = "PATH",
        conflicts_with = "demo"
    )]
    pointer: Vec<String>,
    /// Project the selected fields from each element of a JSON array. Use '' for the root.
    #[arg(long, requires = "pointer", value_name = "PATH")]
    each: Option<String>,
    /// Skip N array elements, for example to continue a paged JSON result.
    #[arg(long, requires = "each", value_name = "N")]
    skip_rows: Option<usize>,
    /// Compare all signed Git edits, subject to the selected cap.
    #[arg(long, group = "focus", conflicts_with = "demo")]
    changes: bool,
    /// Generate a local example with one failed worker. Defaults to a search for FATAL.
    #[arg(long, conflicts_with = "file")]
    demo: bool,
    /// Measure JSONL tool outputs independently. Name a file or '-' explicitly.
    #[arg(long, requires="file", conflicts_with_all=["demo","focus","context","lang"])]
    replay: bool,
    /// Compare seven caps plus -b in one pass. With --demo, use 11 generated log lengths. Omit selectors and -C.
    #[arg(long, conflicts_with_all=["focus","context","lang"])]
    sweep: bool,
    /// Return counts and assumptions as JSON.
    #[arg(long)]
    json: bool,
    /// Write a self-contained interactive report to stdout. Redirect it to a .html file.
    #[arg(long, conflicts_with = "json")]
    html: bool,
    /// UTF-8 input or a pipe.
    #[arg(value_name = "FILE")]
    file: Option<String>,
}

fn demo() -> String {
    (0..240)
        .map(|i| {
            if i == 117 {
                "FATAL worker 117 could not open queue.json\n".to_owned()
            } else {
                format!(
                    "worker {i} completed job {} in {}ms\n",
                    (i * 37) % 199,
                    (i * 17 + 2) % 127
                )
            }
        })
        .collect()
}

// The estimate uses literal single-quoted arguments. No shell is invoked.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Extra readback scenario. Always include the command. Do not select
/// just the wins or assume that a targeted excerpt covers the full input.
#[derive(Clone, Copy, Default)]
pub(super) struct Continuations {
    eligible: u64,
    full: u64,
    rest: u64,
    smaller: u64,
    larger: u64,
}

impl Continuations {
    pub(super) fn measure(
        source: &str,
        id: &str,
        cap: usize,
        context: usize,
        preview: &render::View<'_>,
        restore: usize,
    ) -> Result<Self> {
        if preview.mode != "preview" || !budget::numbered_preview(&preview.text) {
            return Ok(Self::default());
        }
        // A dry run saves no receipt. Require a byte match against the
        // actual first renderer in memory, including the header.
        let (_, n) = budget::after_preview(source, id, cap, context, None, |candidate, _| {
            Ok(candidate == preview.text)
        })
        .map_err(|_| anyhow::anyhow!("Could not reproduce the plain preview"))?;
        let mut command = format!("exactfold get {id} --after-preview {cap}");
        if context != 2 {
            write!(command, " -C {context}").unwrap();
        }
        let cost = n + count(&command);
        Ok(Self {
            eligible: 1,
            full: restore as u64,
            rest: cost as u64,
            smaller: u64::from(cost < restore),
            larger: u64::from(cost > restore),
        })
    }

    pub(super) fn add(&mut self, case: Self) {
        self.eligible += case.eligible;
        self.full += case.full;
        self.rest += case.rest;
        self.smaller += case.smaller;
        self.larger += case.larger;
    }

    pub(super) fn as_json(&self, restore: u64) -> serde_json::Value {
        json!({
            "eligible":self.eligible,"smaller":self.smaller,"larger":self.larger,
            "full_tokens":self.full,"remainder_tokens":self.rest,
            "total_with_fallback":restore-self.full+self.rest
        })
    }

    pub(super) fn describe(&self, out: &mut String, cap: usize) {
        if self.eligible > 0 {
            writeln!(out,"Plain previews at {cap} ({}) · --after-preview {cap} costs {} tokens vs {} for full get, including commands. Cheaper on {}, costlier on {}.",
                self.eligible,self.rest,self.full,self.smaller,self.larger).unwrap();
        }
    }
}

struct Measurement {
    name: &'static str,
    mode: &'static str,
    shown: usize,
    command: usize,
    read: usize,
    net: i64,
    after: Continuations,
}

impl Measurement {
    fn new(
        name: &'static str,
        mode: &'static str,
        shown: usize,
        base: usize,
        suffix: &str,
        restore: usize,
    ) -> Self {
        let command = count(suffix);
        let read = if mode == "raw" { 0 } else { restore };
        Self {
            name,
            mode,
            shown,
            command,
            read,
            after: Continuations::default(),
            net: base as i64 - (command + shown) as i64,
        }
    }
    fn with_one_in_ten(&self) -> f64 {
        self.net as f64 - self.read as f64 / 10.
    }
    fn as_json(&self) -> serde_json::Value {
        let rate =
            (self.read > 0 && self.net > 0).then(|| 100. * self.net as f64 / self.read as f64);
        json!({"view":self.name,"mode":self.mode,"shown":self.shown,
            "pipe_tokens":self.command,"full_restore_tokens":self.read,"net":self.net,
            "after_preview":self.after.as_json(self.read as u64),
            "net_at_10_percent":self.with_one_in_ten(),"break_even_full_restore_percent":rate})
    }
}

impl Cost {
    fn focus_args(&self, lang: Option<Language>) -> String {
        let mut flags = PIPE.to_string();
        if self.at.is_some() || self.outline || !self.symbol.is_empty() {
            if let Some(l) = lang
                && l != Language::Python
            {
                write!(flags, " --lang {}", l.as_str()).unwrap();
            }
            if let Some(at) = &self.at {
                write!(flags, " --at {at}").unwrap();
            }
            if self.outline {
                flags.push_str(" --outline");
            }
            for term in &self.symbol {
                write!(flags, " -s {}", quoted(term)).unwrap();
            }
            if self.related {
                flags.push_str(" --related");
            }
        } else if self.issues {
            flags.push_str(" --issues");
        } else if self.changes {
            flags.push_str(" --changes");
        } else if let Some(lines) = &self.lines {
            write!(flags, " -L {lines}").unwrap();
        } else if !self.pointer.is_empty() {
            if let Some(each) = &self.each {
                write!(flags, " --each {}", quoted(each)).unwrap();
            }
            if let Some(n) = self.skip_rows {
                write!(flags, " --skip-rows {n}").unwrap();
            }
            for pointer in &self.pointer {
                write!(flags, " --pointer {}", quoted(pointer)).unwrap();
            }
        } else {
            for term in &self.query {
                write!(flags, " -q {}", quoted(term)).unwrap();
            }
        }
        flags
    }

    fn report(mut self) -> Result<String> {
        ensure!(
            self.budget >= budget::MIN,
            "--budget must be at least {}",
            budget::MIN
        );
        ensure!(
            self.lang.is_none() || self.at.is_some() || self.outline || !self.symbol.is_empty(),
            "--lang requires --outline, --at or -s"
        );
        if self.replay {
            let path = self.file.as_deref().expect("required for --replay");
            return super::replay::report(path, self.budget, self.json, self.sweep);
        }
        if self.sweep {
            if self.demo {
                return super::replay::demo(&demo(), self.budget, self.json);
            }
            let source = input::read(self.file.as_deref().unwrap_or("-"))?;
            return super::replay::single(&source, self.budget, self.json);
        }
        if self.demo && self.query.is_empty() && !self.issues {
            self.query.push("FATAL".into());
        }
        let filename = self.file.as_deref().unwrap_or("-");
        let lang = self.lang.or_else(|| Language::from_path(filename));
        let focused = self.issues
            || self.changes
            || self.at.is_some()
            || self.lines.is_some()
            || self.outline
            || !self.symbol.is_empty()
            || !self.query.is_empty()
            || !self.pointer.is_empty();
        let args = Args {
            file: "-".into(),
            query: self.query.iter().map(|q| text::fold_case(q)).collect(),
            context: self.context,
            lang: if self.at.is_some() || self.outline || !self.symbol.is_empty() {
                lang
            } else {
                None
            },
            outline: self.outline,
            symbol: self.symbol.clone(),
            related: self.related,
            pointer: self.pointer.clone(),
            each: self.each.clone(),
            skip_rows: self.skip_rows,
            changes: self.changes,
            issues: self.issues,
            at: self.at.clone(),
            lines: self.lines.clone(),
            budget: Some(self.budget),
            ..Default::default()
        };
        args.check()?;
        let source = if self.demo {
            demo()
        } else {
            input::read(filename)?
        };
        let id = digest(&source);
        let raw = render::render(&source, &id, &[], b"", &Options::default());
        let base = raw.source;
        let read = base + count(&format!("exactfold get {id}"));
        let mut rows = vec![Measurement::new(
            "ordinary", raw.mode, raw.shown, base, PIPE, read,
        )];
        let cap = if self.context == 2 {
            format!(" -b {}", self.budget)
        } else {
            format!(" -C {} -b {}", self.context, self.budget)
        };
        let capped = render::bounded(
            &source,
            &id,
            &[],
            b"",
            Options {
                view_budget: Some(self.budget),
                context: self.context,
                ..Default::default()
            },
        )?;
        let mut cap_row = Measurement::new(
            "capped",
            capped.mode,
            capped.shown,
            base,
            &format!("{PIPE}{cap}"),
            read,
        );
        let after = Continuations::measure(&source, &id, self.budget, self.context, &capped, read)?;
        cap_row.after = after;
        rows.push(cap_row);
        if focused {
            let (mode, shown) =
                if let Some((mode, display)) = args.targeted(lang, &source, &id, true)? {
                    (mode, count(&display))
                } else {
                    let v = render::bounded(
                        &source,
                        &id,
                        &[],
                        b"",
                        Options {
                            view_budget: Some(self.budget),
                            context: self.context,
                            terms: &args.query,
                            ..Default::default()
                        },
                    )?;
                    (v.mode, v.shown)
                };
            rows.push(Measurement::new(
                "targeted",
                mode,
                shown,
                base,
                &(self.focus_args(lang) + &cap),
                read,
            ));
        }
        if self.json {
            return Ok(format!(
                "{}\n",
                json!({
                    "encoding":"o200k_base","source":base,"budget":self.budget,"context":self.context,"demo":self.demo,
                    "assumptions":{"recent":false,"pipe_suffix":true,"full_restore_rate":0.1,"include_cost_report":false},
                    "views":rows.iter().map(Measurement::as_json).collect::<Vec<_>>()
                })
            ));
        }
        let label = if self.demo { "generated log" } else { "input" };
        let mut out = format!(
            "o200k_base · {base} {label} tokens · cap {} · no snapshot\n",
            self.budget
        );
        writeln!(
            out,
            "{:<10}{:<18}{:>9}{:>7}{:>10}{:>12}",
            "View", "Mode", "Shown", "Pipe", "Net", "10% reads"
        )
        .unwrap();
        for row in rows {
            writeln!(
                out,
                "{:<10}{:<18}{:>9}{:>7}{:>10}{:>12.1}",
                row.name,
                row.mode,
                row.shown,
                row.command,
                row.net,
                row.with_one_in_ten()
            )
            .unwrap();
        }
        after.describe(&mut out, self.budget);
        out.push_str("Net subtracts output and a modeled pipe. Last column also charges a full get on 10% of changed views.\n");
        out.push_str("Previews and selections can omit content. Excludes this report, caching, tool overhead and replies.\n");
        Ok(out)
    }
}

pub(super) fn run() -> Result<String> {
    let mut args = Cost::parse_from(std::env::args_os().skip(1));
    if !args.html {
        return args.report();
    }
    // Both output modes consume the same aggregate-only JSON. Escape raw
    // text delimiters even if a future report adds a field containing '<'.
    args.json = true;
    let data = args.report()?;
    let encoded = data
        .trim_end()
        .replace('&', r"\u0026")
        .replace('<', r"\u003c")
        .replace('>', r"\u003e");
    Ok(include_str!("report.html")
        .replace("{{VERSION}}", env!("CARGO_PKG_VERSION"))
        .replace("{{DATA}}", &encoded))
}
