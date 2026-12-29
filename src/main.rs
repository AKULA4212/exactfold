use anyhow::{Result, ensure};
use clap::Parser;
use exactfold::{
    budget::{self, Options},
    count, input,
    navigation::Language,
    position::Positions,
    render, repeat,
    storage::{self, Store, digest, unchanged},
    text,
};
use rusqlite::TransactionBehavior;
use sha2::{Digest, Sha256};
use std::env;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;
mod cost;
mod mcp;
mod pack;
mod project;
use exactfold::ranges;
mod reader;
mod recall;
mod replay;
mod runner;

#[derive(Parser, Debug, Default)]
#[cfg_attr(test, derive(PartialEq, Eq))]
#[command(
    name = "exactfold",
    disable_version_flag = true,
    about = "Local, token-counted views with byte-exact recall",
    override_usage = "exactfold [OPTIONS] [FILE|-]\n       exactfold run [OPTIONS] -- COMMAND [ARG]...\n       exactfold pack [--delta|--issues|-q TEXT|--outline|-s NAME] [-b N] FILE...\n       exactfold mcp --root PATH\n       exactfold cost [-b N] [--sweep] [--json|--html] [--demo|--replay FILE|FILE|-]\n       exactfold save [-k KEY] [FILE|-]\n       exactfold recent [--limit N] [--json]\n       exactfold find TEXT [-b N] [--offset N]\n       exactfold get ID|last|@KEY [N|FIRST:LAST,...] [--chars A:B] [OPTIONS]\n       exactfold stats [--all] [--json]\n       exactfold doctor [--json] | purge | init",
    after_help = "Read UTF-8 input from a file or stdin. Use -b to request a partial preview. Search results are excerpts. Snapshots are scoped by EXACTFOLD_SESSION or CODEX_THREAD_ID. Omit sensitive data. The o200k_base vocabulary is embedded. Try exactfold run --help."
)]
struct Args {
    /// Print the version number.
    #[arg(short = 'V', long)]
    version: bool,
    /// Literal match, case insensitive. Repeat for OR.
    #[arg(short = 'q', value_name = "TEXT", group = "mode")]
    query: Vec<String>,
    /// Excerpt likely diagnostics and test summaries. -b permits a partial preview.
    #[arg(long, group = "mode")]
    issues: bool,
    /// On get ID, read the rest of a plain -b N preview or the remaining --issues evidence. Match its -C.
    #[arg(long, value_name = "N")]
    after_preview: Option<usize>,
    /// Context lines for literal matches, --issues and previews. Maximum context for diffs.
    #[arg(short = 'C', default_value_t = 2, value_name = "N")]
    context: usize,
    /// Save a starting point and print only a receipt.
    #[arg(long, group = "mode", value_name = "KEY")]
    baseline: Option<String>,
    /// Compare to the last call with this label, then advance it.
    #[arg(short, long, group = "mode", value_name = "KEY")]
    key: Option<String>,
    /// Compare input or a get result to a saved ID, last or @KEY. Does not advance the label.
    #[arg(long, group = "mode", value_name = "REF")]
    against: Option<String>,
    /// Explicitly allow a partial preview, including its header. Minimum 80.
    #[arg(short, long, value_name = "N")]
    budget: Option<usize>,
    /// Select exact line blocks, e.g. 3,8:12,55. The entire result must fit the cap.
    #[arg(short = 'L', long, group = "mode", value_name = "LIST")]
    lines: Option<String>,
    /// Select JSON by RFC 6901 pointer, e.g. /entries/1/id. Repeat for distinct fields.
    #[arg(short, long, group = "mode", value_name = "PATH")]
    pointer: Vec<String>,
    /// Project the selected fields from each element of a JSON array. Use '' for the root.
    #[arg(long, requires = "pointer", value_name = "PATH")]
    each: Option<String>,
    /// Skip N array elements, for example to continue a paged JSON result.
    #[arg(long, requires = "each", value_name = "N")]
    skip_rows: Option<usize>,
    /// Show the signed edits and file metadata in a Git patch, without unchanged lines.
    #[arg(long, group = "mode")]
    changes: bool,
    /// Override filename or saved language for --outline, --at or -s. Stdin detects Git patches, otherwise Python.
    #[arg(long, value_enum)]
    lang: Option<Language>,
    /// List code definitions, Markdown headings or files in a Git patch.
    #[arg(long, group = "mode")]
    outline: bool,
    /// Enclosing definitions or Markdown sections at up to 64 comma-separated locations. Lines and Unicode scalar columns start at 1.
    #[arg(long, group = "mode", value_name = "LINE[:COLUMN],...")]
    at: Option<Positions>,
    /// Select a definition, Markdown heading or exact path in a Git patch. Repeat for OR.
    #[arg(short, long, group = "mode", value_name = "NAME")]
    symbol: Vec<String>,
    /// Include static same-file references with -s.
    #[arg(long, requires = "symbol")]
    related: bool,
    /// Do not compare with recent output.
    #[arg(long,conflicts_with_all=["key","against"])]
    independent: bool,
    /// Count input tokens only, without reading or writing snapshots.
    #[arg(long = "count", group = "mode")]
    only_count: bool,
    /// Include every session on this login in stats.
    #[arg(long)]
    all: bool,
    /// Output machine-readable stats.
    #[arg(long)]
    json: bool,
    #[arg(default_value = "-", value_name = "FILE")]
    file: String,
    #[arg(value_name = "ID")]
    id: Option<String>,
    /// A single range or a comma-separated list of up to 64 line ranges.
    #[arg(value_name = "LINES")]
    range: Option<String>,
    /// Exact 1-based Unicode scalar range for get, across the snapshot or within one selected line.
    #[arg(long, value_name = "A:B")]
    chars: Option<String>,
}

