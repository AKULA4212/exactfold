//! Failure evidence stays verbatim and query scopes still take precedence.
use exactfold::{
    budget::{self, Options},
    count,
    storage::digest,
};

fn preview(text: &str, budget: usize) -> String {
    let out = budget::preview(text, &digest(text), budget, Options::default()).unwrap();
    assert!(count(&out) <= budget);
    for line in out.lines().skip(1) {
        let (id, body) = line.split_once('|').unwrap();
        let actual = text.lines().nth(id.parse::<usize>().unwrap() - 1).unwrap();
        if !body.contains('…') {
            assert_eq!(body, actual);
        }
    }
    out
}

#[test]
fn empty_counters_are_not_failures() {
    let mut rows = (1..=700)
        .map(|i| {
            format!(
                "worker {i} status: 0 errors, 0 failures, total {}\n",
                i + 77
            )
        })
        .collect::<Vec<_>>();
    for failure in [
        "cp: cannot create 'new': No space left on device\n",
        "Не удалось записать лог\n",
        "sh: line 12: compute: command not found\n",
        "no errors, but FATAL: database unreachable\n",
        "service: errors=0 failures=0, 1 timeout\n",
    ] {
        rows[303] = failure.to_string();
        let body = preview(&rows.concat(), 100);
        assert!(
            body.contains(failure) && body.contains("alerts 1/1"),
            "{body}"
        );
    }
}

#[test]
fn rust_panic_and_both_operands_survive_test_chatter() {
    let mut s = (0..180)
        .map(|i| format!("test part_{i} ... ok\n"))
        .collect::<String>();
    s.push_str("failures:\n---- queue stdout ----\nthread 'queue' panicked at src/jobs.rs:87:5:\nassertion failed: size changed\n  left: 6291\n right: 8377\nnote: run again for a trace\n\nfailures:\n    queue\n\ntest result: FAILED. 180 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n");
    let out = preview(&s, 130);
    for needle in [
        "src/jobs.rs:87:5",
        "size changed",
        "6291",
        "8377",
        "180 passed",
    ] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
}

#[test]
fn traceback_keeps_location_and_terminal_exception() {
    let s = format!(
        "{}Traceback (most recent call last):\n  File \"top.py\", line 88, in main\n    open_db()\n  File \"store.py\", line 7, in open_db\n    raise LookupError('map absent')\nLookupError: map absent\n{}",
        "test_other ... ok\n".repeat(90),
        "skipping\n".repeat(250)
    );
    let out = preview(&s, 110);
    for needle in ["top.py", "store.py", "LookupError: map absent"] {
        assert!(out.contains(needle), "{out}");
    }
}

