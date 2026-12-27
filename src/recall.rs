//! Local snapshot discovery. Only explicitly saved or shortened text is
//! searched. There is no filesystem crawl and no additional plaintext index.
use super::{scoped_key, session, valid_id, with_store};
use anyhow::{Result, ensure};
use clap::{Parser, ValueEnum};
use exactfold::{
    budget, count, input, quote, render,
    storage::{self, MAX_SNAPSHOTS, MISSING, Store, digest},
    text,
};
use serde_json::json;
use std::{env, fmt::Write as _};

pub(super) fn resolve(db: &Store, address: &str) -> Result<String> {
    let value = if address == "last" {
        db.snapshots()?.into_iter().next().map(|x| x.id)
    } else if let Some(key) = address.strip_prefix('@') {
        db.tracked_id(&scoped_key(key)?)?
    } else {
        Some(address.to_owned())
    };
    value
        .filter(|x| valid_id(x))
        .ok_or_else(|| anyhow::anyhow!(MISSING))
}

/// Both sides are already snapshots. Bill just the read. Do not refresh
/// timestamps, advance a label, or re-enter the recent-output history.
pub(super) fn compare(
    db: &Store,
    id: &str,
    data: &str,
    base: &str,
    context: usize,
    cap: Option<usize>,
) -> Result<String> {
    let old = resolve(db, base)?;
    let limit = cap.unwrap_or(usize::MAX);
    let output = if old == id {
        storage::unchanged(id)
    } else {
        let before = db.require(&old)?;
        let full = render::full_comparison(data, id, &before, &old, context, limit);
        if let Some(diff) =
            full.or_else(|| render::tighter_diff(data, id, &before, &old, context, limit))
        {
            diff
        } else {
            budget::preview(
                data,
                id,
                limit,
                budget::Options {
                    old: Some((&old, &before)),
                    context,
                    ..Default::default()
                },
            )?
        }
    };
    let shown = count(&output);
    ensure!(shown <= limit, "Comparison exceeds budget");
    db.record("read/diff", 0, shown)?;
    Ok(output)
}

#[derive(Parser)]
#[command(
    bin_name = "exactfold save",
    about = "Save a snapshot without displaying its contents."
)]
struct Save {
    /// Also set a label in this directory. Read it with exactfold get @KEY.
    #[arg(short, long, value_name = "KEY")]
    key: Option<String>,
    #[arg(default_value = "-", value_name = "FILE")]
    file: String,
}
pub(super) fn save() -> Result<String> {
    let args = Save::parse_from(env::args_os().skip(1));
    ensure!(args.key.as_deref() != Some(""), "empty snapshot label");
    let raw = input::read(&args.file)?;
    let id = digest(&raw);
    let source = count(&raw);
    let n = raw.split_inclusive('\n').count();
    let msg = format!("[saved {n} lines · {source} tokens · exactfold get {id}]\n");
    let saved = exactfold::storage::Encoded::new(
        &id,
        &raw,
        source,
        exactfold::navigation::Language::from_path(&args.file),
    )?;
    with_store(|db, _| {
        db.persist(&saved)?;
        if let Some(label) = args.key {
            db.track(&scoped_key(&label)?, &id, false)?;
        }
        db.record("save", source, count(&msg))?;
        Ok(msg)
    })
}

#[derive(Parser)]
#[command(
    bin_name = "exactfold recent",
    about = "List retained IDs in this session, newest first. No command, path or source text is printed."
)]
struct Recent {
    #[arg(short = 'n', long, default_value_t = 10, value_name = "N")]
    limit: usize,
    #[arg(long, default_value_t = 0, value_name = "N")]
    offset: usize,
    /// Print JSON metadata.
    #[arg(long)]
    json: bool,
}

fn check_page(offset: usize, limit: usize) -> Result<()> {
    ensure!(
        (1..=MAX_SNAPSHOTS).contains(&limit),
        "--limit must be 1..{MAX_SNAPSHOTS}"
    );
    ensure!(
        offset < MAX_SNAPSHOTS,
        "--offset must be below {MAX_SNAPSHOTS}"
    );
    Ok(())
}

