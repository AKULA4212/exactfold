//! Structural detection with zero surrounding context.
use exactfold::{count, issues, storage::digest};

fn selection(raw: &str) -> String {
    let source = "worker ran normally\n".repeat(75) + raw + "\nend\n";
    let (_, text) =
        issues::render(&source, &digest(&source), 0, None, true, Some("exit 7")).unwrap();
    assert!(!text.contains("worker ran normally"));
    assert!(text.contains("exit 7"));
    text
}

#[test]
fn lint_code_requires_a_real_location_and_preserves_a_distant_fix() {
    let source = concat!(
        "\x1b[31mF401\x1b[0m [*] unused import 'sys'\r\n",
        " --> путь с пробелами/tool.py:1:8\r\n",
        "  |\r\n1 | import sys\r\n  |        ^^^\r\n  |\r\n",
        "help: remove unused import 'sys'\r\n",
        "work finished\nhelp: unrelated\n",
        "C:\\tools\\defs.pyi:245:25: PLR0912 Too many branches (13 > 12)\n",
        "invalid-syntax: Expected a statement\n  --> stdin:4:5\n",
        "Found 3 errors.\n",
    );
    let view = selection(source);
    for marker in [
        "\x1b[31mF401\x1b[0m",
        "tool.py:1:8\r\n",
        "remove unused import",
        "PLR0912",
        "invalid-syntax",
        "stdin:4:5",
    ] {
        assert!(view.contains(marker), "{view}");
    }
    assert!(!view.contains("unrelated"));
    let source = "done\n".repeat(180) + source;
    let (mode, first) =
        issues::render(&source, &digest(&source), 2, Some(80), true, Some("exit 2")).unwrap();
    assert_eq!(mode, "issues/preview");
    assert!(count(&first) <= 80);
    let (_, rest) = issues::after_preview(&source, &digest(&source), 80, 2, None).unwrap();
    for marker in ["F401", "tool.py:1", "remove unused", "PLR0912", "stdin:4"] {
        assert!(first.contains(marker) || rest.contains(marker));
    }
}

#[test]
fn standalone_codes_and_non_diagnostic_paths_do_not_replace_unknown_failures() {
    for case in [
        "F821 Unknown object\n",
        "E999 Upcoming\n --> archive.txt:16:25\n",
        "input.py:22:11: batch abc\n",
        "U123 unmapped\n --> panel.py:no:1\n",
        "1: Test timeout computed to be: 123\n",
        "100% tests passed, 0 tests failed out of 47\n",
        "4/5 Test #4: compile .............. Passed    0.1 sec\n",
    ] {
        let source = "task in progress\n".repeat(40) + case + "Stopped without a diagnostic\n";
        let (mode, view) =
            issues::render(&source, &digest(&source), 0, None, true, Some("exit 4")).unwrap();
        assert_eq!(mode, "issues/full", "{case}");
        assert!(view.ends_with(&source));
    }
}

#[test]
fn passing_test_names_cannot_explain_an_unknown_failure() {
    for case in [
        "test parser::tests::expected_error ... ok",
        "test errors::roundtrip ... \x1b[32mok\x1b[0m",
        "test_zero_error (a.B) ... ok",
        "ok 1 - failure mode",
        "ok 2 - reports command not found",
        "    --- PASS: TestAPIError (0.00s)",
        "\x1b[32mPASS\x1b[0m tests/expected-error.spec.js",
    ] {
        let raw = "task in progress\n".repeat(32) + "missing artifact\n" + case + "\n";
        let (mode, view) =
            issues::render(&raw, &digest(&raw), 0, None, true, Some("exit 72")).unwrap();
        assert_eq!(mode, "issues/full", "{case}");
        assert!(view.ends_with(&raw));
    }
    for real in [
        "test parser::tests::expected_error ... FAILED",
        "test error: disk ... ok",
        "not ok 8 - failure mode",
        "ok 1 - done. error: missing file",
        "--- FAIL: TestAPIError (0.00s)",
        "--- PASS: TestAPIError (0.00s) error: disk",
        "PASS test/example.test.js error: disk",
    ] {
        assert!(selection(real).contains(real), "{real}");
    }
}

#[test]
fn ctest_alignment_and_indexed_timeout_settings() {
    let view = selection(concat!(
        "1: Test timeout computed to be: 10000000\n",
        "36: prior message\n",
        "  36/2000 Test   #36: original ...***Failed    0.00 sec\n",
        "37/2000 Test   #37: next ....***Failed    0.00 sec\n",
        "next program reported code 725\n",
        "3: Test timeout computed to be: 100. Real timeout exceeded\n",
        "10/2000 Test   #10: external ....***Timeout 0.01 sec\n",
        "38/2000 Test   #38: unrelated .... Passed 0.01 sec\n",
        "3 tests failed out of 2000\n",
    ));
    for msg in [
        "prior message",
        "original",
        "code 725",
        "3 tests failed",
        "external",
        "Real timeout",
    ] {
        assert!(view.contains(msg), "{view}");
    }
    assert!(!view.contains("10000000"));
    assert!(!view.contains("unrelated"));
}

#[test]
fn go_test_checks_both_orders_without_crossing_a_test_boundary() {
    let view = selection(concat!(
        "    ignored_test.go:2: unrelated\n",
        "--- PASS: TestOther (0.01s)\n",
        "=== RUN   TestDelivery\n",
        "    package_test.go:44: delayed\n",
        "--- FAIL: TestDelivery (0.01s)\n",
        "--- FAIL: TestTime (0.00s)\n",
        "    clock_test.go:102: wrong setting 4250\n",
        "    clock_test.go:103: requested 1250\n",
        "FAIL\n",
    ));
    for key in ["TestDelivery", "TestTime", "delayed", "4250", "1250"] {
        assert!(view.contains(key));
    }
    assert!(!view.contains("unrelated"));
}