#[test]
fn tap_keeps_context_and_is_not_injected_into_search() {
    let s = format!(
        "{}\nnot ok 123 - cart signing\n  ---\n  duration_ms: 0.550\n  location: 'cart.ts:59'\n  failureType: 'testCodeFailure'\n  error: bad total\n  code: 'ERR_ASSERTION'\n  actual: 501\n  expected: 509\n  ...\n{}# tests 200\n# pass 199\n# fail 1\n",
        "ok 122 - previous\n".repeat(122),
        "ok 124 - next\n".repeat(78)
    );
    let out = preview(&s, 120);
    for needle in [
        "cart signing",
        "ERR_ASSERTION",
        "cart.ts:59",
        "501",
        "509",
        "# fail 1",
    ] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
    let scoped = budget::preview(
        &s,
        &digest(&s),
        100,
        Options {
            terms: &["previous".into()],
            context: 0,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!scoped.contains("cart") && scoped.contains("previous"));
}

#[test]
fn separate_panics_get_a_fair_chance() {
    let mut s = "preparing\n".repeat(30);
    for module in ["first", "second", "third"] {
        s.push_str(&format!("thread '{module}' panicked at {module}.rs:12:8:\n{module} mismatch\nleft: 2\nright: 3\n"));
        s.push_str(&"stack trace here\n".repeat(30));
    }
    let out = preview(&s, 120);
    for needle in ["first.rs", "second.rs", "third.rs"] {
        assert!(out.contains(needle), "{out}");
    }
}

#[test]
fn keep_system_failures_in_self_contained_and_recent_views() {
    use exactfold::{aliases, compact, repeat, text};

    let path = "/var/tmp/sample/project/build/temporary/output/";
    let mut source = String::new();
    let mut failures = Vec::new();
    for i in 1..=140 {
        let detail = match i {
            22 => "No space left on device",
            41 => "command not found",
            69 => "Нет места на диске",
            82 => "connection refused",
            _ => "copied",
        };
        let row = format!("{path}part-{i}.log {detail}\n");
        if detail != "copied" {
            failures.push(row.clone());
        }
        source.push_str(&row);
    }
    let prior = repeat::visible(&source, "raw", &source, b"scope");
    for attempt in [
        repeat::fold(&source, &[prior], b"scope"),
        compact::paths(&source),
        compact::series(&source),
        text::prefixes(&source),
        text::numeric(&source),
        aliases::phrases(&source),
    ] {
        let body = attempt.expect("candidate for repeated source");
        for bad in &failures {
            assert!(body.contains(bad), "{bad} should be visible");
        }
    }
    let numbered = source
        .lines()
        .enumerate()
        .map(|(i, row)| format!("{}|{row}\n", i + 1))
        .collect::<String>();
    assert!(
        text::numbered(&numbered)
            .unwrap()
            .contains(&format!("22|{}", failures[0]))
    );
    assert!(
        text::select(&source, &["part-4.log".to_owned()], 0)
            .contains("4 possible diagnostics omitted at L22,41,69,82")
    );
}

#[test]
fn sgr_in_the_middle_of_an_alert_does_not_hide_its_position() {
    use exactfold::text;
    let marker = "💡 \x1b[38:5:27m";
    let sentence = format!("{marker}FA\x1b[1mTAL\x1b[m disk is full");
    assert_eq!(text::critical(&sentence), Some(marker.len()));
    assert_eq!(text::severe(&sentence), Some(marker.len()));
    for tail in [
        &sentence[..],
        "sh: co\x1b[32mmmand not found\x1b[m",
        "не най\x1b[4mден файл\x1b[m",
    ] {
        let raw = format!(
            "{}\n{} {tail}\n{}",
            "ok\n".repeat(100),
            "длинная строка ".repeat(1200),
            "ok\n".repeat(70)
        );
        let out = preview(&raw, 130);
        assert!(out.contains(tail), "{out}");
        assert!(out.contains("alerts 1/1"));
        exactfold::input::validate(&out).unwrap();
    }
}

#[test]
fn pytest_locations_and_values_survive_captured_progress() {
    let source = format!(
        "============================= test session starts ==============================\n{}\
         =================================== FAILURES ===================================\n\
         ________________________________ test_invoice ________________________________\n\
         E       assert 87345 == 17934\n\
         test_store.py:67: AssertionError\n\
         ----------------------------- Captured stdout call -----------------------------\n{}\
         =========================== short test summary info ============================\n\
         FAILED test_store.py::test_invoice - assert 87345 == 17934\n\
         ========================= 1 failed, 103 passed in 0.7s =========================\n",
        "test_store.py::test_catalog PASSED\n".repeat(103),
        "worker has 0 failures, 0 errors\n".repeat(300)
    );
    let out = preview(&source, 120);
    for fact in [
        "test_invoice",
        "87345",
        "17934",
        "test_store.py:67",
        "1 failed, 103 passed",
    ] {
        assert!(out.contains(fact), "{fact}: {out}");
    }
}

#[test]
fn pytest_without_summary_retains_the_assertion() {
    let source = format!(
        "{}=================================== FAILURES ===================================\n\
         ______________________________ test_sync ______________________________\n\
         E       assert 'p-350' == 'p-837'\n\
         test_store.py:72: AssertionError\n\
         ======================== 1 failed, 200 passed in 1.5s ========================\n",
        "test_store.py::test_list PASSED\n".repeat(200)
    );
    let out = preview(&source, 110);
    for fact in [
        "test_sync",
        "p-350",
        "p-837",
        "test_store.py:72",
        "1 failed, 200 passed",
    ] {
        assert!(out.contains(fact), "{fact}: {out}");
    }
}

#[test]
fn pytest_does_not_spend_every_token_on_one_giant_summary_row() {
    let dump = "xx".repeat(512);
    let mut source =
        "============================== FAILURES ==============================\n".to_string();
    let mut summary =
        "=================== short test summary info ===================\n".to_string();
    for (name, line) in [("test_sort", 71), ("test_score", 97), ("test_send", 168)] {
        source.push_str(&format!(
            "________________ {name} ________________\ncore.py:{line}: in {name}\nE   AssertionError: failed to find {name} in '{dump}'\n"
        ));
        summary.push_str(&format!(
            "FAILED core.py::Suite::{name} - AssertionError: failed to find {name} in '{dump}'\n"
        ));
    }
    source.push_str(&summary);
    let out = preview(&source, 90);
    for fact in [
        "core.py:71: in test_sort",
        "core.py:97: in test_score",
        "core.py:168: in test_send",
    ] {
        assert!(out.contains(fact), "{fact}: {out}");
    }
}

#[test]
fn pytest_first_locations_and_messages_beat_shared_dependency_frames() {
    let mut input = "========================= FAILURES =========================\n".to_owned();
    let mut summary = "=============== short test summary info ===============\n".to_owned();
    for (name, line, reason) in [
        ("test_queue", 12, "over capacity"),
        ("test_open", 23, "missing basket"),
        ("test_widgets", 34, "unknown label"),
    ] {
        input.push_str(&format!("_______________________________ {name} _______________________________\nservice.py:{line}: \n"));
        for i in 0..15 {
            input.push_str(&format!(
                "/usr/lib/example/dependency/module.py:{i}: in layer_{i}\n"
            ));
        }
        input.push_str(&format!("E   ValueError: {reason}\n"));
        summary.push_str(&format!("FAILED service.py::{name} - ValueError: ...\n"));
    }
    input.push_str(&summary);
    input.push_str("3 failed, 12 passed in 0.1s\n");
    let out = preview(&input, 190);
    for marker in [
        "test_queue",
        "test_open",
        "test_widgets",
        "service.py:12",
        "service.py:23",
        "service.py:34",
        "over capacity",
        "missing basket",
        "unknown label",
        "3 failed, 12 passed",
    ] {
        assert!(out.contains(marker), "missing {marker} in {out}");
    }
    assert!(out.contains("clipped") && out.contains("…test_"));
}

#[test]
fn pytest_large_messages_share_the_remaining_budget() {
    let mut report = "================= FAILURES =================\n".to_owned();
    let mut summary = "============== short test summary info ==============\n".to_owned();
    for i in 1..=3 {
        let name = format!("test_worker_{i}");
        report.push_str(&format!("___________ {name} ___________\nservice.py:{i}: in {name}\nE   AssertionError: actual={i}72 expected={i}97 diagnostics {}\n", "worker received more input ".repeat(100)));
        summary.push_str(&format!(
            "FAILED service.py::{name} - AssertionError: ...\n"
        ));
    }
    report.push_str(&summary);
    report.push_str("3 failed in 0.1s\n");
    let out = preview(&report, 190);
    for i in 1..=3 {
        assert!(
            out.contains(&format!("actual={i}72 expected={i}97")),
            "{out}"
        );
    }
    assert!(out.contains("3 failed"));
}

#[test]
fn rustc_suggestions_survive_far_from_the_primary_span() {
    let noise = "building a dependency\n".repeat(90);
    let source = format!(
        "{noise}error[E0308]: mismatched types\n  --> src/a.rs:5:4\n{noise}   = help: pass a string instead\nnote: the parameter is defined here\n  --> src/b.rs:77:9\n{noise}"
    );
    let out = preview(&source, 160);
    for expected in [
        "error[E0308]: mismatched types",
        "src/a.rs:5:4",
        "help: pass a string instead",
        "src/b.rs:77:9",
        "note: the parameter is defined here",
    ] {
        assert!(out.contains(expected), "{out}");
    }
}

#[test]
fn keep_a_short_outcome_without_cutting_the_comparison_operands() {
    // At the point where a longer assertion snippet first fits, its
    // "clipped" marker must not silently evict the entire outcome.
    let log = format!(
        "{}============ FAILURES ============\n\
         __________ test_chunks __________\n\
         test_paging.py:84: in test_chunks\n\
         E   AssertionError: 'page 7' not found in 'page 8 with {}'\n\
         ======== short test summary info ========\n\
         FAILED test_paging.py::test_chunks - AssertionError: {}\n\
         ========== 1 failed, 39 passed in 0.02s ==========\n",
        "running task\n".repeat(80),
        "repeated payload ".repeat(110),
        "repeated payload ".repeat(110)
    );
    for cap in 100..=168 {
        let reply = budget::preview(
            &log,
            &digest(&log),
            cap,
            Options {
                note: "exit 1",
                structured: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(count(&reply) <= cap, "{cap}");
        for key in ["test_paging.py:84", "page 7", "page 8", "1 failed"] {
            assert!(reply.contains(key), "cap {cap} missed {key}\n{reply}");
        }
    }
}

#[test]
fn prefer_distinct_tap_operands_to_generic_codes() {
    let source = "ok 1 - ready\n".repeat(60)
        + "not ok 61 - orders\n  ---\n  location: 'test.mjs:5:4'\n  code: 'ERR_ASSERTION'\n  expected: 10632\n  actual: 72025\n  ...\n"
        + "not ok 62 - stock\n  ---\n  location: 'test.mjs:9:4'\n  code: 'ERR_ASSERTION'\n  expected: 18374\n  actual: 55528\n  ...\n"
        + "# tests 62\n# pass 60\n# fail 2\n";
    for cap in 130..=176 {
        let reply = preview(&source, cap);
        for key in [
            "orders", "stock", "10632", "72025", "18374", "55528", "# fail 2",
        ] {
            assert!(reply.contains(key), "cap {cap} missed {key}\n{reply}");
        }
    }
}
