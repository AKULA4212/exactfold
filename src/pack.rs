//! Multi-file context with one budget. Validate and render everything before
//! the write transaction, then commit all recovery IDs or none of them.
use super::with_store;
use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use exactfold::{
    budget::{self, Options},
    count, input,
    navigation::Language,
    quote, render,
    storage::digest,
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
    /// Select lines before sharing the budget. Repeat for OR.
    #[arg(short = 'q', group = "mode", value_name = "TEXT")]
    query: Vec<String>,
    /// Show code definitions or Markdown headings in each file.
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
    /// Context lines around matches and diagnostics.
    #[arg(short = 'C', default_value_t = 2, value_name = "N")]
    context: usize,
    /// Paths in display order. Use -- before paths beginning with '-' .
    #[arg(required = true, value_name = "FILE")]
    files: Vec<String>,
}

struct Source {
    label: String,
    text: String,
    id: String,
    original: usize,
    candidate: String,
    cost: usize,
    lang: Option<Language>,
    selected: Option<render::Selection>,
}

fn read_sources(args: &Pack, opts: &Options) -> Result<Vec<Source>> {
    ensure!(
        args.files.len() <= FILES,
        "pack accepts up to {FILES} files"
    );
    ensure!(
        args.files.iter().filter(|v| *v == "-").count() <= 1,
        "stdin can only be used once"
    );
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
        let (original, mut candidate, selected) = if args.outline || !args.symbol.is_empty() {
            let which = lang.unwrap_or_default();
            let selection = render::Selection::parse(which, &text, &args.symbol, args.related)
                .with_context(|| format!("input {} ({})", i + 1, which.as_str()))?;
            let (_, body) = selection.render(&text, &id, None)?;
            (count(&text), body, Some(selection))
        } else {
            let view = render::render(&text, &id, &[], b"", opts);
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
        let cost = count(&candidate);
        items.push(Source {
            label,
            text,
            id,
            original,
            candidate,
            cost,
            lang,
            selected,
        });
    }
    Ok(items)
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
    let header = format!("[pack · {} files]\n", sources.len());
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
            } else if let Some(selected) = &src.selected {
                let (_, view) = selected.render(&src.text, &src.id, Some(cap))?;
                body.push_str(&view);
            } else {
                let opts = Options {
                    terms: &args.query,
                    context: args.context,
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
    ensure!(args.query.iter().all(|q| !q.is_empty()), "empty query");
    for q in &mut args.query {
        *q = text::fold_case(q);
    }
    let opts = Options {
        terms: &args.query,
        context: args.context,
        ..Default::default()
    };
    let sources = read_sources(&args, &opts)?;
    let output = assemble(&args, &sources)?;
    let source = sources.iter().map(|s| s.original).sum();
    let mode = if args.outline {
        "pack/outline"
    } else if !args.symbol.is_empty() {
        "pack/subset"
    } else if args.query.is_empty() {
        "pack/files"
    } else {
        "pack/query"
    };
    let shown = count(&output);
    let saved = sources
        .into_iter()
        .map(|src| exactfold::storage::Encoded::new(&src.id, &src.text, src.original, src.lang))
        .collect::<Result<Vec<_>>>()?;
    with_store(|db, _| {
        for item in &saved {
            db.persist(item)?;
        }
        db.record(mode, source, shown)?;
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