fn valid_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
fn valid_ref(id: &str) -> bool {
    valid_id(id) || id == "last" || id.strip_prefix('@').is_some_and(|x| !x.is_empty())
}
fn scoped_key(key: &str) -> Result<String> {
    Ok(digest(
        [
            env::current_dir()?.as_os_str().as_bytes(),
            b"\0",
            key.as_bytes(),
        ]
        .concat(),
    ))
}
/// Authorize continuation and reuse only after the output stream accepts
/// every byte. Never hold the database lock while writing to a slow pipe.
#[derive(Default)]
struct Delivery {
    visible: Option<(String, Vec<storage::Fingerprint>)>,
    receipt: Option<(String, storage::Preview)>,
    connection: Option<(rusqlite::Connection, String)>,
}

impl Delivery {
    fn preview(&mut self, args: &Args, id: &str, text: &str, status: Option<&str>) {
        let Some(cap) = args.budget else {
            return;
        };
        if !budget::numbered_preview(text) {
            return;
        }
        // Every nonzero exit and signal label has the same measured
        // width. Normalize just the generated status for replay.
        let canonical;
        let display = if let Some(label) = status {
            if !text.lines().next().is_some_and(|h| h.contains(label)) {
                return;
            }
            canonical = text.replacen(label, "exit 1", 1);
            &canonical
        } else {
            text
        };
        let mut preview = storage::Preview::new(cap, args.context, args.issues);
        preview.observe(display, status.is_some());
        self.receipt = Some((id.to_owned(), preview));
    }

    // Keep an idle connection across stdout, never a transaction. The
    // second write must still tolerate concurrent eviction and purge.
    fn stage<T>(&mut self, f: impl FnOnce(&Store, &str, &mut Self) -> Result<T>) -> Result<T> {
        let (thread, _) = session()?;
        let mut conn = storage::open()?;
        let output = transaction(&mut conn, &thread, |db, thread| f(db, thread, self))?;
        self.reuse(conn, thread);
        Ok(output)
    }

    fn reuse(&mut self, conn: rusqlite::Connection, thread: String) {
        if self.receipt.is_some() || self.visible.is_some() {
            self.connection = Some((conn, thread));
        }
    }

    fn finish(self) -> Result<()> {
        let Some((mut conn, thread)) = self.connection else {
            debug_assert!(self.receipt.is_none() && self.visible.is_none());
            return Ok(());
        };
        transaction(&mut conn, &thread, |db, _| {
            if let Some((id, proof)) = self.receipt
                && db.retained(&id)?
            {
                db.remember_preview(&id, proof)?;
            }
            if let Some((scope, lines)) = self.visible {
                db.remember(&scope, &lines)?;
            }
            Ok(())
        })
    }
}

