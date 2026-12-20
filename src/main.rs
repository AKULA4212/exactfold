use anyhow::{Result, bail, ensure};
use clap::Parser;
use exactfold::{
    budget::{self, Options},
    count, input, lines, render, repeat,
    storage::{self, Store, digest, unchanged},
    text,
};
use rusqlite::TransactionBehavior;
use sha2::{Digest, Sha256};
use std::env;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(
    name = "exactfold",
    disable_version_flag = true,
    about = "Local, token-counted views with byte-exact recall",
    override_usage = "exactfold [OPTIONS] [FILE|-]\n       exactfold get ID [FIRST:LAST] [OPTIONS]\n       exactfold stats [--all] [--json]\n       exactfold purge | init",
    after_help = "Read UTF-8 input from a file or stdin. Only -b permits clipping. Stored snapshots are private to the login and scoped by CODEX_THREAD_ID. Omit sensitive data. The o200k_base vocabulary is embedded; init checks it offline."
)]
struct Args {
    /// Print the version number.
    #[arg(short = 'V', long)]
    version: bool,
    /// Literal match, case insensitive. Repeat for OR.
    #[arg(short = 'q', value_name = "TEXT", group = "mode")]
    query: Vec<String>,
    /// Context lines for literal matches and previews.
    #[arg(short = 'C', default_value_t = 2, value_name = "N")]
    context: usize,
    /// Save a starting point and print only a receipt.
    #[arg(long, group = "mode", value_name = "KEY")]
    baseline: Option<String>,
    /// Compare to the last call with this label, then advance it.
    #[arg(short, long, group = "mode", value_name = "KEY")]
    key: Option<String>,
    /// Compare with a fixed snapshot without advancing a label.
    #[arg(long, group = "mode", value_name = "ID")]
    against: Option<String>,
    /// Explicitly allow a partial preview, including its header. Minimum 80.
    #[arg(short, long, value_name = "N")]
    budget: Option<usize>,
    /// Select JSON by RFC 6901 pointer, e.g. /entries/1/id.
    #[arg(long, group = "mode", value_name = "PATH")]
    pointer: Option<String>,
    /// Show Python definitions and their line ranges.
    #[arg(long, group = "mode")]
    outline: bool,
    /// Select Python definitions by name or qualified path. May repeat.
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
    #[arg(value_name = "FIRST:LAST")]
    range: Option<String>,
}

fn valid_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
fn valid_name(name: &str) -> bool {
    name.split('.').all(|segment| {
        let mut chars = segment.chars();
        chars
            .next()
            .is_some_and(|c| c == '_' || unicode_ident::is_xid_start(c))
            && chars.all(unicode_ident::is_xid_continue)
    })
}

impl Args {
    fn check(&self) -> Result<()> {
        let cmd = self.file.as_str();
        let data = !matches!(cmd, "stats" | "init" | "purge");
        let get = cmd == "get";
        if let Some(b) = self.budget {
            ensure!(
                b >= budget::MIN && data && !self.only_count,
                "--budget is for text views and must be at least {}",
                budget::MIN
            );
        }
        if let Some(ref id) = self.against {
            ensure!(valid_id(id), "--against requires a snapshot ID");
        }
        ensure!(
            cmd == "stats" || !self.all && !self.json,
            "--all and --json require stats"
        );
        let view_mode = self.pointer.is_some()
            || !self.query.is_empty()
            || self.outline
            || !self.symbol.is_empty();
        let write_mode = self.key.is_some()
            || self.against.is_some()
            || self.baseline.is_some()
            || self.only_count;
        ensure!(
            get == self.id.is_some()
                && self.id.as_deref().is_none_or(valid_id)
                && (self.range.is_none() || get && !view_mode)
                && (data || !view_mode)
                && (data && !get || !write_mode)
                && self.symbol.iter().all(|s| valid_name(s))
                && self.query.iter().all(|s| !s.is_empty())
                && self.key.as_deref() != Some("")
                && self.baseline.as_deref() != Some(""),
            "invalid argument combination"
        );
        Ok(())
    }

    fn targeted(&self, s: &str, id: &str, header: bool) -> Result<Option<(&'static str, String)>> {
        if let Some(path) = &self.pointer {
            return render::json_selection(s, id, path, self.budget, header).map(Some);
        }
        if self.outline || !self.symbol.is_empty() {
            return render::python_selection(s, id, &self.symbol, self.related, self.budget)
                .map(Some);
        }
        Ok(None)
    }

