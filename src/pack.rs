//! Multi-file context with one budget. Validate inputs before writing.
//! Watch comparisons and recovery IDs commit as a group. An early hint
//! can skip work. All decisions use freshly verified transaction state.
use super::{scoped_key, with_store};
use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use exactfold::{
    budget::{self, Options},
    count, input,
    navigation::Language,
    quote, render,
    storage::{Encoded, Store, digest},
    text,
};
use std::env;

const FILES: usize = 16;
const TOTAL: usize = 12 * 1024 * 1024;

#[derive(Parser)]
#[command(
    bin_name = "exactfold pack",
    about = "Give several files one token budget. Keep a section and a recovery ID for each file.",
    after_help = "Only the named inputs are read. A single '-' reads stdin. Up to 16 UTF-8 files, 4 MiB each and 12 MiB combined. Matches are literal OR. If a budget cannot cover every input, nothing is saved."
)]
struct Pack {
    /// Total token budget including every filename and retrieval header.
    #[arg(short, long, default_value_t = 1200, value_name = "N")]
    budget: usize,
    /// Compare each path with its last successful pack --delta in this directory.
    #[arg(long, group = "mode")]
    delta: bool,
    /// Select lines before sharing the budget. Repeat for OR.
    #[arg(short = 'q', group = "mode", value_name = "TEXT")]
    query: Vec<String>,
    /// Excerpt likely diagnostics and test summaries from each file.
    #[arg(long, group = "mode")]
    issues: bool,
    /// List definitions, Markdown headings or paths in each Git patch.
    #[arg(long, group = "mode")]
    outline: bool,
    /// Select matching code or document sections in each file. Repeat for OR.
    #[arg(short, long, group = "mode", value_name = "NAME")]
    symbol: Vec<String>,
    /// Add possible same-file references for a symbol selection.
    #[arg(long, requires = "symbol")]
    related: bool,
    /// Override filename-based language detection for every selection.
    #[arg(long, value_enum)]
    lang: Option<Language>,
    /// Maximum context around diff hunks, matches and diagnostics.
    #[arg(short = 'C', default_value_t = 2, value_name = "N")]
    context: usize,
    /// Paths in display order. Use -- before paths beginning with '-' .
    #[arg(required = true, value_name = "FILE")]
    files: Vec<String>,
}

#[derive(Default)]
enum Baseline {
    #[default]
    Missing,
    Same,
    Changed {
        id: String,
        text: String,
    },
}

#[derive(Default)]
struct Source {
    hint: Option<String>,
    baseline: Baseline,
    label: String,
    text: String,
    id: String,
    original: usize,
    candidate: String,
    cost: usize,
    lang: Option<Language>,
    selected: Option<render::Selection>,
}

fn read_sources(args: &Pack) -> Result<Vec<Source>> {
    ensure!(
        args.files.len() <= FILES,
        "pack accepts up to {FILES} files"
    );
    ensure!(
        args.files.iter().filter(|v| *v == "-").count() <= 1,
        "stdin can only be used once"
    );
    if args.delta {
        let mut paths = std::collections::HashSet::new();
        ensure!(
            args.files.iter().all(|p| p != "-" && paths.insert(p)),
            "pack --delta needs distinct named files, without stdin"
        );
    }
    let mut total = 0;
    let mut items = Vec::new();
    for (i, name) in args.files.iter().enumerate() {
        // Paths appear verbatim, JSON-quoted, in the output but are not stored.
        input::validate(name)?;
        let text = input::read(name).with_context(|| format!("input {}", i + 1))?;
        total += text.len();
        ensure!(
            total <= TOTAL,
            "pack exceeds 12 MiB combined. Use fewer inputs"
        );
        let label = format!("\n[{} {}]\n", i + 1, quote(name));
        let id = digest(&text);
        let lang = args.lang.or_else(|| Language::from_path(name));
        items.push(Source {
            label,
            text,
            id,
            lang,
            ..Default::default()
        });
    }
    Ok(items)
}