pub(super) fn recent() -> Result<String> {
    let args = Recent::parse_from(env::args_os().skip(1));
    check_page(args.offset, args.limit)?;
    with_store(|db, _| {
        let list = db.snapshots()?;
        let n = list.len();
        let start = args.offset.min(n);
        let end = (start + args.limit).min(n);
        let page = &list[start..end];
        let body = if args.json {
            let snapshots=page.iter().map(|x|json!({
                "id":x.id,"source_tokens":x.tokens,"age_seconds":x.age_secs,"expires_in_seconds":x.remaining_secs
            })).collect::<Vec<_>>();
            format!(
                "{}\n",
                json!({"total":n,"offset":args.offset,"snapshots":snapshots})
            )
        } else if n == 0 {
            "No retained snapshots in this session. Try exactfold save FILE.\n".to_owned()
        } else {
            let mut out = "ID               tokens   age     expires in\n".to_owned();
            for x in page {
                let tokens = x
                    .tokens
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "?".to_owned());
                writeln!(
                    out,
                    "{} {:>6}   {:>4}s   {}s",
                    x.id, tokens, x.age_secs, x.remaining_secs
                )
                .unwrap();
            }
            writeln!(
                out,
                "{} shown of {n}. Read with exactfold get ID [FIRST:LAST].",
                page.len()
            )
            .unwrap();
            if end < n {
                writeln!(out, "More: exactfold recent --offset {end}").unwrap();
            }
            out
        };
        db.record("read/recent", 0, count(&body))?;
        Ok(body)
    })
}

#[derive(Parser)]
#[command(
    bin_name = "exactfold find",
    about = "Find a case-insensitive literal across snapshots in this session. Show the first matching excerpt per result.",
    after_help = "Search proceeds newest first, up to 32 MiB of decompressed input per invocation. Use --offset to continue. Only displayed text counts towards read tokens."
)]
struct Find {
    #[arg(value_name = "TEXT")]
    term: String,
    /// Total token budget including the search summary.
    #[arg(short, long, default_value_t = 400, value_name = "N")]
    budget: usize,
    /// Maximum number of snapshots to scan.
    #[arg(short = 'n', long, default_value_t = 32, value_name = "N")]
    limit: usize,
    /// Skip this many newer snapshots.
    #[arg(long, default_value_t = 0, value_name = "N")]
    offset: usize,
}

struct ResultRow {
    id: String,
    line: usize,
    hits: usize,
    anchor: String,
    pivot: usize,
    window: Option<(usize, usize)>,
    omitted_left: bool,
    omitted_right: bool,
}

impl ResultRow {
    fn show(&self, size: usize) -> String {
        let start = self.pivot.saturating_sub(size / 4);
        let sample = self
            .anchor
            .chars()
            .skip(start)
            .take(size)
            .collect::<String>();
        let left = if start > 0 || self.omitted_left {
            "…"
        } else {
            ""
        };
        let right =
            if start + sample.chars().count() < self.anchor.chars().count() || self.omitted_right {
                "…"
            } else {
                ""
            };
        let chars = self
            .window
            .map_or_else(String::new, |(a, b)| format!(" --chars {a}:{b}"));
        let label = if self.hits == 1 {
            String::new()
        } else {
            format!(" ({} lines)", self.hits)
        };
        let line = self.line;
        let excerpt = if size == 0 {
            String::new()
        } else {
            format!(" {left}{}{right}", quote(&sample))
        };
        format!(
            "exactfold get {} {line}:{line}{chars}{label}{excerpt}\n",
            self.id
        )
    }
}

fn first_match(id: &str, raw: &str, terms: &[String]) -> Option<ResultRow> {
    let mut result: Option<ResultRow> = None;
    for (i, s) in raw.split_inclusive('\n').enumerate() {
        let Some(at) = text::query_offset(s, terms) else {
            continue;
        };
        if let Some(row) = &mut result {
            row.hits += 1;
            continue;
        }
        let line = s.trim_end_matches(['\n', '\r']);
        let pos = at.min(line.len());
        let before = &line[..pos];
        let start = before.char_indices().rev().nth(47).map_or(0, |(i, _)| i);
        let anchor = line[start..].chars().take(240).collect::<String>();
        let pivot = line[start..pos].chars().count();
        // A single minified line can cost more than an entire conversation.
        // Offer an exact window around the first hit in original scalars.
        let window = if (start != 0 || start + anchor.len() < line.len())
            && !anchor.is_empty()
            && input::color_boundary(line, start)
            && input::color_boundary(line, start + anchor.len())
        {
            let from = line[..start].chars().count();
            Some((from + 1, from + anchor.chars().count()))
        } else {
            None
        };
        result = Some(ResultRow {
            window,
            id: id.into(),
            line: i + 1,
            hits: 1,
            omitted_left: start != 0,
            omitted_right: start + anchor.len() < line.len(),
            anchor,
            pivot,
        });
    }
    result
}

