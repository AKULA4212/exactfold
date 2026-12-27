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

#[test]
fn jsonl_replay_only_measures_explicit_text_outputs_and_persists_nothing() {
    use serde_json::json;
    let home = Sandbox::new();
    let log = (0..200)
        .map(|i| format!("worker {i} completed job {} in {}ms\n", i * 5, i % 150))
        .collect::<String>();
    let small = "alpha marker";
    let tail = "second result";
    let hidden = "this text is not an output";
    let items = [
        json!(small),
        json!({"type":"response_item","payload":{"type":"custom_tool_call_output","output":format!("Script completed\nWall time: 0.02 seconds\nOutput:\n{log}")}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","output":[{"type":"input_text","text":"Chunk ID: x1\nWall time: 1 second\nProcess exited with code 0\nOriginal token count: 2\nOutput:"},{"type":"text","text":tail}]}}),
        json!({"type":"response_item","payload":{"type":"message","output":hidden}}),
        json!({"type":"response_item","payload":{"type":"function_call","arguments":"touch must-not-exist","output":hidden}}),
        json!({"type":"response_item","payload":{"type":"custom_tool_call_output","output":"Script running with cell ID 3\nWall time: 1.0 seconds\nOutput:\nignore"}}),
        json!({"type":"response_item","payload":{"type":"custom_tool_call_output","output":"Script failed\nWall time: 1.0 seconds\nOutput:\nWarning: truncated output\nprivate"}}),
        json!({"type":"response_item","payload":{"type":"custom_tool_call_output","output":[{"type":"image","text":"ignore"}]}}),
        json!("PASSWORD=private-example"),
        json!(" "),
    ];
    let mut jsonl = items.iter().map(|v| format!("{v}\n")).collect::<String>();
    jsonl.push_str("{malformed\n");
    let report = home.ok(&["cost", "--replay", "-", "-b", "120", "--json"], &jsonl);
    let summary: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(summary["rows"], 11);
    assert_eq!(summary["inputs"], 3);
    assert_eq!(summary["source"], count(small) + count(&log) + count(tail));
    assert_eq!(
        summary["skipped"],
        json!({"rejected":1,"incomplete_or_unknown":3,"other":2,"malformed":1,"oversized":0,"empty":1})
    );
    for term in [
        small,
        "worker",
        tail,
        hidden,
        "private",
        "password",
        "must-not-exist",
        &digest(&log),
    ] {
        assert!(!report.to_lowercase().contains(term), "{term}");
    }
    assert_eq!(std::fs::read_dir(&home.0).unwrap().count(), 0);
    for (i, args) in [vec!["--independent"], vec!["--independent", "-b", "120"]]
        .iter()
        .enumerate()
    {
        let v = home.ok(args, &log);
        let row = &summary["views"][i];
        let shown = count(small) + count(&v) + count(tail);
        assert_eq!(row["shown"], shown);
        assert_eq!(row["partial"], usize::from(v.starts_with("[preview ")));
        assert_eq!(row["changed"], 1);
        assert_eq!(row["calls"], 3);
        assert_eq!(
            row["full_restore_tokens"],
            count(&format!("exactfold get {}", digest(&log))) + count(&log)
        );
    }
    assert_eq!(summary["views"][2]["calls"], 1);
    assert_eq!(summary["views"][2]["shown"], summary["views"][1]["shown"]);
    assert_eq!(
        summary["views"][2]["pipe_tokens"],
        count(" | exactfold -b 120")
    );
}

#[test]
fn replay_discards_a_long_row_without_reading_its_tail_as_another_output() {
    let home = Sandbox::new();
    let file = home.0.join("hidden-path.jsonl");
    let row = format!(
        "{}\"unwanted\"\n\"ok\"\n\"last\"",
        " ".repeat(2 * exactfold::MAX + 1)
    );
    std::fs::write(&file, row).unwrap();
    let view = home.ok(&["cost", "--replay", "hidden-path.jsonl", "--json"], "");
    assert!(!view.contains("unwanted") && !view.contains("hidden-path"));
    let summary: Value = serde_json::from_str(&view).unwrap();
    assert_eq!(summary["rows"], 3);
    assert_eq!(summary["skipped"]["oversized"], 1);
    assert_eq!(summary["source"], count("ok") + count("last"));
    assert_eq!(summary["views"][0]["net"], -6);
    assert_eq!(summary["views"][2]["net"], 0);
    assert!(!home.file().exists());
    for flags in [
        &["cost", "--replay"][..],
        &["cost", "--replay", "-", "--demo"],
        &["cost", "--replay", "-", "--outline"],
        &["cost", "--replay", "-", "-q", "ignored"],
        &["cost", "--replay", "-", "-C", "5"],
        &["cost", "--replay", "-", "-b", "79"],
        &["cost", "--replay", "."],
    ] {
        home.bad(flags, b"");
    }
    assert!(!home.file().exists());
}

#[test]
fn offline_html_only_contains_the_same_aggregate_counters_as_json() {
    let home = Sandbox::new();
    let unique = "private-example-872a</script><img src=never>";
    let input = format!("first line\n{unique}\nthird line\n");
    let file = "private-file-name-872a.txt";
    std::fs::write(home.0.join(file), &input).unwrap();
    let escaped = serde_json::to_string(&input).unwrap();
    for (flags, raw) in [
        (vec!["--demo"], ""),
        (vec!["-q", unique, file], ""),
        (vec!["--replay", "-"], escaped.as_str()),
        (vec!["--replay", "-"], ""),
    ] {
        let run = |kind| home.ok(&[&["cost", kind][..], &flags].concat(), raw);
        let html = run("--html");
        let counters: Value = serde_json::from_str(&run("--json")).unwrap();
        assert!(html.to_ascii_lowercase().starts_with("<!doctype html>"));
        assert!(html.contains("default-src 'none'"));
        assert!(html.contains(env!("CARGO_PKG_VERSION")));
        assert!(
            !html.contains(file)
                && !html.contains("private-example")
                && !html.contains(&digest(&input))
        );
        assert!(!html.contains("{{DATA}}") && !html.contains("{{VERSION}}"));
        let embedded = html
            .split_once("id=\"metrics\">")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        assert_eq!(serde_json::from_str::<Value>(embedded).unwrap(), counters);
        for url in [
            "http://",
            "https://",
            "<script src=",
            "<iframe",
            "<img",
            "fetch(",
            "localStorage",
        ] {
            assert!(!html.contains(url), "{url}");
        }
    }
    home.bad(&["cost", "--html", "--json", "--demo"], b"");
    assert!(!home.file().exists());
}