fn prepare_view(args: &Pack, opts: &Options, src: &mut Source, i: usize) -> Result<()> {
    let text = src.text.as_str();
    let id = src.id.as_str();
    let lang = src.lang;
    let (original, mut candidate, selected) = if args.issues {
        let (_, body) = exactfold::issues::render(text, id, args.context, None, true, None)?;
        (count(text), body, None)
    } else if args.outline || !args.symbol.is_empty() {
        let which = Language::infer(lang, text);
        let selection = render::Selection::parse(which, text, &args.symbol, args.related)
            .with_context(|| format!("input {} ({})", i + 1, which.as_str()))?;
        let (_, body) = selection.render(text, id, None)?;
        (count(text), body, Some(selection))
    } else {
        let view = render::render(text, id, &[], b"", opts);
        let body = if view.mode == "raw" {
            format!("[full · exactfold get {id}]\n{text}")
        } else {
            view.text.into_owned()
        };
        (view.source, body, None)
    };
    if !candidate.ends_with('\n') {
        candidate.push('\n');
    }
    src.cost = count(&candidate);
    src.original = original;
    src.candidate = candidate;
    src.selected = selected;
    Ok(())
}

fn same_receipt(sources: &[Source], budget: usize) -> Result<String> {
    let mut receipt = format!(
        "[{} unchanged · input order · exactfold get ID]\n",
        sources.len()
    );
    for src in sources {
        receipt.push_str(&src.id);
        receipt.push('\n');
    }
    let shown = count(&receipt);
    ensure!(
        shown <= budget,
        "pack needs at least {shown} tokens for all recovery IDs"
    );
    Ok(receipt)
}

/// Avoid parsing, counting and re-encoding an unchanged set. The stored
/// counters are accounting hints only. Verify each byte against the live
/// input and count the complete receipt before refreshing any watch.
fn unchanged_pack(
    sources: &mut [Source],
    keys: &[String],
    budget: usize,
) -> Result<Option<String>> {
    with_store(|db, _| {
        let mut same = true;
        for (src, key) in sources.iter_mut().zip(keys) {
            src.hint = db.tracked_id(key)?;
            same &= src.hint.as_deref() == Some(src.id.as_str());
        }
        if !same {
            return Ok(None);
        }
        for src in sources.iter() {
            if !db.confirm(&src.id, &src.text)? {
                return Ok(None);
            }
        }
        let receipt = same_receipt(sources, budget)?;
        let mut total = 0;
        for (src, key) in sources.iter().zip(keys) {
            total += db.costs(&src.id, &src.text)?.0;
            db.track(key, &src.id, true)?;
        }
        db.record("pack/delta", total, count(&receipt))?;
        Ok(Some(receipt))
    })
}

/// Allocate fairly. Once a short input is complete, give its unused space
/// to the remaining files. Each long input gets at least one valid preview.
fn share(costs: &[usize], room: usize) -> Vec<usize> {
    let mut given = vec![0; costs.len()];
    let mut order = (0..costs.len()).collect::<Vec<_>>();
    order.sort_by_key(|&i| costs[i]);
    let mut left = room;
    for (n, i) in order.into_iter().enumerate() {
        let cap = left / (costs.len() - n);
        given[i] = cap.min(costs[i]);
        left -= given[i];
    }
    given
}