    fn recall(&self, db: &Store, id: &str) -> Result<String> {
        let raw = db.require(id)?;
        if let Some((_, out)) = self.targeted(&raw, id, false)? {
            db.record("read", 0, count(&out))?;
            return Ok(out);
        }
        if self.range.is_none() && self.query.is_empty() {
            let (total, _) = db.costs(id, &raw)?;
            if self.budget.is_none_or(|b| total <= b) {
                db.record("read", 0, total)?;
                return Ok(raw);
            }
        }
        let mut first = 1;
        let mut s = raw.as_str();
        if let Some(interval) = &self.range {
            let Some((x, y)) = interval.split_once(':') else {
                bail!("Use 1-based FIRST:LAST")
            };
            let index = |t: &str| -> Result<usize> {
                ensure!(
                    !t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit()),
                    "Use 1-based FIRST:LAST"
                );
                t.parse()
                    .map_err(|_| anyhow::anyhow!("Use 1-based FIRST:LAST"))
            };
            first = index(x)?;
            let last = index(y)?;
            ensure!(first <= last, "Use 1-based FIRST:LAST");
            let data = lines(s);
            ensure!(first <= data.len(), "Range outside snapshot");
            let start = data[..first - 1]
                .iter()
                .map(|line| line.len())
                .sum::<usize>();
            let len = data[first - 1..last.min(data.len())]
                .iter()
                .map(|line| line.len())
                .sum::<usize>();
            s = &s[start..start + len];
        }
        let mut out = if self.query.is_empty() {
            s.to_owned()
        } else {
            text::select(s, &self.query, self.context)
        };
        if let Some(limit) = self.budget
            && count(&out) > limit
        {
            out = budget::preview(
                s,
                id,
                limit,
                Options {
                    terms: &self.query,
                    context: self.context,
                    first,
                    structured: self.range.is_none(),
                    ..Default::default()
                },
            )?;
        }
        db.record("read", 0, count(&out))?;
        Ok(out)
    }

    fn view(&self, db: &Store, s: String, thread: &str) -> Result<String> {
        let id = digest(&s);
        let cwd = env::current_dir()?;
        let key_for =
            |key: &str| digest([cwd.as_os_str().as_bytes(), b"\0", key.as_bytes()].concat());
        if let Some(label) = &self.baseline {
            ensure!(!s.is_empty(), "Refusing to checkpoint an empty source");
            let n = count(&s);
            db.save(&id, &s, n)?;
            db.track(&key_for(label), &id, false)?;
            let msg = format!(
                "[baseline stored: {} lines, exactfold get {id}]\n",
                s.split_inclusive('\n').count()
            );
            db.record("baseline", n, count(&msg))?;
            return Ok(msg);
        }
        if let Some((mode, out)) = self.targeted(&s, &id, true)? {
            let n = count(&s);
            db.save(&id, &s, n)?;
            db.record(mode, n, count(&out))?;
            return Ok(out);
        }
        let key = self.key.as_deref().map(key_for);
        let previous = if let Some(k) = &key {
            db.previous(k)?
        } else if let Some(against) = &self.against {
            Some((against.clone(), db.require(against)?))
        } else {
            None
        };
        let old = previous
            .as_ref()
            .map(|(id, text)| (id.as_str(), text.as_str()));
        if let Some((_, before)) = old
            && before == s
        {
            let (a, b) = db.costs(&id, &s)?;
            if let Some(k) = &key {
                db.track(k, &id, true)?;
            }
            db.record("watch/unchanged", a, b)?;
            return Ok(unchanged(&id));
        }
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
            ..Default::default()
        };
        let mut view = render::render(&s, &id, &past, &salt, &opts);
        if watch && !matches!(view.mode, "diff" | "inline diff") {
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
        if let Some(limit) = self.budget
            && view.shown > limit
        {
            view.replace("preview", budget::preview(&s, &id, limit, opts)?);
        } else if recent {
            db.remember(&scope, &repeat::visible(&s, view.mode, &view.text, &salt))?;
        }
        if watch || view.mode != "raw" {
            db.save(&id, &s, view.source)?;
        }
        if let Some(k) = key {
            db.track(&k, &id, false)?;
        }
        let mode = if watch {
            format!("watch/{}", view.mode)
        } else {
            view.mode.to_owned()
        };
        db.record(&mode, view.source, view.shown)?;
        Ok(match view.text {
            std::borrow::Cow::Borrowed(_) => s,
            std::borrow::Cow::Owned(out) => out,
        })
    }
}

fn run(mut args: Args) -> Result<String> {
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
    let thread = env::var("CODEX_THREAD_ID").unwrap_or_default();
    let ns = digest(if thread.is_empty() {
        "local"
    } else {
        thread.as_str()
    });
    let mut conn = storage::open()?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let db = Store { db: &tx, ns };
    let output = match cmd {
        "stats" => db.report(args.all, args.json)?,
        "purge" => db.purge()?,
        "get" => args.recall(&db, args.id.as_ref().unwrap())?,
        _ => args.view(&db, raw, &thread)?,
    };
    tx.commit()?;
    Ok(output)
}

fn main() -> ExitCode {
    // SAFETY: set once while single-threaded, before opening any output files.
    unsafe {
        libc::umask(0o077);
    }
    let args = Args::parse();
    match run(args) {
        Ok(text) => match io::stdout().lock().write_all(text.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::FAILURE,
            Err(e) => {
                eprintln!("exactfold: {e}");
                ExitCode::from(2)
            }
        },
        Err(e) => {
            eprintln!("exactfold: {e}");
            ExitCode::from(2)
        }
    }
}
