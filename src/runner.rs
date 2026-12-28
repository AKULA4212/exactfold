//! Explicit command capture. No shell expansion, interception or retries.
use super::{Args, Pending, with_store};
use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use exactfold::{
    MAX, budget, count, input,
    storage::{self, digest},
    text,
};
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::{
    ffi::OsStrExt,
    process::{CommandExt, ExitStatusExt},
};
use std::process::{Command, ExitStatus};
use std::{env, sync::mpsc, thread, time::Duration};

#[derive(Parser, Debug)]
#[command(
    name = "exactfold run",
    bin_name = "exactfold run",
    about = "Run a non-interactive command once, merge stdout and stderr, and preserve its exit code.",
    after_help = "Use -- before the program. No shell is added. Only successful runs can advance a baseline. On failure you get the status and the combined output, subject to the safety checks, --issues and any explicit budget. Use normal shell commands for binary data or interactive tools."
)]
struct Run {
    /// Compare to the last success with the same argument list and working directory.
    #[arg(long, group = "mode")]
    delta: bool,
    /// Compare with the last successful output under this label.
    #[arg(short, long, group = "mode", value_name = "KEY")]
    key: Option<String>,
    /// Store the first successful result and emit only a receipt.
    #[arg(long, group = "mode", value_name = "KEY")]
    baseline: Option<String>,
    /// Compare against an ID, last or @KEY resolved before starting the child.
    #[arg(long, group = "mode", value_name = "REF")]
    against: Option<String>,
    /// Select lines on success. A failure bypasses this filter.
    #[arg(short = 'q', group = "mode", value_name = "TEXT")]
    query: Vec<String>,
    /// Excerpt likely diagnostics and summaries, including on failure. Keep the exit code.
    #[arg(long, group = "mode")]
    issues: bool,
    /// Context lines around matches and --issues.
    #[arg(short = 'C', default_value_t = 2, value_name = "N")]
    context: usize,
    /// Explicitly allow a partial view with a token cap, including status and recovery.
    #[arg(short, long, value_name = "N")]
    budget: Option<usize>,
    /// Avoid references to output shown in earlier calls.
    #[arg(long,conflicts_with_all=["delta","key","against"])]
    independent: bool,
    #[arg(last=true,required=true,num_args=1..,value_name="COMMAND")]
    command: Vec<OsString>,
}

fn command_key(argv: &[OsString]) -> String {
    let mut key = Vec::new();
    for arg in argv {
        key.extend_from_slice(arg.as_bytes());
        // The OS disallows NUL in argv, making the encoding unambiguous.
        key.push(0);
    }
    // A user-supplied label cannot begin with NUL.
    format!("\0run:{}", digest(key))
}

fn read_output(mut reader: io::PipeReader) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    (&mut reader).take(MAX as u64 + 1).read_to_end(&mut data)?;
    // Drain excess without allocating or prematurely breaking the child pipe.
    // The validator will reject the whole result and store nothing.
    if data.len() > MAX {
        io::copy(&mut reader, &mut io::sink())?;
    }
    Ok(data)
}

fn capture(argv: &[OsString], mask: libc::mode_t, code: &mut u8) -> Result<(ExitStatus, Vec<u8>)> {
    let (reader, writer) = io::pipe()?;
    let (send, recv) = mpsc::sync_channel(1);
    // Start the reader first so no command runs if worker creation fails.
    let worker = thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            let _ = send.send(read_output(reader));
        })?;
    let mut child = Command::new(&argv[0]);
    child
        .args(&argv[1..])
        .stdout(writer.try_clone()?)
        .stderr(writer);
    // SAFETY: restore the caller's file creation mask in the child only.
    // umask is async-signal-safe. No allocation, locks or Rust I/O after fork.
    unsafe {
        child.pre_exec(move || {
            libc::umask(mask);
            Ok(())
        });
    }
    let mut proc = child.spawn().map_err(|e| {
        *code = if e.kind() == io::ErrorKind::NotFound {
            127
        } else {
            126
        };
        anyhow::anyhow!("could not start command: {e}")
    })?;
    drop(child); // Close both parent-side writers before waiting for EOF.
    let status = proc.wait()?;
    let child_code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) as u8;
    *code = if status.success() { 125 } else { child_code };
    let data = match recv.recv_timeout(Duration::from_secs(2)) {
        Ok(value) => value,
        Err(_) => {
            bail!("command exited but output did not close. No snapshot was taken")
        }
    };
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("output reader stopped"))?;
    let raw = data?;
    *code = child_code;
    Ok((status, raw))
}

fn failure(raw: &str, label: &str, args: &Args, delivery: &mut super::Delivery) -> Result<Pending> {
    if raw.is_empty() {
        let text = format!("[{label} · no output]\n");
        let n = count(&text);
        return Ok(Pending::new("run/failure", text, 0, n));
    }
    let id = digest(raw);
    let source = count(raw);
    let out = if args.issues {
        exactfold::issues::render(raw, &id, args.context, args.budget, true, Some(label))?.1
    } else {
        let full = format!("[{label} · exactfold get {id}]\n{raw}");
        if let Some(cap) = args.budget.filter(|&n| count(&full) > n) {
            budget::preview(
                raw,
                &id,
                cap,
                budget::Options {
                    note: label,
                    context: args.context,
                    structured: false,
                    ..Default::default()
                },
            )?
        } else {
            full
        }
    };
    delivery.preview(args, &id, &out, Some(label));
    let snapshot = storage::Encoded::new(&id, raw, source, None)?;
    Ok(Pending::from_snapshot(
        "run/failure",
        out,
        snapshot,
        source,
        None,
    ))
}

pub(super) fn run(
    mask: libc::mode_t,
    code: &mut u8,
    delivery: &mut super::Delivery,
) -> Result<String> {
    let cmd = Run::parse_from(env::args_os().skip(1));
    ensure!(!cmd.command[0].is_empty(), "empty program name");
    let mut args = Args {
        file: "-".into(),
        budget: cmd.budget,
        issues: cmd.issues,
        independent: cmd.independent,
        key: if cmd.delta {
            Some(command_key(&cmd.command))
        } else {
            cmd.key
        },
        baseline: cmd.baseline,
        against: cmd.against,
        query: cmd.query.iter().map(|q| text::fold_case(q)).collect(),
        context: cmd.context,
        ..Default::default()
    };
    args.check()?;
    super::session()?;
    *code = 125;
    // Fail before side effects if the snapshot store is unusable, and hold
    // neither the database lock nor a database descriptor while the child runs.
    if let Some(base) = args.against.take() {
        // A child (or another writer) can change a label. Pin its current
        // content ID before launch so a later lookup cannot change the base.
        args.against = Some(with_store(|db, _| {
            let id = super::recall::resolve(db, &base)?;
            db.require(&id)?;
            Ok(id)
        })?);
    } else {
        drop(storage::open()?);
    }
    let (status, bytes) = capture(&cmd.command, mask, code)?;
    let display = if let Some(n) = status.signal() {
        format!("signal {n}")
    } else {
        format!("exit {code}")
    };
    if status.success() {
        // A successful child with unusable output must not indicate success.
        *code = 125;
    }
    let raw = input::decode(bytes).map_err(|e| anyhow::anyhow!("{display} · {e}"))?;
    let out = if status.success() {
        args.view(raw, delivery)
    } else {
        failure(&raw, &display, &args, delivery)
            .and_then(|prepared| delivery.stage(|db, _, _| prepared.commit(db)))
    }
    .with_context(|| format!("{display} · processing captured output failed"))?;
    if status.success() {
        *code = 0;
    }
    Ok(out)
}