fn assemble(args: &Pack, sources: &[Source]) -> Result<String> {
    let kind = if args.delta {
        "pack delta"
    } else if args.issues {
        "pack issues"
    } else {
        "pack"
    };
    let header = format!("[{kind} · {} files]\n", sources.len());
    let framing = count(&header) + sources.iter().map(|s| count(&s.label)).sum::<usize>();
    let costs = sources.iter().map(|s| s.cost).collect::<Vec<_>>();
    let floor = costs.iter().map(|&n| n.min(budget::MIN)).sum::<usize>();
    // Count the exact joined output. Token boundaries at joins can differ
    // from the sum of independent strings.
    let mut extra = 0;
    for _ in 0..4 {
        let minimum = framing + extra + floor;
        ensure!(
            args.budget >= minimum,
            "pack needs at least {minimum} tokens to cover {} files. Raise -b or pass fewer files",
            sources.len()
        );
        let limits = share(&costs, args.budget - framing - extra);
        let mut body = header.clone();
        for (src, cap) in sources.iter().zip(limits) {
            body.push_str(&src.label);
            if cap >= src.cost {
                body.push_str(&src.candidate);
            } else if args.issues {
                let (_, view) = exactfold::issues::render(
                    &src.text,
                    &src.id,
                    args.context,
                    Some(cap),
                    true,
                    None,
                )?;
                body.push_str(&view);
                if !view.ends_with('\n') {
                    body.push('\n');
                }
            } else if let Some(selected) = &src.selected {
                let (_, view) = selected.render(&src.text, &src.id, Some(cap))?;
                body.push_str(&view);
            } else if let Baseline::Changed { id, text } = &src.baseline
                && let Some(view) =
                    render::tighter_diff(&src.text, &src.id, text, id, args.context, cap)
            {
                body.push_str(&view);
            } else {
                let opts = Options {
                    terms: &args.query,
                    context: args.context,
                    old: match &src.baseline {
                        Baseline::Changed { id, text } => Some((id.as_str(), text.as_str())),
                        _ => None,
                    },
                    ..Default::default()
                };
                body.push_str(&budget::preview(&src.text, &src.id, cap, opts)?);
            }
        }
        let actual = count(&body);
        if actual <= args.budget {
            return Ok(body);
        }
        extra += actual - args.budget;
    }
    bail!("cannot fit all sections. Raise -b or pass fewer files")
}

fn previous(db: &Store, key: &str, src: &Source) -> Result<Baseline> {
    let Some(id) = db.tracked_id(key)? else {
        return Ok(Baseline::Missing);
    };
    if id == src.id {
        return Ok(if db.confirm(&id, &src.text)? {
            Baseline::Same
        } else {
            Baseline::Missing
        });
    }
    let Some(mut text) = db.fetch(&id)? else {
        return Ok(Baseline::Missing);
    };
    // Inflation uses a fixed-size scratch buffer. Do not retain 4 MiB per
    // short file while distributing a shared budget.
    text.shrink_to_fit();
    Ok(Baseline::Changed { id, text })
}

fn prepare_changes(db: &Store, args: &Pack, sources: &mut [Source]) -> Result<()> {
    for (i, src) in sources.iter_mut().enumerate() {
        let name = quote(&args.files[i]);
        let n = i + 1;
        if let Baseline::Changed { id, .. } = &src.baseline
            && !db.retained(id)?
        {
            src.baseline = Baseline::Missing;
        }
        match &src.baseline {
            Baseline::Missing => {
                if src.candidate.is_empty() {
                    // A hint can become stale, including through eviction.
                    prepare_view(args, &Options::default(), src, i)?;
                }
                src.label = format!("\n[{n} {name} · no baseline]\n");
            }
            Baseline::Same => {
                src.label = format!("\n[{n} {name} · unchanged · exactfold get {}]\n", src.id);
                src.candidate.clear();
                src.cost = 0;
            }
            Baseline::Changed { id, text } => {
                if let Some(full) =
                    render::full_comparison(&src.text, &src.id, text, id, args.context, args.budget)
                {
                    src.cost = count(&full);
                    src.candidate = full;
                } else {
                    // Force a paired preview even when the new file is tiny.
                    src.cost = usize::MAX;
                    src.candidate.clear();
                }
            }
        }
    }
    Ok(())
}

