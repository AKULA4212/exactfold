//! Dry runs must agree with the CLI and leave no stored state.
#[allow(dead_code)]
mod support;
use exactfold::{count, storage::digest};
use serde_json::Value;
use support::Sandbox;

fn ledger(sandbox: &Sandbox, args: &[&str], raw: &str) -> Value {
    let mut flags = vec!["cost", "--json"];
    flags.extend_from_slice(args);
    let text = sandbox.ok(&flags, raw);
    assert!(!text.contains(&digest(raw)) && !text.contains("private-fixture"));
    serde_json::from_str(&text).unwrap()
}

fn compare(raw: &str, options: &[&str], budget: usize) {
    let sandbox = Sandbox::new();
    let cap = budget.to_string();
    let mut flags = vec!["-b", cap.as_str()];
    flags.extend_from_slice(options);
    let summary = ledger(&sandbox, &flags, raw);
    assert_eq!(summary["source"], count(raw));
    assert!(!sandbox.file().exists());
    let id = digest(raw);
    let full = count(&format!("exactfold get {id}")) + count(raw);
    for (row, args) in
        summary["views"]
            .as_array()
            .unwrap()
            .iter()
            .zip([&[][..], &flags[..2], &flags])
    {
        let mut call = vec!["--independent"];
        call.extend_from_slice(args);
        let view = sandbox.ok(&call, raw);
        let n = count(&view);
        assert_eq!(row["shown"], n);
        if !args.is_empty() {
            assert!(n <= budget);
        }
        let net = count(raw) as i64 - n as i64 - row["pipe_tokens"].as_i64().unwrap();
        assert_eq!(row["net"], net);
        let fee = if view == raw { 0 } else { full };
        assert_eq!(row["full_restore_tokens"], fee);
        let expected = net as f64 - fee as f64 / 10.;
        assert!((row["net_at_10_percent"].as_f64().unwrap() - expected).abs() < 0.0001);
        if fee > 0 && net > 0 {
            let percent = row["break_even_full_restore_percent"].as_f64().unwrap();
            assert!((percent * fee as f64 - 100. * net as f64).abs() < 0.0001);
        } else {
            assert!(row["break_even_full_restore_percent"].is_null());
        }
    }
    assert_eq!(
        summary["views"].as_array().unwrap().len(),
        if options.is_empty() { 2 } else { 3 }
    );
}

#[test]
fn pipeline_and_readback_match_actual_views() {
    let log = (0..1800)
        .map(|i| {
            if i == 115 {
                "private-fixture: FATAL queue stopped\n".to_owned()
            } else {
                format!(
                    "worker {i} has polled {} requests successfully\n",
                    i * 13 % 953
                )
            }
        })
        .collect::<String>();
    for cap in [80, 160, 400, 2000] {
        compare(&log, &["-q", "private-fixture"], cap);
    }
    let one = format!("{}{}", "private-fixture docs ".repeat(440), "end\n");
    compare(&one, &[], 400);
    let json =
        serde_json::json!({"message":"private-fixture", "records":(0..150).collect::<Vec<_>>()})
            .to_string();
    compare(&json, &["--pointer", "/records/11"], 180);
    let py = (0..120)
        .map(|i| format!("def handle_{i}():\n    return {i}\n\n"))
        .collect::<String>();
    compare(&py, &["--outline"], 120);
    compare(&py, &["-s", "handle_12", "--related"], 150);
}

#[test]
fn negative_estimates_and_command_overhead_are_explicit() {
    let sandbox = Sandbox::new();
    let report = ledger(
        &sandbox,
        &["-q", "worker's", "-C", "0", "-b", "120"],
        "private-fixture\n",
    );
    let rows = report["views"].as_array().unwrap();
    assert_eq!(rows[0]["pipe_tokens"], count(" | exactfold"));
    assert_eq!(rows[1]["pipe_tokens"], count(" | exactfold -C 0 -b 120"));
    assert_eq!(
        rows[2]["pipe_tokens"],
        count(" | exactfold -q 'worker'\\''s' -C 0 -b 120")
    );
    assert!(rows.iter().all(|r| r["net"].as_i64().unwrap() < 0));
    assert!(!sandbox.file().exists());
}

#[test]
fn filename_inference_and_explicit_languages_agree() {
    let sandbox = Sandbox::new();
    let src = "# private-fixture\nfirst paragraph\n\n## details\nsome more text\n".repeat(90);
    let path = "private-fixture.md";
    std::fs::write(sandbox.0.join(path), &src).unwrap();
    let file = ledger(&sandbox, &["--outline", path], "");
    let pipe = ledger(&sandbox, &["--outline", "--lang", "md"], &src);
    assert_eq!(file, pipe);
    assert_eq!(
        file["views"][2]["pipe_tokens"],
        count(" | exactfold --lang markdown --outline -b 400")
    );
    assert!(!sandbox.file().exists());
}

#[test]
fn demo_rejection_and_non_mutation() {
    let sandbox = Sandbox::new();
    let out = sandbox.ok(&["cost", "--demo"], "");
    for label in ["ordinary", "targeted", "capped", "10%", "no snapshot"] {
        assert!(out.contains(label));
    }
    sandbox.bad(&["cost", "--demo", "-"], b"");
    sandbox.bad(&["cost", "--demo", "--outline"], b"");
    sandbox.bad(&["cost", "-b", "40"], b"");
    sandbox.bad(&["cost", "--lang", "md"], b"");
    sandbox.bad(&["cost", "--json"], b"PASSWORD=private-fixture");
    sandbox.bad(&["cost", "-q", "target"], b"\0");
    assert!(!sandbox.file().exists());
    sandbox.ok(&["save", "-k", "example"], "retained\n");
    let before = sandbox.ledger();
    sandbox.ok(&["cost", "--demo"], "");
    assert_eq!(sandbox.ledger(), before);
    assert_eq!(sandbox.ok(&["get", "last"], ""), "retained\n");
}