#[test]
fn ninja_uses_matching_command_echo_and_stops_before_another_step() {
    let view = selection(concat!(
        "[3/6] assemble file\nFAILED: build\nassemble file\nmanifest dropped\n",
        "[4/6] something different\nFAILED: [code=1] bad\nrun xyz\nunrelated\n",
        "[5/6] run part\nFAILED: part\nrun part\n[6/6] check other\n",
        "ninja: build stopped: subcommand failed.\n",
    ));
    assert!(view.contains("manifest dropped"));
    assert!(!view.contains("assemble file"));
    assert!(!view.contains("unrelated"));
    assert!(!view.contains("check other"));
}

#[test]
fn syntax_error_without_a_traceback_includes_the_file_and_caret() {
    let source = concat!(
        "***   File \"module one.py\", line 18\n",
        "    a = 37 *\n",
        "            ^\n",
        "SyntaxError: invalid syntax\n",
        "Compiling next target\n",
        "  File \"stdin\", line 71\n",
        "    run_job()\n",
        "IndentationError: unexpected indent\n",
        "  File \"unrelated.py\", line 32\n",
        "another step\n",
        "SyntaxError: something else",
    );
    let view = selection(source);
    for marker in [
        "module one.py",
        "37 *",
        "    ^",
        "stdin",
        "line 71",
        "run_job",
    ] {
        assert!(view.contains(marker), "{view}");
    }
    assert!(!view.contains("unrelated"));
}

#[test]
fn a_typescript_underline_is_optional_only_for_an_exact_quoted_span() {
    let simple = selection(
        "path/to/app.ts:3:7 - error TS2304: Cannot find name 'absent'.\n\n3 const absent\n        ~~~~~~\n",
    );
    assert!(simple.contains("3 const absent"));
    assert!(!simple.contains("~~~~~~"));
    for (column, phrase, body) in [
        ("7", "number", "3 const absent"),
        ("7", "absent", "3 const\tabsent"),
        ("7", "absent", "3  пример absent"),
        ("6", "absent", "3 const absent"),
        (
            "999999999999999999999999999999999999",
            "absent",
            "3 const absent",
        ),
    ] {
        let raw = format!(
            "path/to/модуль.tsx:3:{column} - error TS2322: Cannot assign '{phrase}'.\n\n{body}\n        ~~~~~~\n"
        );
        let view = selection(&raw);
        assert!(view.contains(body) && view.contains("~~~~~~"), "{view}");
    }
    let view = selection(
        "main.ts:3:7 - error TS2304: Cannot find name 'absent'.\n4 unrelated\n  ~~~~~~~~~\n",
    );
    assert!(!view.contains("unrelated"));
}

#[test]
fn go_subtests_keep_their_own_locations_when_results_are_delayed() {
    let view = selection(concat!(
        "=== RUN   TestDB/open\n",
        "    store_test.go:178: value 22033\n",
        "=== RUN   TestDB/open_extra\n",
        "    store_test.go:187: unrelated\n",
        "--- PASS: TestDB/open_extra (0.01s)\n",
        "=== RUN   TestDB/close\n",
        "    store_test.go:190: value 16728\n",
        "--- FAIL: TestDB (0.00s)\n",
        "    --- FAIL: TestDB/open (0.00s)\n",
        "    --- FAIL: TestDB/close (0.00s)\n",
    ));
    for marker in ["TestDB/open", "TestDB/close", "22033", "16728"] {
        assert!(view.contains(marker), "{view}");
    }
    assert!(!view.contains("unrelated"));
}

#[test]
fn node_spec_retains_operands_without_attaching_another_tests_output() {
    let view = selection(concat!(
        "test at service.mjs:4:12\n",
        "✖ save shipment (0.12ms)\n",
        "  AssertionError [ERR_ASSERTION]: comparison\n",
        "    at internal.mjs:4:12\n",
        "    at worker.mjs:14:11\n",
        "    at worker.mjs:16:10\n",
        "    code: 'ERR_ASSERTION',\n",
        "    actual: 12854,\n",
        "    expected: 99818,\n",
        "finished job\n",
        "next job\n",
        "    actual: unrelated\n",
    ));
    for key in ["service.mjs:4:12", "save shipment", "12854", "99818"] {
        assert!(view.contains(key), "{view}");
    }
    assert!(!view.contains("unrelated"));
}

#[test]
fn build_messages_are_bounded_by_the_current_step() {
    let view = selection(concat!(
        "  7: Test command: runner\n",
        "  7: Test timeout computed to be: 720\n",
        "  7: starting\n  7: message A\n  7: cleaning up\n",
        "7/99 Test  #7: compile ...***Failed 0.1 sec\n",
        "8/99 Test  #8: run ...***Failed 0.2 sec\n",
        "starting\nmessage B\ncleaning up\nStart 9: other\n",
        "[1/3] build app\nFAILED: build\nbuild app\n",
        "starting\nmessage C\ncleaning up\n[2/3] unrelated\n",
    ));
    for key in ["message A", "message B", "message C"] {
        assert!(view.contains(key), "{view}");
    }
    assert!(!view.contains("720") && !view.contains("unrelated") && !view.contains("Test command"));
}
