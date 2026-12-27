//! Opt-in local measurements. Only process the supplied stream. Records never
//! reach the snapshot store, the command runner, or the formatted report.
use super::cost::PIPE;
use anyhow::{Result, ensure};
use exactfold::{MAX, budget::Options, count, input, render, storage::digest};
use regex::Regex;
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, IsTerminal, Read};
use std::sync::LazyLock;

const ROW_BYTES: usize = 2 * MAX;

#[derive(Default)]
struct Totals {
    calls: u64,
    changed: u64,
    partial: u64,
    shown: u64,
    pipe: u64,
    restore: u64,
}

impl Totals {
    fn add(&mut self, view: &render::View<'_>, pipe: usize, restore: usize) {
        self.calls += 1;
        self.shown += view.shown as u64;
        self.pipe += pipe as u64;
        if view.mode != "raw" {
            self.changed += 1;
            self.restore += restore as u64;
        }
        self.partial += u64::from(view.mode == "preview");
    }

    fn net(&self, source: u64) -> i64 {
        source as i64 - self.shown as i64 - self.pipe as i64
    }

    fn after_reads(&self, source: u64) -> f64 {
        self.net(source) as f64 - self.restore as f64 / 10.
    }

    fn row(&self, name: &str, source: u64) -> Value {
        let net = self.net(source);
        let rate = (net > 0 && self.restore > 0).then(|| 100. * net as f64 / self.restore as f64);
        json!({
            "view":name,"calls":self.calls,"changed":self.changed,"partial":self.partial,
            "shown":self.shown,"pipe_tokens":self.pipe,"full_restore_tokens":self.restore,
            "net":net,"net_at_10_percent":self.after_reads(source),
            "break_even_full_restore_percent":rate
        })
    }
}

#[derive(Default)]
struct Report {
    rows: u64,
    other: u64,
    malformed: u64,
    oversized: u64,
    incomplete: u64,
    empty: u64,
    rejected: u64,
    source: u64,
    ordinary: Totals,
    capped: Totals,
    large: Totals,
}

fn partial(text: &str) -> bool {
    static TRUNCATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)tokens? truncated|warning: truncated output|output exceeded available model context|chars? truncated|output truncated|output too large").unwrap()
    });
    TRUNCATED.is_match(text)
}

// Only remove well-known transport metadata. Unrecognized or unfinished
// wrappers are excluded. Explicit JSON strings are already raw tool output.
fn unwrap_output(text: &str) -> Option<&str> {
    let (meta, data) = text
        .split_once("\nOutput:\n")
        .or_else(|| text.split_once("\r\nOutput:\r\n"))?;
    let mut lines = meta.lines();
    let first = lines.next()?;
    let is_script = matches!(first, "Script completed" | "Script failed");
    if !is_script && !first.starts_with("Chunk ID: ") {
        return None;
    }
    let elapsed = lines.next()?.strip_prefix("Wall time: ")?.trim();
    let mut pair = elapsed.split_ascii_whitespace();
    let seconds = pair.next()?.parse::<f64>().ok()?;
    if !(seconds.is_finite()
        && seconds >= 0.
        && matches!(pair.next(), Some("second" | "seconds"))
        && pair.next().is_none())
    {
        return None;
    }
    if !is_script {
        let status = lines.next()?;
        let n = status
            .strip_prefix("Process exited with code ")
            .or_else(|| status.strip_prefix("Process exit code: "))?;
        n.parse::<i32>().ok()?;
        if let Some(size) = lines.next() {
            size.strip_prefix("Original token count: ")?
                .parse::<u64>()
                .ok()?;
        }
    }
    (lines.next().is_none() && !partial(data)).then_some(data)
}

fn output_text(payload: &Value) -> Option<String> {
    match payload.get("output")? {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => {
            let mut s = String::new();
            for (i, item) in items.iter().enumerate() {
                if !matches!(item.get("type")?.as_str()?, "input_text" | "text") {
                    return None;
                }
                if i > 0 {
                    s.push('\n');
                }
                s.push_str(item.get("text")?.as_str()?);
            }
            Some(s)
        }
        _ => None,
    }
}