pub(super) fn run() -> Result<String> {
    let mut args = Pack::parse_from(env::args_os().skip(1));
    ensure!(
        args.budget >= budget::MIN,
        "--budget must be at least {}",
        budget::MIN
    );
    ensure!(
        args.lang.is_none() || args.outline || !args.symbol.is_empty(),
        "--lang requires --outline or -s"
    );
    ensure!(
        !args.related || !args.symbol.is_empty(),
        "--related requires -s"
    );
    ensure!(args.query.iter().all(|q| !q.is_empty()), "empty query");
    for q in &mut args.query {
        *q = text::fold_case(q);
    }
    let opts = Options {
        terms: &args.query,
        context: args.context,
        ..Default::default()
    };
    let mut sources = read_sources(&args)?;
    let keys = if args.delta {
        args.files
            .iter()
            .map(|p| scoped_key(&format!("\0pack\0{p}")))
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    if args.delta
        && let Some(receipt) = unchanged_pack(&mut sources, &keys, args.budget)?
    {
        return Ok(receipt);
    }
    let mut saved = Vec::with_capacity(sources.len());
    for (i, src) in sources.iter_mut().enumerate() {
        if src.hint.as_deref() == Some(&src.id) {
            saved.push(None);
            continue;
        }
        if src.hint.is_some() {
            src.original = count(&src.text);
        } else {
            prepare_view(&args, &opts, src, i)?;
        }
        saved.push(Some(Encoded::new(
            &src.id,
            &src.text,
            src.original,
            src.lang,
        )?));
    }
    let prepared = if args.delta {
        None
    } else {
        Some(assemble(&args, &sources)?)
    };
    let mode = if args.delta {
        "pack/delta"
    } else if args.issues {
        "pack/issues"
    } else if args.outline {
        "pack/outline"
    } else if !args.symbol.is_empty() {
        "pack/subset"
    } else if args.query.is_empty() {
        "pack/files"
    } else {
        "pack/query"
    };
    with_store(|db, _| {
        // Re-read all labels under one write lock. In a race, an apparent
        // cache hit may now need a fresh count and a new snapshot.
        for ((src, key), encoded) in sources.iter_mut().zip(&keys).zip(&mut saved) {
            src.baseline = previous(db, key, src)?;
            let same = matches!(src.baseline, Baseline::Same);
            if same {
                src.original = db.costs(&src.id, &src.text)?.0;
                *encoded = None;
            } else if encoded.is_none() {
                src.original = count(&src.text);
                *encoded = Some(Encoded::new(&src.id, &src.text, src.original, src.lang)?);
            }
            db.track(key, &src.id, same)?;
        }
        for item in saved.iter().flatten() {
            db.persist(item)?;
        }
        for src in &sources {
            ensure!(
                db.retained(&src.id)?,
                "Pack exceeds available snapshot space"
            );
        }
        let output = if let Some(view) = prepared {
            view
        } else if sources.iter().all(|s| matches!(s.baseline, Baseline::Same)) {
            // Another writer may already have published this exact set.
            same_receipt(&sources, args.budget)?
        } else {
            prepare_changes(db, &args, &mut sources)?;
            assemble(&args, &sources)?
        };
        let source = sources.iter().map(|s| s.original).sum();
        db.record(mode, source, count(&output))?;
        Ok(output)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fair_share_finishes_small_inputs_first() {
        assert_eq!(share(&[400, 20, 300], 240), vec![110, 20, 110]);
        assert_eq!(share(&[10, 40, 90], 600), vec![10, 40, 90]);
        for n in 1..=16 {
            let costs = (0..n).map(|i| (i * 97 + 4) % 401).collect::<Vec<_>>();
            let floor = costs.iter().map(|&x| x.min(80)).sum::<usize>();
            for extra in [0, 1, 7, 33, 81, 210, 999, 1800] {
                let got = share(&costs, floor + extra);
                assert_eq!(
                    got.iter().sum::<usize>(),
                    (floor + extra).min(costs.iter().sum())
                );
                for (i, &allowance) in got.iter().enumerate() {
                    assert!(allowance <= costs[i] && allowance >= costs[i].min(80));
                }
            }
        }
    }
}
