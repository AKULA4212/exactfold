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
    compare(
        &format!("def f():\n{}", "    call(4)\n".repeat(100)),
        &["--at", "31:5"],
        82,
    );
    compare("# A\nabc\n# B\ndef\n", &["--lang", "md", "--at", "4"], 112);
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
    let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -5 +5 @@\n-before\n+after\n";
    compare(patch, &["--changes"], 120);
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
        (vec!["--demo", "--sweep"], ""),
        (vec!["--sweep", file], ""),
        (vec!["--sweep", "--replay", "-"], escaped.as_str()),
        (vec!["--sweep", "--replay", "-"], ""),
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

#[test]
fn sweep_agrees_with_each_independent_cap_and_preserves_input_counts() {
    let dir = Sandbox::new();
    let long: String = (0..160)
        .map(|i| {
            format!(
                "test {} case {i} took {}ms\n",
                (b'A' + (i % 26) as u8) as char,
                i * 19
            )
        })
        .collect();
    let short = "ok\n";
    let rows = [short, &long, "  ", "password=private-fixture\n"]
        .into_iter()
        .map(|text| serde_json::to_string(text).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let report = ledger(&dir, &["--sweep", "--replay", "-", "-b", "517"], &rows);
    assert_eq!(report["inputs"], 2);
    assert_eq!(report["rows"], 4);
    assert_eq!(report["skipped"]["rejected"], 1);
    assert_eq!(report["skipped"]["empty"], 1);
    let sweep = report["sweep"].as_array().unwrap();
    let caps = [80, 120, 240, 400, 517, 800, 1600, 3200];
    assert_eq!(sweep.len(), caps.len());
    for (row, cap) in sweep.iter().zip(caps) {
        let amount = cap.to_string();
        let alone = ledger(&dir, &["--replay", "-", "-b", &amount], &rows);
        assert_eq!(row["budget"], cap);
        assert!(alone.get("sweep").is_none());
        assert_eq!(row["views"], alone["views"]);
        assert_eq!(report["skipped"], alone["skipped"]);
        assert_eq!(report["source"], alone["source"]);
        if cap == 517 {
            assert_eq!(report["views"], alone["views"]);
        }
    }
    assert!(!dir.file().exists());
    for row in sweep {
        let cap = row["budget"].as_u64().unwrap() as usize;
        let output = dir.ok(&["--independent", "-b", &cap.to_string()], &long);
        let capped = &row["views"][1];
        assert_eq!(capped["shown"], count(&output) + count(short));
        assert!(count(&output) <= cap);
        assert_eq!(
            capped["partial"],
            usize::from(output.starts_with("[preview "))
        );
        assert_eq!(
            capped["pipe_tokens"],
            2 * count(&format!(" | exactfold -b {cap}"))
        );
        if output != long {
            assert_eq!(dir.ok(&["get", &digest(&long)], ""), long);
        }
    }
}

#[test]
fn sweep_defaults_are_unique_and_synthetic_results_are_labeled() {
    let dir = Sandbox::new();
    let demo = ledger(&dir, &["--sweep", "--demo"], "");
    assert_eq!(demo["demo"], true);
    assert_eq!(demo["inputs"], 11);
    assert_eq!(demo["sweep"].as_array().unwrap().len(), 7);
    assert_eq!(demo["views"], demo["sweep"][3]["views"]);
    assert!(demo["sweep"][0]["views"][1]["partial"].as_u64().unwrap() > 0);
    assert_eq!(demo["sweep"][6]["views"][1]["partial"], 0);
    let single = ledger(&dir, &["--sweep", "-"], "one line\n");
    assert_eq!(single["inputs"], 1);
    assert_eq!(single["source"], count("one line\n"));
    assert_eq!(single["sweep"][6]["views"][2]["calls"], 0);
    assert!(single["views"][1]["net"].as_i64().unwrap() < 0);
    let empty = dir.ok(&["cost", "--sweep", "--replay", "-"], "");
    assert!(empty.contains("No supported text") && !empty.contains("NaN"));
    for flags in [
        &["--outline"][..],
        &["--pointer", "/x"],
        &["-q", "log"],
        &["-C", "4"],
        &["-b", "79"],
    ] {
        dir.bad(
            &[&["cost", "--sweep"][..], flags].concat(),
            b"private-fixture",
        );
    }
    assert!(!dir.file().exists());
}

#[test]
fn exact_blocks_have_the_same_cost_on_a_dry_run() {
    let raw = "private-fixture with data\n".repeat(90);
    compare(&raw, &["-L", "1,4,11:15,12"], 240);
    let s = Sandbox::new();
    s.bad(&["cost", "--lines", "1,99"], raw.as_bytes());
    s.bad(&["cost", "--lines", "1,2:80", "-b", "80"], raw.as_bytes());
    assert!(!s.file().exists());
}

#[test]
fn diagnostic_cost_uses_the_same_renderer_and_does_not_leak_the_input() {
    let raw = "private-fixture with data\n".repeat(90) + "ERROR: unexpected state\n";
    compare(&raw, &["--issues"], 240);
    compare(&raw, &["--issues", "-C", "0"], 160);
    compare(&"ERROR: private-fixture\n".repeat(80), &["--issues"], 80);
    let s = Sandbox::new();
    s.bad(&["cost", "--issues", "-q", "x"], raw.as_bytes());
    s.bad(&["cost", "--replay", "--issues", "-"], raw.as_bytes());
    let demo = ledger(&s, &["--demo", "--issues"], "");
    assert_eq!(demo["views"][2]["mode"], "issues");
    assert!(!s.file().exists());
}

#[test]
fn rejecting_conflicting_selectors_does_not_require_draining_stdin() {
    let s = Sandbox::new();
    // Exceeds a typical Linux pipe buffer. The parser can reject this
    // pair before consuming the stream, even under heavy scheduling load.
    s.bad(
        &["cost", "--issues", "--outline"],
        &vec![b'x'; 2 * 1024 * 1024],
    );
    assert!(!s.file().exists());
}

#[test]
fn reading_only_the_remainder_includes_its_command_and_each_fallback() {
    let dir = Sandbox::new();
    let log = (0..190)
        .map(|n| format!("item {n:03} • {} = {:08x} units 🦀\n", n * 19, n * 3691))
        .collect::<String>();
    let other = "unchanged line repeated many times for direct folding\n".repeat(165);
    let list = (0..180)
        .map(|i| serde_json::json!({"n":i,"string":"hello"}))
        .collect::<Vec<_>>();
    let structured = serde_json::to_string(&list).unwrap();
    let stream = [&log, &other, &structured]
        .map(|s| serde_json::to_string(s).unwrap())
        .join("\n");
    let single = ledger(&dir, &["-b", "400", "-C", "0"], &log);
    let total = ledger(&dir, &["--sweep", "-b", "400", "--replay", "-"], &stream);
    assert!(!dir.file().exists());

    let id = digest(&log);
    dir.ok(&["--independent", "-b", "400", "-C", "0"], &log);
    let r = dir.ok(&["get", &id, "--after-preview", "400", "-C", "0"], "");
    let expected = count(&format!("exactfold get {id} --after-preview 400 -C 0")) + count(&r);
    let a = &single["views"][1]["after_preview"];
    assert_eq!(a["eligible"], 1);
    assert_eq!(a["remainder_tokens"], expected);
    assert_eq!(a["total_with_fallback"], expected);

    for case in total["sweep"].as_array().unwrap() {
        let cap = case["budget"].to_string();
        let mut full = 0;
        let mut with_remainder = 0;
        let mut small_reopens = 0;
        let mut eligible = 0;
        let mut wins = 0;
        let mut losses = 0;
        for data in [&log, &other, &structured] {
            let display = dir.ok(&["--independent", "-b", &cap], data);
            if &display == data {
                continue;
            }
            let key = digest(data);
            let fee = count(&format!("exactfold get {key}")) + count(data);
            full += fee;
            if count(data) <= case["budget"].as_u64().unwrap() as usize {
                small_reopens += fee;
            }
            if display.starts_with("[preview ")
                && !display.lines().next().unwrap().contains("--pointer")
            {
                eligible += 1;
                let next = dir.ok(&["get", &key, "--after-preview", &cap], "");
                let rest =
                    count(&format!("exactfold get {key} --after-preview {cap}")) + count(&next);
                wins += usize::from(rest < fee);
                losses += usize::from(rest > fee);
                with_remainder += rest;
            } else {
                with_remainder += fee;
            }
        }
        let row = &case["views"][1];
        assert_eq!(row["full_restore_tokens"], full);
        let after = &row["after_preview"];
        assert_eq!(after["eligible"], eligible);
        assert_eq!(after["smaller"], wins);
        assert_eq!(after["larger"], losses);
        assert_eq!(after["total_with_fallback"], with_remainder);
        let large = &case["views"][2]["after_preview"];
        assert_eq!(large["eligible"], eligible);
        assert_eq!(large["remainder_tokens"], after["remainder_tokens"]);
        assert_eq!(large["total_with_fallback"], with_remainder - small_reopens);
    }
}

#[test]
fn projections_include_columns_array_and_offset_in_the_command_cost() {
    let raw = r#"{"records":[{"a":1,"b":2},{"a":3,"b":4}],"x":true,"private-fixture":1}"#;
    compare(raw, &["-p", "/x", "-p", "/private-fixture"], 100);
    compare(raw, &["--each", "/records", "-p", "/b", "-p", "/a"], 80);
    let tmp = Sandbox::new();
    let report = ledger(
        &tmp,
        &[
            "--each",
            "/records",
            "--skip-rows",
            "1",
            "-p",
            "/a",
            "-p",
            "/b",
            "-b",
            "90",
        ],
        raw,
    );
    assert_eq!(
        report["views"][2]["pipe_tokens"],
        count(" | exactfold --each '/records' --skip-rows 1 --pointer '/a' --pointer '/b' -b 90")
    );
    assert!(!tmp.file().exists());
}

#[test]
fn multiple_locations_price_the_entire_argument_and_shared_reply() {
    let data = format!(
        "def f():\n{}def g():\n    return 7\n",
        "    print('sample')\n".repeat(50)
    );
    let flags = ["--at", "53:5,21,21"];
    compare(&data, &flags, 120);
    compare(&data, &flags, 900);
    let dir = Sandbox::new();
    let summary = ledger(&dir, &flags, &data);
    assert_eq!(
        summary["views"][2]["pipe_tokens"],
        count(" | exactfold --at 53:5,21,21 -b 400")
    );
    dir.bad(&["cost", "--at", "1,72"], data.as_bytes());
    assert!(!dir.file().exists());
}