/// Commit the snapshot, latest label and ledger before returning a render.
struct Pending {
    text: String,
    mode: String,
    source: usize,
    shown: usize,
    save: Option<(storage::Encoded, Option<String>)>,
}
impl Pending {
    fn new(mode: &str, text: String, source: usize, shown: usize) -> Self {
        Self {
            text,
            mode: mode.into(),
            source,
            shown,
            save: None,
        }
    }

    fn from_snapshot(
        mode: &str,
        text: String,
        snapshot: storage::Encoded,
        source: usize,
        key: Option<String>,
    ) -> Self {
        let shown = count(&text);
        let mut result = Self::new(mode, text, source, shown);
        result.save = Some((snapshot, key));
        result
    }

    fn commit(self, db: &Store) -> Result<String> {
        if let Some((snapshot, key)) = self.save {
            db.persist(&snapshot)?;
            if let Some(key) = key {
                db.track(&key, snapshot.id(), false)?;
            }
        }
        db.record(&self.mode, self.source, self.shown)?;
        Ok(self.text)
    }
}

impl Args {
    // Most pipelines pass stdin or one path. Avoid constructing the full
    // help and option grammar for this small, unambiguous subset. Defer
    // anything else (including all errors) to the normal clap parser.
    fn common(mut words: impl Iterator<Item = std::ffi::OsString>) -> Option<Self> {
        let mut args = Self {
            context: 2,
            file: "-".into(),
            ..Self::default()
        };
        while let Some(word) = words.next() {
            match word.to_str()? {
                "--count" if !args.only_count && !args.issues => args.only_count = true,
                "--issues" if !args.issues && !args.only_count => args.issues = true,
                "--independent" if !args.independent => args.independent = true,
                "--version" | "-V" if !args.version => args.version = true,
                "-b" | "--budget" if args.budget.is_none() => {
                    let amount = words.next()?;
                    let n = amount.to_str()?;
                    if !n.bytes().all(|c| c.is_ascii_digit()) {
                        return None;
                    }
                    args.budget = Some(n.parse().ok()?);
                }
                path if !path.is_empty() && (!path.starts_with('-') || path == "-") => {
                    if words.next().is_some() {
                        return None;
                    }
                    args.file = word.into_string().ok()?;
                    break;
                }
                _ => return None,
            }
        }
        Some(args)
    }

    fn check(&self) -> Result<()> {
        let cmd = self.file.as_str();
        let data = !matches!(cmd, "stats" | "init" | "purge");
        let get = cmd == "get";
        if !get && self.lang.or_else(|| Language::from_path(cmd)) == Some(Language::Python) {
            ensure!(
                self.symbol
                    .iter()
                    .all(|s| exactfold::navigation::valid_python(s)),
                "Invalid Python name"
            );
        }
        if let Some(b) = self.budget {
            ensure!(
                b >= budget::MIN && data && !self.only_count,
                "--budget is for text views and must be at least {}",
                budget::MIN
            );
        }
        // With exclusive selector groups, clap can waive a requires= rule
        // when an incompatible selector wins. Reject silently ignored flags.
        ensure!(
            !self.related || !self.symbol.is_empty(),
            "--related requires -s"
        );
        if let Some(ref id) = self.against {
            ensure!(
                valid_ref(id),
                "--against requires a snapshot ID, last or @KEY"
            );
        }
        ensure!(
            cmd == "stats" || !self.all && !self.json,
            "--all and --json require stats"
        );
        let view_mode = self.issues
            || self.changes
            || self.at.is_some()
            || self.lines.is_some()
            || !self.pointer.is_empty()
            || self.against.is_some()
            || !self.query.is_empty()
            || self.outline
            || !self.symbol.is_empty();
        if let Some(n) = self.after_preview {
            ensure!(
                get && n >= budget::MIN
                    && self.range.is_none()
                    && self.chars.is_none()
                    && (self.issues || !view_mode)
                    && self.id.as_deref().is_some_and(valid_id),
                "Use --after-preview with get ID [--issues] and a previous budget of at least {}",
                budget::MIN
            );
        }
        let write_mode = self.key.is_some() || self.baseline.is_some() || self.only_count;
        ensure!(
            get == self.id.is_some()
                && self.id.as_deref().is_none_or(valid_ref)
                && ((self.range.is_none() && self.chars.is_none()) || get && !view_mode)
                && (self.chars.is_none() || self.range.as_ref().is_none_or(|r| !r.contains(',')))
                && (data || !view_mode)
                && (data && !get || !write_mode)
                && (self.lang.is_none()
                    || self.at.is_some()
                    || self.outline
                    || !self.symbol.is_empty())
                && self.symbol.iter().all(|s| !s.trim().is_empty())
                && self.query.iter().all(|s| !s.is_empty())
                && self.key.as_deref() != Some("")
                && self.baseline.as_deref() != Some(""),
            "invalid argument combination"
        );
        Ok(())
    }