impl Report {
    fn ingest(&mut self, row: &[u8], cap: usize, suffixes: [usize; 2]) -> Result<()> {
        let Ok(value) = serde_json::from_slice::<Value>(row) else {
            self.malformed += 1;
            return Ok(());
        };
        let wrapped;
        let text = if let Value::String(ref literal) = value {
            literal
        } else if value.get("type").and_then(Value::as_str) == Some("response_item")
            && let Some(payload) = value.get("payload")
            && matches!(
                payload.get("type").and_then(Value::as_str),
                Some("custom_tool_call_output" | "function_call_output")
            )
        {
            wrapped = output_text(payload);
            let Some(text) = wrapped.as_deref().and_then(unwrap_output) else {
                self.incomplete += 1;
                return Ok(());
            };
            text
        } else {
            self.other += 1;
            return Ok(());
        };
        if text.trim().is_empty() {
            self.empty += 1;
            return Ok(());
        }
        if input::validate(text).is_err() {
            self.rejected += 1;
            return Ok(());
        }
        let id = digest(text);
        let ordinary = render::render(text, &id, &[], b"", &Options::default());
        let capped = render::bounded(
            text,
            &id,
            &[],
            b"",
            Options {
                view_budget: Some(cap),
                ..Default::default()
            },
        )?;
        let n = ordinary.source;
        self.source += n as u64;
        let restore = n + count(&format!("exactfold get {id}"));
        self.ordinary.add(&ordinary, suffixes[0], restore);
        self.capped.add(&capped, suffixes[1], restore);
        if n > cap {
            self.large.add(&capped, suffixes[1], restore);
        } else {
            self.large.shown += n as u64;
        }
        Ok(())
    }

    fn format(&self, cap: usize, as_json: bool) -> String {
        let n = self.ordinary.calls;
        let views = [
            ("ordinary", &self.ordinary),
            ("capped", &self.capped),
            ("large only", &self.large),
        ];
        if as_json {
            return format!(
                "{}\n",
                json!({
                    "encoding":"o200k_base","rows":self.rows,"inputs":n,"source":self.source,"budget":cap,
                    "skipped":{"other":self.other,"malformed":self.malformed,"oversized":self.oversized,
                        "incomplete_or_unknown":self.incomplete,"empty":self.empty,"rejected":self.rejected},
                    "assumptions":{"recent":false,"pipe_suffix":true,"full_restore_rate":0.1,
                        "large_only_knows_input_size":true,"include_cost_report":false},
                    "views":views.iter().map(|(name,v)|v.row(name,self.source)).collect::<Vec<_>>()
                })
            );
        }
        let mut out = format!(
            "o200k_base · {n} of {} rows · {} tokens · cap {cap} · no snapshot\n",
            self.rows, self.source
        );
        writeln!(out,"Skipped · other {} · malformed {} · oversized {} · incomplete/unknown {} · empty {} · rejected {}",
            self.other,self.malformed,self.oversized,self.incomplete,self.empty,self.rejected).unwrap();
        if n == 0 {
            out.push_str("No supported text. Use one JSON string per line or supported Codex tool results.\n");
            return out;
        }
        writeln!(
            out,
            "{:<11}{:>7}{:>9}{:>11}{:>9}{:>12}{:>13}",
            "View", "Calls", "Partial", "Shown", "Pipe", "Net", "10% reads"
        )
        .unwrap();
        for (name, v) in views {
            writeln!(
                out,
                "{name:<11}{:>7}{:>9}{:>11}{:>9}{:>12}{:>13.1}",
                v.calls,
                v.partial,
                v.shown,
                v.pipe,
                v.net(self.source),
                v.after_reads(self.source)
            )
            .unwrap();
        }
        out.push_str("Net subtracts output and modeled pipe tokens. Last column also charges a full get on 10% of changed views.\n");
        out.push_str("Large only assumes sizes are known in advance. Previews omit text. No recent history, tool overhead, caching or replies.\n");
        out
    }
}

fn scan(mut stream: impl BufRead, cap: usize, as_json: bool) -> Result<String> {
    let mut report = Report::default();
    let mut row = Vec::new();
    let suffixes = [count(PIPE), count(&format!("{PIPE} -b {cap}"))];
    loop {
        row.clear();
        // Limit allocation even for huge JSONL lines. Never parse the tail
        // of a rejected record as a second result.
        let bytes = stream
            .by_ref()
            .take((ROW_BYTES + 1) as u64)
            .read_until(b'\n', &mut row)?;
        if bytes == 0 {
            break;
        }
        report.rows += 1;
        if bytes > ROW_BYTES {
            report.oversized += 1;
            if !row.ends_with(b"\n") {
                stream.skip_until(b'\n')?;
            }
            continue;
        }
        report.ingest(&row, cap, suffixes)?;
    }
    Ok(report.format(cap, as_json))
}

pub(super) fn report(file: &str, cap: usize, as_json: bool) -> Result<String> {
    if file == "-" {
        let stdin = io::stdin();
        ensure!(!stdin.is_terminal(), "Supply a JSONL file or pipe");
        scan(stdin.lock(), cap, as_json)
    } else {
        scan(BufReader::new(input::regular(file)?), cap, as_json)
    }
}