pub(super) fn find() -> Result<String> {
    let args = Find::parse_from(env::args_os().skip(1));
    check_page(args.offset, args.limit)?;
    ensure!(
        !args.term.is_empty() && !args.term.contains(['\n', '\r']),
        "use a non-empty, single-line search term"
    );
    ensure!(
        args.budget >= budget::MIN,
        "--budget must be at least {}",
        budget::MIN
    );
    let terms = [text::fold_case(&args.term)];
    with_store(|db, _| {
        let list = db.snapshots()?;
        let mut bytes = 0;
        let mut scanned = 0;
        let mut matches = Vec::new();
        const SCAN: usize = 32 * 1024 * 1024;
        for (index, entry) in list.iter().enumerate().skip(args.offset).take(args.limit) {
            let data = db.require(&entry.id)?;
            if bytes + data.len() > SCAN {
                break;
            }
            scanned += 1;
            bytes += data.len();
            if let Some(row) = first_match(&entry.id, &data, &terms) {
                matches.push((index, row));
            }
        }
        let header = |shown: usize| {
            // Resume at the first *unshown match*, not after all scanned
            // snapshots. They may not have fit into this page's token budget.
            let next = matches
                .get(shown)
                .map_or(args.offset + scanned, |(pos, _)| *pos);
            let more = if next < list.len() {
                format!(" · next --offset {next}")
            } else {
                String::new()
            };
            format!(
                "[find · {shown}/{} matching snapshots · scanned {scanned} of {} · offset {}{more}]\n",
                matches.len(),
                list.len(),
                args.offset
            )
        };
        let mut body = String::new();
        let mut shown = 0;
        for (_, row) in &matches {
            let mut fits = false;
            for size in [180, 90, 42, 18, 8, 0] {
                let line = row.show(size);
                if count(&(header(shown + 1) + &body + &line)) <= args.budget {
                    body.push_str(&line);
                    shown += 1;
                    fits = true;
                    break;
                }
            }
            if !fits {
                break;
            }
        }
        let out = header(shown) + &body;
        db.record("read/find", 0, count(&out))?;
        Ok(out)
    })
}

#[derive(Parser)]
#[command(
    bin_name = "exactfold doctor",
    about = "Check the offline vocabulary, session and private snapshot store."
)]
struct Doctor {
    #[arg(long)]
    json: bool,
}
pub(super) fn doctor(code: &mut u8) -> Result<String> {
    let args = Doctor::parse_from(env::args_os().skip(1));
    let mut stage = "session";
    let result = inspect(&args, &mut stage);
    if args.json && result.is_err() {
        *code = 2;
        // Never leak a failing path or raw session value to automation.
        let hint = match stage {
            "session" => "Use a UTF-8 session name.",
            "tokenizer" => "Verify the binary and its embedded tokenizer.",
            _ => {
                "Check XDG_RUNTIME_DIR, private permissions and available space. Run exactfold doctor for details."
            }
        };
        return Ok(format!(
            "{}\n",
            json!({"ok":false,"version":env!("CARGO_PKG_VERSION"),"stage":stage,"hint":hint})
        ));
    }
    result
}

fn inspect(args: &Doctor, stage: &mut &'static str) -> Result<String> {
    use exactfold::navigation::Language;
    let version = env!("CARGO_PKG_VERSION");
    let (_, kind) = session()?;
    *stage = "tokenizer";
    ensure!(
        count("Hello, world!") == 4 && count("hello") == 1,
        "Vocabulary self-test failed"
    );
    let languages = Language::value_variants()
        .iter()
        .filter(|&&lang| {
            cfg!(feature = "syntax")
                || matches!(lang, Language::Python | Language::Markdown | Language::Diff)
        })
        .map(|&lang| lang.as_str())
        .collect::<Vec<_>>();
    *stage = "storage";
    let (_, runtime) = storage::runtime()?;
    with_store(|db, _| {
        let n = db.snapshots()?.len();
        let sample = "ExactFold · verification\nПривет\r\n";
        let id = digest(sample);
        db.db.execute_batch("SAVEPOINT healthcheck")?;
        db.save(&id, sample, count(sample))?;
        ensure!(db.require(&id)? == sample, "snapshot self-test failed");
        // Even when the cache is full the test cannot evict a real entry.
        db.db
            .execute_batch("ROLLBACK TO healthcheck; RELEASE healthcheck")?;
        if args.json {
            Ok(format!(
                "{}\n",
                json!({
                    "ok":true,"version":version,"runtime":runtime,"session":kind,
                    "encoding":"o200k_base","snapshots":n,"max_bytes":exactfold::MAX,
                    "max_snapshots":MAX_SNAPSHOTS,"ttl_seconds":storage::TTL_SECONDS,
                    "languages":languages,"syntax":cfg!(feature="syntax"),
                })
            ))
        } else {
            Ok(format!(
                "ExactFold {version} · OK\nTokenizer o200k_base · offline\nStore {runtime} · private · read/write verified\nSession {kind} · {n} snapshots\nLanguages {}\n",
                languages.join(", ")
            ))
        }
    })
}