    fn targeted(
        &self,
        lang: Option<Language>,
        s: &str,
        id: &str,
        header: bool,
    ) -> Result<Option<(&'static str, String)>> {
        if self.issues {
            return exactfold::issues::render(s, id, self.context, self.budget, header, None)
                .map(Some);
        }
        let list = self
            .lines
            .as_ref()
            .or_else(|| self.range.as_ref().filter(|r| r.contains(',')));
        if let Some(spec) = list {
            let prefix = if header {
                format!("[lines · exactfold get {id}]\n")
            } else {
                String::new()
            };
            let out = ranges::selected(s, spec, prefix)?;
            if let Some(limit) = self.budget {
                ensure!(
                    exactfold::tokens::within(&out, limit).is_some(),
                    "Exact line selection exceeds budget. Narrow the ranges or raise the budget."
                );
            }
            return Ok(Some(("lines", out)));
        }
        if self.changes {
            return render::git_changes(s, id, self.budget).map(Some);
        }
        if !self.pointer.is_empty() {
            let paths = self.pointer.iter().map(String::as_str).collect::<Vec<_>>();
            let fields = exactfold::json::Projection {
                paths: &paths,
                each: self.each.as_deref(),
                skip: self.skip_rows.unwrap_or_default(),
            };
            return render::json_fields(s, id, fields, self.budget, header).map(Some);
        }
        if let Some(at) = &self.at {
            return at
                .render(Language::infer(lang, s), s, id, self.budget)
                .map(Some);
        }
        if self.outline || !self.symbol.is_empty() {
            return render::Selection::parse(
                Language::infer(lang, s),
                s,
                &self.symbol,
                self.related,
            )?
            .render(s, id, self.budget)
            .map(Some);
        }
        Ok(None)
    }

    fn recall(&self, db: &Store, id: &str, delivery: &mut Delivery) -> Result<String> {
        let raw = db.require(id)?;
        if let Some(previous) = self.after_preview {
            let proofs = db.load_preview(
                id,
                storage::Preview::new(previous, self.context, self.issues),
            )?;
            let confirm = |view: &str, failed| proofs.confirm(view, failed);
            let (text, n) = if self.issues {
                let (_, out) = exactfold::issues::checked_after_preview(
                    &raw,
                    id,
                    previous,
                    self.context,
                    self.budget,
                    confirm,
                )?;
                let n = count(&out);
                (out, n)
            } else {
                budget::after_preview(&raw, id, previous, self.context, self.budget, confirm)?
            };
            db.record("read", 0, n)?;
            return Ok(text);
        }
        if let Some(base) = &self.against {
            return recall::compare(db, id, &raw, base, self.context, self.budget);
        }
        let lang = if self.lang.is_none()
            && (self.at.is_some() || self.outline || !self.symbol.is_empty())
        {
            db.language(id)?
        } else {
            self.lang
        };
        if let Some((mode, out)) = self.targeted(lang, &raw, id, false)? {
            if mode == "issues/preview" {
                delivery.preview(self, id, &out, None);
            }
            db.record("read", 0, count(&out))?;
            return Ok(out);
        }
        if let Some(interval) = &self.chars {
            let input = match &self.range {
                Some(r) => {
                    let (a, b) = ranges::interval(r)?;
                    ensure!(a == b, "Use a single line N:N with --chars, or omit N:N");
                    ranges::exact(&raw, r, true)?
                }
                None => &raw,
            };
            let part = ranges::exact(input, interval, false)?;
            let n = exactfold::tokens::within(part, self.budget.unwrap_or(usize::MAX)).ok_or_else(
                || {
                    anyhow::anyhow!(
                        "Exact range exceeds budget. Narrow --chars or raise the budget."
                    )
                },
            )?;
            db.record("read", 0, n)?;
            return Ok(part.to_owned());
        }
        let opts = Options {
            terms: &self.query,
            context: self.context,
            view_budget: self.budget,
            ..Default::default()
        };
        if !self.query.is_empty() {
            let (_, out, n) = render::matches(&raw, id, opts, false)?;
            db.record("read", 0, n)?;
            return Ok(out);
        }
        let (s, first) = if let Some(interval) = &self.range {
            // Legacy line ranges with a high endpoint past EOF stop at
            // the last available line. Only strict --chars rejects overshoot.
            let (first, last) = ranges::interval(interval)?;
            let mut rows = raw.split_inclusive('\n');
            let start = rows.by_ref().take(first - 1).map(str::len).sum::<usize>();
            ensure!(start < raw.len(), "Range outside snapshot");
            let len = rows.take(last - first + 1).map(str::len).sum::<usize>();
            (&raw[start..start + len], first)
        } else {
            (raw.as_str(), 1)
        };
        // Stored estimates never decide whether to bypass an explicit cap.
        let amount = match self.budget {
            Some(limit) => exactfold::tokens::within(s, limit),
            None if self.range.is_none() => Some(db.costs(id, &raw)?.0),
            None => Some(count(s)),
        };
        if let Some(n) = amount {
            db.record("read", 0, n)?;
            return Ok(if self.range.is_none() {
                raw
            } else {
                s.to_owned()
            });
        }
        let limit = self.budget.expect("unbounded get returned above");
        if self.range.is_some()
            && s.starts_with("diff --git ")
            && let Some(view) = render::patch_section(
                &raw,
                id,
                limit,
                first,
                first + s.split_inclusive('\n').count() - 1,
            )
        {
            db.record("read", 0, count(&view))?;
            return Ok(view);
        }
        let out = budget::preview(
            s,
            id,
            limit,
            Options {
                first,
                structured: self.range.is_none(),
                ..opts
            },
        )?;
        if self.range.is_none() {
            delivery.preview(self, id, &out, None);
        }
        db.record("read", 0, count(&out))?;
        Ok(out)
    }

