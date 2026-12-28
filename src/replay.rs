//! Opt-in local measurements. Only process the supplied stream. Records never
//! reach the snapshot store, the command runner, or the formatted report.
use super::cost::{Continuations, PIPE};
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
    after: Continuations,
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
            "after_preview":self.after.as_json(self.restore),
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
    ordinary_pipe: usize,
    scenarios: Vec<Scenario>,
    demo: bool,
}

struct Scenario {
    cap: usize,
    pipe: usize,
    capped: Totals,
    large: Totals,
}

impl Scenario {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            pipe: count(&format!("{PIPE} -b {cap}")),
            capped: Totals::default(),
            large: Totals::default(),
        }
    }

    fn views<'a>(&'a self, ordinary: &'a Totals) -> [(&'static str, &'a Totals); 3] {
        [
            ("ordinary", ordinary),
            ("capped", &self.capped),
            ("large only", &self.large),
        ]
    }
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
    fn new(cap: usize, sweep: bool) -> Self {
        let mut caps = vec![cap];
        if sweep {
            caps.extend([80, 120, 240, 400, 800, 1600, 3200]);
            caps.sort_unstable();
            caps.dedup();
        }
        Self {
            ordinary_pipe: count(PIPE),
            scenarios: caps.into_iter().map(Scenario::new).collect(),
            ..Self::default()
        }
    }

    fn ingest(&mut self, row: &[u8]) -> Result<()> {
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
        self.measure(text)
    }

    fn measure(&mut self, text: &str) -> Result<()> {
        let id = digest(text);
        let ordinary = render::render(text, &id, &[], b"", &Options::default());
        let n = ordinary.source;
        self.source += n as u64;
        let restore = n + count(&format!("exactfold get {id}"));
        self.ordinary.add(&ordinary, self.ordinary_pipe, restore);
        for case in &mut self.scenarios {
            // If the original fits, a ceiling cannot influence the set
            // of eligible transforms or require a preview. Otherwise
            // ask the CLI renderer again, including its budget-specific rules.
            if n <= case.cap {
                case.capped.add(&ordinary, case.pipe, restore);
                case.large.shown += n as u64;
            } else {
                let capped = render::bounded(
                    text,
                    &id,
                    &[],
                    b"",
                    Options {
                        view_budget: Some(case.cap),
                        ..Default::default()
                    },
                )?;
                let after = Continuations::measure(text, &id, case.cap, 2, &capped, restore)?;
                case.capped.after.add(after);
                case.large.after.add(after);
                case.capped.add(&capped, case.pipe, restore);
                case.large.add(&capped, case.pipe, restore);
            }
        }
        Ok(())
    }

    fn format(&self, cap: usize, as_json: bool) -> String {
        let n = self.ordinary.calls;
        let selected = self.scenarios.iter().find(|row| row.cap == cap).unwrap();
        let views = selected.views(&self.ordinary);
        let sweep = self.scenarios.len() > 1;
        if as_json {
            let rows = |case: &Scenario| {
                case.views(&self.ordinary)
                    .into_iter()
                    .map(|(name, v)| v.row(name, self.source))
                    .collect::<Vec<_>>()
            };
            let mut data = json!({
                "encoding":"o200k_base","rows":self.rows,"inputs":n,"source":self.source,"budget":cap,
                "skipped":{"other":self.other,"malformed":self.malformed,"oversized":self.oversized,
                    "incomplete_or_unknown":self.incomplete,"empty":self.empty,"rejected":self.rejected},
                "assumptions":{"recent":false,"pipe_suffix":true,"full_restore_rate":0.1,
                    "large_only_knows_input_size":true,"include_cost_report":false},
                "views":rows(selected)
            });
            if sweep {
                data["sweep"] = Value::Array(
                    self.scenarios
                        .iter()
                        .map(|case| json!({"budget":case.cap, "views":rows(case)}))
                        .collect(),
                );
            }
            if self.demo {
                data["demo"] = Value::Bool(true);
            }
            return format!("{data}\n");
        }
        let mut out = format!(
            "o200k_base · {n} of {} rows · {} tokens · cap {cap} · no snapshot\n",
            self.rows, self.source
        );
        if self.demo {
            out.push_str("Generated examples at different lengths.\n");
        }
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
        if sweep {
            out.push_str("\nCapped output at each measured limit\n");
            writeln!(
                out,
                "{:>8}{:>10}{:>12}{:>10}{:>14}{:>14}",
                "Limit", "Partial", "Shown", "Pipe", "10% reads", "Saved"
            )
            .unwrap();
            for case in &self.scenarios {
                let v = &case.capped;
                let saved = v.after_reads(self.source);
                writeln!(
                    out,
                    "{:>8}{:>10}{:>12}{:>10}{:>14.1}{:>13.2}%",
                    case.cap,
                    v.partial,
                    v.shown,
                    v.pipe,
                    saved,
                    100. * saved / self.source as f64
                )
                .unwrap();
            }
            out.push_str("Partial counts incomplete previews. A lower count does not guarantee that a specific fact is visible.\n");
        }
        selected.capped.after.describe(&mut out, cap);
        out.push_str("Net subtracts output and modeled pipe tokens. Last column also charges a full get on 10% of changed views.\n");
        out.push_str("Large only assumes sizes are known in advance. Previews omit text. No recent history, tool overhead, caching or replies.\n");
        out
    }
}

fn scan(mut stream: impl BufRead, cap: usize, as_json: bool, sweep: bool) -> Result<String> {
    let mut report = Report::new(cap, sweep);
    let mut row = Vec::new();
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
        report.ingest(&row)?;
    }
    Ok(report.format(cap, as_json))
}

pub(super) fn report(file: &str, cap: usize, as_json: bool, sweep: bool) -> Result<String> {
    if file == "-" {
        let stdin = io::stdin();
        ensure!(!stdin.is_terminal(), "Supply a JSONL file or pipe");
        scan(stdin.lock(), cap, as_json, sweep)
    } else {
        scan(BufReader::new(input::regular(file)?), cap, as_json, sweep)
    }
}

// A sweep accepts an ordinary file too. Pass it through the same file and
// validation checks as the CLI. No replay envelope detection is used here.
pub(super) fn single(source: &str, cap: usize, as_json: bool) -> Result<String> {
    let mut report = Report::new(cap, true);
    report.rows = 1;
    if source.is_empty() {
        report.empty = 1;
    } else {
        report.measure(source)?;
    }
    Ok(report.format(cap, as_json))
}

// A range of result sizes makes both the cost and the frequency of partial
// previews visible. These generated examples do not represent user traffic.
pub(super) fn demo(log: &str, cap: usize, as_json: bool) -> Result<String> {
    let mut report = Report::new(cap, true);
    report.demo = true;
    for lines in [1, 3, 10, 16, 25, 50, 90, 118, 150, 210, 240] {
        let sample: String = log.split_inclusive('\n').take(lines).collect();
        report.rows += 1;
        input::validate(&sample)?;
        report.measure(&sample)?;
    }
    Ok(report.format(cap, as_json))
}