    fn view(&self, s: String, delivery: &mut Delivery) -> Result<String> {
        // The text can disambiguate stdin (a Git patch or a Python module).
        // Validate and render explicit selectors before opening the store.
        if self.issues
            || self.changes
            || self.at.is_some()
            || self.lines.is_some()
            || self.outline
            || !self.symbol.is_empty()
            || !self.pointer.is_empty()
        {
            let lang = if self.changes {
                Some(Language::Diff)
            } else {
                self.lang.or_else(|| Language::from_path(&self.file))
            };
            let lang = if self.at.is_some() || self.outline || !self.symbol.is_empty() {
                Some(Language::infer(lang, &s))
            } else {
                lang
            };
            let id = digest(&s);
            let (mode, out) = self
                .targeted(lang, &s, &id, true)?
                .expect("explicit selector");
            let n = count(&s);
            let snapshot = storage::Encoded::new(&id, &s, n, lang)?;
            if mode == "issues/preview" {
                delivery.preview(self, &id, &out, None);
            }
            let prepared = Pending::from_snapshot(mode, out, snapshot, n, None);
            return delivery.stage(|db, _, _| prepared.commit(db));
        }
        // Advancing a shared label is a read-modify-write operation. Serialize
        // it from the first lookup so two comparisons cannot use a stale base.
        if self.key.is_some() || self.against.is_some() {
            return delivery
                .stage(|db, thread, delivery| self.prepare(db, s, thread, delivery)?.commit(db));
        }
        let (thread, _) = session()?;
        let mut conn = storage::open()?;
        let db = Store {
            db: &conn,
            ns: namespace(&thread),
        };
        // A recent-output lookup is advisory. Concurrent renders may both
        // show the same lines in full, but cannot claim to have seen output
        // from an uncommitted view.
        let prepared = self.prepare(&db, s, &thread, delivery)?;
        let answer = transaction(&mut conn, &thread, |db, _| prepared.commit(db))?;
        delivery.reuse(conn, thread);
        Ok(answer)
    }

    fn prepare(
        &self,
        db: &Store,
        s: String,
        thread: &str,
        delivery: &mut Delivery,
    ) -> Result<Pending> {
        let id = digest(&s);
        let lang = self.lang.or_else(|| Language::from_path(&self.file));
        let cwd = env::current_dir()?;
        if let Some(label) = &self.baseline {
            ensure!(!s.is_empty(), "Refusing to checkpoint an empty source");
            let n = count(&s);
            let snapshot = storage::Encoded::new(&id, &s, n, lang)?;
            let msg = format!(
                "[baseline stored: {} lines, exactfold get {id}]\n",
                s.split_inclusive('\n').count()
            );
            return Ok(Pending::from_snapshot(
                "baseline",
                msg,
                snapshot,
                n,
                Some(scoped_key(label)?),
            ));
        }
        let key = self.key.as_deref().map(scoped_key).transpose()?;
        let prior_id = if let Some(k) = &key {
            db.tracked_id(k)?
        } else {
            self.against
                .as_deref()
                .map(|r| recall::resolve(db, r))
                .transpose()?
        };
        let previous = match prior_id {
            Some(prior) if prior == id => {
                if db.confirm(&id, &s)? {
                    let (a, b) = db.costs(&id, &s)?;
                    if let Some(k) = &key {
                        db.track(k, &id, true)?;
                    }
                    return Ok(Pending::new("watch/unchanged", unchanged(&id), a, b));
                }
                ensure!(self.against.is_none(), storage::MISSING);
                None
            }
            Some(prior) => {
                let value = db.fetch(&prior)?;
                ensure!(value.is_some() || self.against.is_none(), storage::MISSING);
                value.map(|s| (prior, s))
            }
            None => None,
        };
        let old = previous
            .as_ref()
            .map(|(id, text)| (id.as_str(), text.as_str()));
        let watch = key.is_some() || self.against.is_some();
        let scope = digest(cwd.as_os_str().as_bytes());
        let recent = !thread.is_empty() && !self.independent && !watch && self.query.is_empty();
        let past = if recent {
            db.recent(&scope)?
        } else {
            Vec::new()
        };
        let salt = Sha256::digest(thread.as_bytes());
        let opts = Options {
            terms: &self.query,
            context: self.context,
            old,
            missing: watch && old.is_none(),
            view_budget: self.budget,
            ..Default::default()
        };
        let view = render::bounded(&s, &id, &past, &salt, opts)?;
        if recent && view.mode != "preview" {
            let ids = repeat::visible(&s, view.mode, &view.text, &salt);
            if !ids.is_empty() {
                delivery.visible = Some((scope, ids));
            }
        }
        if !watch && view.mode == "preview" && self.query.is_empty() {
            delivery.preview(self, &id, &view.text, None);
        }
        let save = if watch || view.mode != "raw" {
            Some((storage::Encoded::new(&id, &s, view.source, lang)?, key))
        } else {
            None
        };
        let mode = if watch {
            format!("watch/{}", view.mode)
        } else {
            view.mode.to_owned()
        };
        let (source, shown) = (view.source, view.shown);
        let text = match view.text {
            std::borrow::Cow::Borrowed(_) => s,
            std::borrow::Cow::Owned(out) => out,
        };
        Ok(Pending {
            text,
            mode,
            source,
            shown,
            save,
        })
    }
}

fn run(mut args: Args, delivery: &mut Delivery) -> Result<String> {
    if args.version {
        return Ok(concat!(env!("CARGO_PKG_VERSION"), "\n").into());
    }
    args.check()?;
    for q in &mut args.query {
        *q = text::fold_case(q);
    }
    // Never block other writers while waiting for the end of a pipeline.
    let cmd = args.file.as_str();
    let raw = match cmd {
        "init" => {
            ensure!(
                count("Hello, world!") == 4 && count("hello") == 1,
                "Vocabulary self-test failed"
            );
            return Ok("o200k_base ready\n".into());
        }
        "stats" | "purge" | "get" => String::new(),
        _ => input::read(cmd)?,
    };
    if args.only_count {
        return Ok(format!("{}\n", count(&raw)));
    }
    if !matches!(cmd, "stats" | "purge" | "get") {
        return args.view(raw, delivery);
    }
    delivery.stage(|db, _, delivery| match cmd {
        "stats" => db.report(args.all, args.json),
        "purge" => db.purge(),
        "get" => args.recall(
            db,
            &recall::resolve(db, args.id.as_ref().unwrap())?,
            delivery,
        ),
        _ => unreachable!(),
    })
}

fn session() -> Result<(String, &'static str)> {
    for (name, kind) in [
        ("EXACTFOLD_SESSION", "explicit"),
        ("CODEX_THREAD_ID", "codex"),
    ] {
        if let Some(raw) = env::var_os(name).filter(|s| !s.is_empty()) {
            let value = raw
                .into_string()
                .map_err(|_| anyhow::anyhow!("{name} must be UTF-8"))?;
            return Ok((
                if kind == "explicit" {
                    format!("\0named:{value}")
                } else {
                    value
                },
                kind,
            ));
        }
    }
    Ok((String::new(), "local"))
}

fn namespace(thread: &str) -> String {
    digest(if thread.is_empty() { "local" } else { thread })
}

fn with_store<T>(f: impl FnOnce(&Store, &str) -> Result<T>) -> Result<T> {
    let (thread, _) = session()?;
    transaction(&mut storage::open()?, &thread, f)
}

fn transaction<T>(
    conn: &mut rusqlite::Connection,
    thread: &str,
    f: impl FnOnce(&Store, &str) -> Result<T>,
) -> Result<T> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let db = Store {
        db: &tx,
        ns: namespace(thread),
    };
    let output = f(&db, thread)?;
    tx.commit()?;
    Ok(output)
}

fn write_output(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

fn main() -> ExitCode {
    // SAFETY: set once while single-threaded, before opening any output files.
    let inherited = unsafe { libc::umask(0o077) };
    let command = env::args_os().nth(1);
    let mut code = 0;
    let mut delivery = Delivery::default();
    let result = match command.as_deref().and_then(|s| s.to_str()) {
        Some("run") => runner::run(inherited, &mut code, &mut delivery),
        Some("mcp") => mcp::run(),
        Some("pack") => pack::run(),
        Some("cost") => cost::run(),
        Some("save") => recall::save(),
        Some("recent") => recall::recent(),
        Some("find") => recall::find(),
        Some("doctor") => recall::doctor(&mut code),
        _ => run(
            Args::common(env::args_os().skip(1)).unwrap_or_else(Args::parse),
            &mut delivery,
        ),
    };
    let failure = if code == 0 { 2 } else { code };
    match result {
        Ok(text) => match write_output(&text) {
            Ok(()) => match delivery.finish() {
                Ok(()) => ExitCode::from(code),
                Err(e) => {
                    eprintln!("exactfold: Output written but readback history failed: {e:#}");
                    ExitCode::from(failure)
                }
            },
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::from(code.max(1)),
            Err(e) => {
                eprintln!("exactfold: {e}");
                ExitCode::from(failure)
            }
        },
        Err(e) => {
            eprintln!("exactfold: {e:#}");
            ExitCode::from(failure)
        }
    }
}

#[cfg(test)]
mod argument_tests {
    use super::*;
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    fn compare(words: &[&str]) {
        if let Some(short) = Args::common(words.iter().map(OsString::from)) {
            let parsed =
                Args::try_parse_from(std::iter::once("exactfold").chain(words.iter().copied()))
                    .unwrap_or_else(|_| panic!("Unexpected shortcut for {words:?}"));
            assert_eq!(parsed, short, "{words:?}");
        }
    }

    #[test]
    fn frequent_invocations_match_the_full_parser() {
        let options = [
            "--issues",
            "--count",
            "--independent",
            "-V",
            "-b",
            "--budget",
            "--",
            "-q",
        ];
        compare(&[]);
        for file in [
            "-",
            "example.rs",
            "с пробелами",
            ".config",
            "get",
            "stats",
            "0",
            "",
        ] {
            compare(&[file]);
            for a in options {
                compare(&[a]);
                compare(&[a, file]);
                for b in options {
                    compare(&[a, b]);
                    compare(&[a, b, file]);
                    compare(&[a, b, "400", file]);
                    compare(&[a, "00080", b, file]);
                }
            }
        }
    }

    #[test]
    fn leave_errors_and_ambiguous_values_to_clap() {
        for args in [
            &["--count", "--count"][..],
            &["--count", "--issues"],
            &["--independent", "--independent"],
            &["-b", "80", "--budget", "400"],
            &["-b", "-5"],
            &["-b", "999999999999999999999999999999"],
            &["-b", ""],
            &["--", "--file"],
            &["-b"],
            &["--help"],
            &["--count", "a", "b"],
            &["get", "@last", "--issues"],
        ] {
            assert!(Args::common(args.iter().map(OsString::from)).is_none());
        }
        let name = OsString::from_vec(vec![0xff]);
        assert!(Args::common(std::iter::once(name)).is_none());
    }
}
