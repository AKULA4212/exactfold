//! Diagnostic excerpts remain explicit, verifiable and recoverable.
#[allow(dead_code)]
mod support;
use exactfold::{count, issues, storage::digest};
use std::fs;
use support::Sandbox;

fn noise(n: usize) -> String {
    (0..n)
        .map(|i| format!("worker {i} has 0 failures, no errors and 0 warnings\n"))
        .collect()
}

#[test]
fn separate_evidence_rows_keep_source_order_crlf_and_exact_addresses() {
    let dir = Sandbox::new();
    let raw = format!(
        "{}\x1b[31mERR\x1b[0mOR in module\r\nданные.rs:23: input invalid\r\nactual: 29\r\n{}npm ERR! build stopped\nexpected: 41\n{}end",
        noise(100),
        noise(120),
        noise(70)
    );
    let id = digest(&raw);
    let out = dir.ok(&["--issues", "-C", "0"], &raw);
    let body = "[L101:103]\n\x1b[31mERR\x1b[0mOR in module\r\nданные.rs:23: input invalid\r\nactual: 29\r\n[L224:225]\nnpm ERR! build stopped\nexpected: 41\n[L296]\nend";
    assert_eq!(
        out,
        format!("[issues 6/296 lines · exactfold get {id}]\n{body}")
    );
    assert_eq!(
        dir.ok(&["get", &id, "--issues", "-C", "0"], ""),
        format!("[issues 6/296 lines]\n{body}")
    );
    assert_eq!(dir.ok(&["get", &id, "101:103,224:225,296"], ""), body);
    assert_eq!(dir.ok(&["get", &id], ""), raw);
    assert_eq!(dir.ledger()["totals"]["ordinary_filter_delta"], 0);
}

#[test]
fn failed_command_is_run_once_and_status_and_both_streams_survive() {
    let dir = Sandbox::new();
    let raw =
        noise(100) + "ninja: build stopped: subcommand failed.\nlib/track.c:53: missing input\n";
    let p=dir.call("test",&["run","--issues","-b","180","--","/bin/sh","-c","printf x >> runs; cat; printf 'ninja: build stopped: subcommand failed.\\nlib/track.c:53: missing input\\n' >&2; exit 17"],noise(100).as_bytes());
    assert_eq!(p.status.code(), Some(17));
    assert!(p.stderr.is_empty());
    let out = String::from_utf8(p.stdout).unwrap();
    assert!(out.starts_with("[exit 17 · issues "));
    assert!(out.contains("lib/track.c:53: missing input"));
    assert!(count(&out) <= 180);
    assert_eq!(dir.ok(&["get", &digest(&raw)], ""), raw);
    assert_eq!(fs::read(dir.0.join("runs")).unwrap(), b"x");
    assert_eq!(dir.ledger()["totals"]["ordinary_filter_delta"], 0);
}

#[test]
fn a_warning_or_success_summary_cannot_explain_an_unknown_failure() {
    let dir = Sandbox::new();
    for clue in [
        "",
        "WARNING: normal fallback\n",
        "=== 25 passed in 0.30s ===\n",
    ] {
        let raw = format!(
            "{}{clue}{}task disappeared\n{}",
            noise(70),
            noise(8),
            noise(18)
        );
        let p = dir.call(
            "test",
            &["run", "--issues", "--", "/bin/sh", "-c", "cat; exit 37"],
            raw.as_bytes(),
        );
        assert_eq!(p.status.code(), Some(37));
        assert_eq!(
            String::from_utf8(p.stdout).unwrap(),
            format!("[exit 37 · exactfold get {}]\n{raw}", digest(&raw))
        );
    }
    let p = dir.call(
        "test",
        &["run", "--issues", "--", "/bin/sh", "-c", "exit 6"],
        b"",
    );
    assert_eq!(p.status.code(), Some(6));
    assert_eq!(p.stdout, "[exit 6 · no output]\n".as_bytes());
}

#[test]
fn an_unknown_log_is_not_a_pass_and_a_real_summary_is_an_excerpt() {
    let dir = Sandbox::new();
    let text = noise(115);
    let full = dir.ok(&["--issues"], &text);
    assert_eq!(
        full,
        format!("[full · exactfold get {}]\n{text}", digest(&text))
    );
    assert_eq!(dir.ok(&["get", "last", "--issues"], ""), text);
    let done = text + "test result: ok. 21 passed; 0 failed; 1 ignored; 0 measured\n";
    let out = dir.ok(&["run", "--issues", "--", "/bin/cat"], &done);
    assert!(out.starts_with("[summary 3/116 lines · exactfold get "));
    assert!(out.contains("21 passed; 0 failed; 1 ignored"));
    assert_eq!(dir.ok(&["get", "last"], ""), done);
}

#[test]
fn a_cap_may_reduce_context_or_explicitly_request_a_preview() {
    let dir = Sandbox::new();
    let raw = noise(70)
        + "Fatal problem reading disk A\n"
        + &noise(72)
        + "ERROR invalid index in task B\n";
    let v = dir.ok(&["--issues", "-C", "40", "-b", "125"], &raw);
    assert!(count(&v) <= 125 && v.starts_with("[issues "));
    assert!(v.contains(" · -C ") && v.contains("disk A") && v.contains("task B"));
    let dense = "ERROR while checking row, needs manual review\n".repeat(155);
    for cap in [80, 81, 120, 240, 400] {
        let p = dir.call(
            "test",
            &[
                "run",
                "--issues",
                "-b",
                &cap.to_string(),
                "--",
                "/bin/sh",
                "-c",
                "cat; exit 23",
            ],
            dense.as_bytes(),
        );
        let shown = String::from_utf8(p.stdout).unwrap();
        assert_eq!(p.status.code(), Some(23));
        assert!(
            shown.starts_with("[preview ")
                && shown.contains("exit 23")
                && shown.contains(&digest(&dense))
        );
        assert!(count(&shown) <= cap);
    }
    assert_eq!(dir.ok(&["get", "last"], ""), dense);
}

#[test]
fn impossible_combinations_are_rejected_before_launch_and_validation_precedes_selection() {
    let dir = Sandbox::new();
    for other in [&["-q", "x"][..], &["--delta"][..], &["-k", "tag"][..]] {
        let mut args = vec!["run", "--issues"];
        args.extend_from_slice(other);
        args.extend_from_slice(&["--", "/bin/sh", "-c", "> unexpected"]);
        dir.bad(&args, b"");
    }
    assert!(!dir.0.join("unexpected").exists());
    dir.bad(&["--issues"], b"noise\0\nERROR deliberate\n");
    dir.bad(&["--issues", "--lines", "1:3"], b"noise\nERROR\n");
    assert!(!dir.file().exists());
}

#[test]
fn uncapped_failure_does_not_change_without_the_flag() {
    let raw = noise(140) + "make[2]: *** [build] Error 1\n";
    let dir = Sandbox::new();
    let p = dir.call(
        "test",
        &["run", "--", "/bin/sh", "-c", "cat; exit 4"],
        raw.as_bytes(),
    );
    assert_eq!(
        String::from_utf8(p.stdout).unwrap(),
        format!("[exit 4 · exactfold get {}]\n{raw}", digest(&raw))
    );
    let out = dir.ok(&["--issues", "-C", &usize::MAX.to_string()], &raw);
    assert!(out.ends_with(&raw));
    let (_, preview) =
        issues::render(&raw, &digest(&raw), 0, Some(140), true, Some("exit 4")).unwrap();
    assert!(preview.contains("make[2]") && preview.contains("exit 4") && count(&preview) <= 140);
}

#[test]
fn a_clean_tap_footer_is_a_summary_and_never_proof_of_failure() {
    let dir = Sandbox::new();
    let raw = "ok 3 - report\n".repeat(75)
        + "# tests 75\n# suites 0\n# pass 75\n# fail 0\n# duration_ms 440\n";
    let out = dir.ok(&["--issues", "-C", "0"], &raw);
    assert!(
        out.starts_with("[summary ")
            && out.contains("# tests 75")
            && out.contains("# pass 75\n# fail 0")
    );
    let p = dir.call(
        "test",
        &["run", "--issues", "--", "/bin/sh", "-c", "cat; exit 72"],
        raw.as_bytes(),
    );
    assert_eq!(p.status.code(), Some(72));
    assert!(p.stdout.ends_with(raw.as_bytes()));
    let incomplete = noise(100) + "# fail 0\n";
    assert!(dir.ok(&["--issues"], &incomplete).ends_with(&incomplete));
}

#[test]
fn colored_zero_counts_and_aligned_tap_fields_do_not_explain_a_failed_command() {
    let dir = Sandbox::new();
    for footer in [
        "test result: ok. 21 passed; \x1b[32m0\x1b[0m failed; 1 ignored\n",
        "test result: ok. 21 passed; 0 \x1b[32mfai\x1b[0mled; 1 ignored\n",
        "Tests run: 6, Failures: \x1b[32m0\x1b[0m, Errors: 0\n",
        "# tests  7\n# pass   7\n# fail  0\n",
        "# tests\t7\n# pass\t7\n# fail\t\x1b[32m0\x1b[0m\n",
    ] {
        let raw = format!("{}missing artifact\n{}{footer}", noise(10), noise(10));
        let p = dir.call(
            "test",
            &[
                "run",
                "--issues",
                "-C",
                "0",
                "--",
                "/bin/sh",
                "-c",
                "cat; exit 72",
            ],
            raw.as_bytes(),
        );
        assert_eq!(p.status.code(), Some(72));
        assert_eq!(
            String::from_utf8(p.stdout).unwrap(),
            format!("[exit 72 · exactfold get {}]\n{raw}", digest(&raw))
        );
        let selected = dir.ok(&["--issues", "-C", "0"], &raw);
        assert!(
            selected.starts_with("[summary ") && selected.ends_with(footer),
            "{selected:?}"
        );
        assert_eq!(dir.ok(&["get", &digest(&raw)], ""), raw);
    }
}

#[test]
fn rustc_secondary_locations_and_replacements_survive_zero_context() {
    let dir = Sandbox::new();
    for number in ["34", "LL"] {
        let raw = format!(
            "{}error[E0382]: value was moved\r\n  --> src/convert.rs:18:4\r\n{}   = \x1b[34mhelp:\x1b[0m the value lacks Copy\r\nnote: required by this bound\r\n  --> src/types.rs:4:5\r\n{}help: clone the value here\r\n   |\r\n{number} | emit(value.clone());\r\n   |           ++++++++\r\n{}finished",
            noise(45),
            noise(9),
            noise(14),
            noise(38)
        );
        let id = digest(&raw);
        let selected = dir.ok(&["--issues", "-C", "0"], &raw);
        assert!(selected.starts_with("[issues "));
        for fragment in [
            "error[E0382]: value was moved\r\n  --> src/convert.rs:18:4\r\n",
            "   = \x1b[34mhelp:\x1b[0m the value lacks Copy\r\n",
            "note: required by this bound\r\n  --> src/types.rs:4:5\r\n",
            "help: clone the value here\r\n",
            " | emit(value.clone());\r\n   |           ++++++++\r\n",
        ] {
            assert!(selected.contains(fragment), "{selected}");
        }
        assert!(!selected.contains("worker "));
        assert_eq!(dir.ok(&["get", &id], ""), raw);
        let again = dir.ok(&["get", &id, "--issues", "-C", "0"], "");
        assert_eq!(
            again.split_once('\n').unwrap().1,
            selected.split_once('\n').unwrap().1
        );
    }
}

#[test]
fn unrelated_help_and_arrows_do_not_turn_a_failure_into_an_excerpt() {
    let dir = Sandbox::new();
    let raw = format!(
        "{}help: choose a format\n  --> page 6\n{}unknown result\n{}",
        noise(32),
        noise(28),
        noise(30)
    );
    let p = dir.call(
        "test",
        &["run", "--issues", "--", "/bin/sh", "-c", "cat; exit 42"],
        raw.as_bytes(),
    );
    assert_eq!(p.status.code(), Some(42));
    assert_eq!(
        String::from_utf8(p.stdout).unwrap(),
        format!("[exit 42 · exactfold get {}]\n{raw}", digest(&raw))
    );
}

#[test]
fn rustc_location_after_an_attribute_note_is_not_lost() {
    let dir = Sandbox::new();
    let raw = format!(
        "{}error: incorrect field type\n\n   = note: use a collection\n\n  --> src/args.rs:42:13\n  |\n42 | field: u8,\n{}done",
        noise(12),
        noise(16)
    );
    let out = dir.ok(&["--issues", "-C", "0"], &raw);
    for marker in [
        "incorrect field type",
        "= note: use a collection",
        "--> src/args.rs:42:13",
        "42 | field: u8,",
    ] {
        assert!(out.contains(marker), "{out}");
    }
    let unrelated = "error: unable to format\nanother stage\n --> output directory\nhelp: setup\n";
    let view = dir.ok(
        &["--issues", "-C", "0"],
        &format!("{unrelated}{}done", noise(30)),
    );
    assert!(view.contains("error: unable to format"));
    assert!(
        !view.contains("output directory") && !view.contains("help: setup"),
        "{view}"
    );
}

#[test]
fn crate_level_advice_can_have_a_gutter_without_a_file_location() {
    let dir = Sandbox::new();
    let raw = format!(
        "{}error: unsupported feature name\n  |\n  = help: choose a positive feature name\n  = help: update the workspace manifest\n{}done",
        noise(25),
        noise(40)
    );
    let out = dir.ok(&["--issues", "-C", "0"], &raw);
    for marker in [
        "unsupported feature name",
        "choose a positive feature name",
        "update the workspace manifest",
    ] {
        assert!(out.contains(marker), "{out}");
    }
    assert!(!out.contains("worker "));
}

#[test]
fn build_failure_summary_precedes_optional_crate_suggestions() {
    let dir = Sandbox::new();
    let mut raw = (0..10)
        .map(|k| format!("error: unsupported feature name in package {k}\n |\n = help: choose a different alias for option {k} in the manifest\n\n"))
        .collect::<String>();
    raw.push_str("error: could not compile the workspace due to 10 previous errors\n");
    let out = dir.ok(&["--issues", "-b", "200"], &raw);
    assert!(count(&out) <= 200);
    assert_eq!(out.matches("error: unsupported feature name").count(), 10);
    assert!(
        out.contains("error: could not compile the workspace due to 10 previous errors"),
        "{out}"
    );
}

fn complete_rows(view: &str, source: &str) -> std::collections::BTreeSet<usize> {
    let original = exactfold::lines(source);
    let mut found = std::collections::BTreeSet::new();
    let (header, body) = view.split_once('\n').unwrap();
    if header.starts_with("[preview ") {
        for line in body.lines() {
            let (n, value) = line.split_once('|').unwrap();
            let index = n.parse::<usize>().unwrap() - 1;
            if original[index].trim_end_matches(['\r', '\n']) == value {
                assert!(found.insert(index));
            }
        }
        return found;
    }
    assert!(header.starts_with("[issues ") || header.contains(" · issues "));
    let mut direct = std::collections::BTreeSet::new();
    let mut chunks = body.split_inclusive('\n');
    let mut last = 0;
    while let Some(label) = chunks.next() {
        if let Some((a, b)) = label
            .trim_end()
            .strip_prefix('L')
            .and_then(|r| r.split_once("=L"))
        {
            assert!(header.contains("Lx=Ly identical lines"));
            let at = a.parse::<usize>().unwrap();
            let src = b.parse::<usize>().unwrap();
            assert!(at > last && at <= original.len() && direct.contains(&src));
            assert_eq!(original[at - 1], original[src - 1]);
            assert!(found.insert(at - 1));
            last = at;
            continue;
        }
        if let Some((number, value)) = label.split_once('|') {
            let at = number.parse::<usize>().unwrap();
            assert!(at > last && at <= original.len());
            assert_eq!(original[at - 1], value);
            direct.insert(at);
            assert!(found.insert(at - 1));
            last = at;
            continue;
        }
        let span = label
            .strip_prefix("[L")
            .unwrap()
            .strip_suffix("]\n")
            .unwrap();
        let (a, b) = exactfold::ranges::interval(span).unwrap();
        assert!(a > last && b <= original.len());
        last = b;
        for (i, &expected) in original.iter().enumerate().take(b).skip(a - 1) {
            assert_eq!(chunks.next(), Some(expected));
            assert!(found.insert(i));
        }
    }
    found
}

fn diagnostic_stream() -> String {
    let mut raw = String::new();
    for i in 0..31 {
        raw.push_str(&format!("building crate #{i}\r\n"));
        raw.push_str("error: mismatch in trait implementation\r\n");
        raw.push_str(&format!("  --> src/модуль.rs:{}:7\r\n", i + 10));
        raw.push_str(&format!("expected: payload №{i}\r\n"));
        if i % 6 == 0 {
            raw.push_str(&format!(
                "error: \x1b[34m{}\x1b[m sentinel{i}\r\n",
                "very long diagnostic 含义 ".repeat(120)
            ));
        }
        raw.push_str("4|looks like a view label\r\n[L4:19]\r\n");
        raw.push_str(&noise(6));
    }
    raw.push_str("critical: final marker 97");
    raw
}

#[test]
fn supplements_only_omit_full_rows_from_every_status_variant() {
    let source = diagnostic_stream();
    let id = digest(&source);
    let required = source
        .lines()
        .enumerate()
        .filter(|(_, r)| {
            r.starts_with("error:")
                || r.starts_with("critical:")
                || r.starts_with("  -->")
                || r.starts_with("expected:")
        })
        .map(|(i, _)| i)
        .collect::<std::collections::BTreeSet<_>>();
    for context in [0, 1, 2, 3, 200] {
        for cap in [80, 121, 240, 400, 800, 2048] {
            let (mode, supplement) =
                issues::after_preview(&source, &id, cap, context, None).unwrap();
            assert_eq!(mode, "issues/remainder");
            let second = complete_rows(&supplement, &source);
            assert!(!second.is_empty());
            let mut first_sets = Vec::new();
            for label in [
                None,
                Some("exit 1"),
                Some("exit 42"),
                Some("exit 255"),
                Some("signal 9"),
                Some("signal 15"),
            ] {
                let (mode, v) =
                    issues::render(&source, &id, context, Some(cap), label.is_some(), label)
                        .unwrap();
                assert_eq!(mode, "issues/preview");
                let first = complete_rows(&v, &source);
                let union = first.union(&second).copied().collect();
                assert!(
                    required.is_subset(&union),
                    "cap {cap}, context {context}, label {label:?}"
                );
                first_sets.push(first);
            }
            let common = first_sets
                .into_iter()
                .reduce(|a, b| a.intersection(&b).copied().collect())
                .unwrap();
            assert!(second.is_disjoint(&common));
            for follow in [80, 250] {
                let (_, view) =
                    issues::after_preview(&source, &id, cap, context, Some(follow)).unwrap();
                assert!(count(&view) <= follow);
                assert!(complete_rows(&view, &source).is_subset(&second));
                assert!(view.contains(&id));
            }
        }
    }
}

#[test]
fn confirmed_followup_is_repeatable_and_keeps_the_snapshot_exact() {
    let dir = Sandbox::new();
    let raw = diagnostic_stream();
    let id = digest(&raw);
    dir.ok(&["save"], &raw);
    dir.bad(&["get", &id, "--issues", "--after-preview", "400"], b"");
    let first = dir.ok(&["--issues", "-b", "400"], &raw);
    assert!(first.starts_with("[preview "));
    let args = ["get", &id, "--issues", "--after-preview", "400"];
    let left = dir.ok(&args, "");
    let stream = complete_rows(&left, &raw);
    assert!(!stream.is_empty());
    assert!(stream.len() < raw.lines().count());
    assert!(left.contains("sentinel30"));
    dir.ok(&["--issues", "-b", "80"], &raw);
    assert_eq!(dir.ok(&args, ""), left);
    let bounded = dir.ok(
        &[
            "get",
            &id,
            "--issues",
            "--after-preview",
            "400",
            "-b",
            "125",
        ],
        "",
    );
    assert!(bounded.starts_with("[preview "));
    assert!(count(&bounded) <= 125);
    assert_eq!(dir.ok(&["get", &id], ""), raw);
    for args in [
        &["get", &id, "--after-preview", "400"][..],
        &["get", &id, "--issues", "--after-preview", "79"],
        &["get", &id, "--issues", "--after-preview", "399"],
        &["get", &id, "--issues", "--after-preview", "400", "-C", "0"],
        &["get", "last", "--issues", "--after-preview", "400"],
        &["get", &id, "1:2", "--issues", "--after-preview", "400"],
        &["--issues", "--after-preview", "400"],
        &["--count", "--issues", "--after-preview", "400"],
    ] {
        dir.bad(args, raw.as_bytes());
    }
}

#[test]
fn missing_issue_evidence_is_not_a_success_report() {
    let source = "all tasks completed\n0 failed tests\n# fail 0\n";
    assert!(issues::after_preview(source, &digest(source), 80, 2, None).is_err());
    let tmp = Sandbox::new();
    let raw = "finished one unrecognized task\n".repeat(180);
    let id = digest(&raw);
    let first = tmp.ok(&["--issues", "-b", "80"], &raw);
    assert!(first.starts_with("[preview "));
    let refused = tmp.call(
        "test",
        &["get", &id, "--issues", "--after-preview", "80"],
        b"",
    );
    assert_eq!(refused.status.code(), Some(2));
    assert!(refused.stdout.is_empty());
    assert!(
        String::from_utf8(refused.stderr)
            .unwrap()
            .trim_end()
            .ends_with(&format!("exactfold get {id}"))
    );
    assert_eq!(tmp.ok(&["get", &id], ""), raw);
}

#[test]
fn one_hint_can_offer_several_marked_alternatives_at_the_same_position() {
    for number in ["17", "LL"] {
        let header = "error[E0001]: wrong parameter type\n --> src/lib.rs:17:7\n  |\nhelp: consider another argument\n  |\n";
        let choices = format!(
            "{number} |   call(&item)\n   |        +\n{number} |   call(&mut item)\n   |        +++++\n{number} |   call(&**item)\n   |        +++\n"
        );
        for unrelated in [
            format!("{number} | unmarked code\n  | not a patch\n"),
            "18 | another statement\n  | +++++\n".to_string(),
            format!("new build\n{number} | other process\n  | ++\n"),
        ] {
            let text = format!("{header}{choices}{unrelated}{}done", noise(100));
            let (mode, out) = issues::render(&text, &digest(&text), 0, None, true, None).unwrap();
            assert_eq!(mode, "issues");
            assert!(out.contains(&choices));
            for fragment in ["unmarked code", "another statement", "other process"] {
                assert!(!out.contains(fragment), "{fragment}");
            }
        }
    }
}

#[test]
fn failed_recipes_keep_their_own_output_even_when_context_is_zero() {
    let source = noise(120)
        + "Missing manifest NR-87\nmake: *** [Makefile:5: check] Error 1\n"
        + &noise(121)
        + "файл WT-93 пуст\n\x1b[31mgmake[2]: *** [subdir.mk:138: deploy] Error 2\x1b[0m\n"
        + "unrelated success\nmake: *** [old] Error 0\n"
        + "unrelated hint\nmakeshift: *** [fake] Error 3\n"
        + "unrelated blank\n\nmake[1]: *** [outer] Error 1\n";
    let id = digest(&source);
    let (_, summary) = issues::render(&source, &id, 0, None, true, Some("exit 2")).unwrap();
    for target in ["NR-87", "WT-93", "Makefile:5", "subdir.mk:138", "[outer]"] {
        assert!(summary.contains(target), "{summary}");
    }
    assert!(!summary.contains("unrelated"), "{summary}");
    let (mode, first) = issues::render(&source, &id, 2, Some(80), true, Some("exit 2")).unwrap();
    assert_eq!(mode, "issues/preview");
    let (_, rest) = issues::after_preview(&source, &id, 80, 2, None).unwrap();
    for target in ["NR-87", "WT-93", "Makefile:5", "subdir.mk:138", "[outer]"] {
        assert!(
            first.contains(target) || rest.contains(target),
            "{first}\n{rest}"
        );
    }
}

#[test]
fn short_blocks_keep_raw_bytes_and_cannot_forge_labels() {
    let source = noise(125)
        + "ERROR bad ‘selector’ at 18\r\nactual: L27=L2\r\n"
        + &noise(111)
        + "ERROR 42|text\r\nactual: [L2:5]\r\nexpected: L18=L15\r\n"
        + &noise(99)
        + "ERROR missing terminator";
    let id = digest(&source);
    let (mode, first) = issues::render(&source, &id, 0, Some(250), true, Some("exit 7")).unwrap();
    assert_eq!(mode, "issues");
    assert!(first.contains("126|ERROR bad ‘selector’ at 18\r\n127|actual: L27=L2\r\n"));
    assert!(first.contains("[L239:241]\nERROR 42|text\r\n"));
    assert!(first.ends_with("341|ERROR missing terminator"));
    assert_eq!(complete_rows(&first, &source).len(), 6);
}

#[test]
fn cited_alerts_fit_without_a_partial_view_or_chained_references() {
    let message = "error: module network types cannot be loaded with the specified network flags because the following feature is missing: subscriptions-19\n";
    let mut source = message.repeat(36);
    source.push_str(&message.replace("19\n", "18\n"));
    source.push_str(&message.replace("19\n", "19\r\n"));
    source.push_str(&message.replace("module", "\x1b[31mmodule\x1b[0m"));
    source.push_str(message.trim_end_matches('\n'));
    let id = digest(&source);
    let (mode, view) = issues::render(&source, &id, 2, Some(400), true, Some("exit 31")).unwrap();
    assert_eq!(mode, "issues");
    assert!(count(&view) <= 400 && view.contains("Lx=Ly identical lines"));
    assert!(view.contains("\nL33=L1\n34|error:"));
    assert!(view.contains("\nL35=L34\nL36=L34\n37|error:"));
    for at in 37..=40 {
        assert!(view.contains(&format!("\n{at}|error:")));
    }
    assert_eq!(complete_rows(&view, &source).len(), source.lines().count());
    let (_, literal) = issues::render(&source, &id, 2, None, true, Some("exit 31")).unwrap();
    assert!(literal.ends_with(&source));
}

#[test]
fn a_new_anchor_is_required_after_a_large_gap_even_with_few_rows() {
    let line = "error: prerequisite phase refused to proceed in the currently selected configuration. Retry with a clean build directory.\n";
    let gap = format!("error: {}\n", "wide".repeat(1100));
    let source = line.to_owned() + &gap + &line.repeat(60);
    let id = digest(&source);
    let (_, view) = issues::render(&source, &id, 0, Some(1600), true, Some("exit 2")).unwrap();
    assert!(
        view.contains("Lx=Ly identical lines"),
        "{}",
        view.lines().next().unwrap()
    );
    assert!(view.contains("\n3|error: prerequisite"));
    assert!(view.contains("\nL4=L3\n"));
    assert_eq!(complete_rows(&view, &source).len(), 62);
}

#[test]
fn a_supplement_never_uses_an_anchor_from_the_first_view() {
    let message = "error: metadata record is inconsistent with the primary data. Expected 100 items and received 99.\n";
    let source = message.repeat(76);
    let id = digest(&source);
    let (mode, initial) = issues::render(&source, &id, 2, Some(150), true, Some("exit 9")).unwrap();
    assert_eq!(mode, "issues/preview");
    let (mode, more) = issues::after_preview(&source, &id, 150, 2, None).unwrap();
    assert_eq!(mode, "issues/remainder");
    assert!(more.contains("Lx=Ly identical lines"));
    let initial = complete_rows(&initial, &source);
    let extra = complete_rows(&more, &source);
    assert!(!initial.is_empty());
    assert_eq!(initial.union(&extra).count(), source.lines().count());
}

#[test]
fn rustc_explanation_requires_a_structural_source_span() {
    let dir = Sandbox::new();
    for middle in [
        "See the documentation for this option",
        "    use the latest version",
    ] {
        let source = noise(32)
            + "error: macro requires an option\n"
            + middle
            + "\n   --> src/config file.rs:23:4\n    |\n 23 | emit!();\n    | ^\n"
            + &noise(24);
        let view = dir.ok(&["--issues", "-C", "0"], &source);
        assert!(view.contains(middle) && view.contains("src/config file.rs:23:4"));
        assert!(view.contains("23 | emit!();"));
    }
    for next in [
        " --> page 6\n   |\n23 | other\n",
        " --> src/manual.rs:23:4\nnext phase\n",
        " --> src/manual.rs:23:4\n   |\ncomments\n",
    ] {
        let source = noise(24) + "error: package missing\nunrelated stage\n" + next + &noise(12);
        let view = dir.ok(&["--issues", "-C", "0"], &source);
        assert!(
            !view.contains("unrelated stage") && !view.contains("-->"),
            "{view}"
        );
    }
}

#[test]
fn a_warning_only_preview_can_be_completed_unless_the_command_failed() {
    let dir = Sandbox::new();
    let raw = (0..32)
        .map(|i| format!("warning: deprecated value {i}\n"))
        .collect::<String>();
    let id = digest(&raw);
    fs::write(dir.0.join("log"), &raw).unwrap();
    let get = ["get", &id, "--issues", "--after-preview", "80", "-C", "0"];
    let show = [
        "run", "--issues", "-b", "80", "-C", "0", "--", "/bin/sh", "-c",
    ];
    let first = dir.ok(&[&show[..], &["cat log"]].concat(), "");
    assert!(first.starts_with("[preview "));
    let rest = dir.ok(&get, "");
    let seen = complete_rows(&first, &raw);
    let extra = complete_rows(&rest, &raw);
    assert_eq!(seen.union(&extra).count(), raw.lines().count());
    assert!(seen.is_disjoint(&extra));
    let failure = dir.call("test", &[&show[..], &["cat log; exit 72"]].concat(), b"");
    assert_eq!(failure.status.code(), Some(72));
    let out = String::from_utf8(failure.stdout).unwrap();
    assert!(out.starts_with("[preview ") && out.contains("exit 72"));
    dir.bad(&get, b"");
    assert_eq!(dir.ok(&["get", &id], ""), raw);
}

#[test]
fn a_failed_process_preview_is_bound_to_mode_id_cap_and_context() {
    let dir = Sandbox::new();
    let raw = diagnostic_stream();
    let id = digest(&raw);
    fs::write(dir.0.join("log"), &raw).unwrap();
    dir.ok(&["--baseline", "sample"], &raw);
    let out = dir.call(
        "test",
        &[
            "run",
            "--issues",
            "-b",
            "240",
            "-C",
            "0",
            "--",
            "/bin/sh",
            "-c",
            "cat log; exit 113",
        ],
        b"",
    );
    assert_eq!(out.status.code(), Some(113));
    let preview = String::from_utf8(out.stdout).unwrap();
    assert!(preview.starts_with("[preview ") && preview.contains("exit 113"));
    let rest = dir.ok(
        &["get", &id, "--issues", "--after-preview", "240", "-C", "0"],
        "",
    );
    let seen = complete_rows(&preview, &raw);
    let extra = complete_rows(&rest, &raw);
    assert!(!extra.is_empty() && seen.is_disjoint(&extra));
    for args in [
        &[
            "get",
            "last",
            "--issues",
            "--after-preview",
            "240",
            "-C",
            "0",
        ][..],
        &[
            "get",
            "@sample",
            "--issues",
            "--after-preview",
            "240",
            "-C",
            "0",
        ],
        &["get", &id, "--issues", "--after-preview", "241", "-C", "0"],
        &["get", &id, "--issues", "--after-preview", "240"],
        &["get", &id, "--after-preview", "240", "-C", "0"],
    ] {
        dir.bad(args, b"");
    }
}

#[test]
fn compiler_preview_keeps_the_replacement_and_recovers_the_example() {
    let dir = Sandbox::new();
    let raw = concat!(
        "error[E0308]: mismatched types\n",
        "  --> src/queue.rs:37:13\n",
        "   |\n",
        "37 |     enqueue(service.cache(queue.value(), pending.job().item(), stack.pop()).length());\n",
        "   |             ^^^^^^^^^^^^^^\n",
        "   |\n",
        "help: borrow the value here\n",
        "   |\n",
        "37 |     enqueue(&value);\n",
        "   |             +\n",
        "   |\n",
        "   = note: the argument must be a reference\n",
    ).to_owned() + &"progress\n".repeat(45) + "finished\n";
    let p = dir.call(
        "test",
        &[
            "run",
            "--issues",
            "-C",
            "0",
            "-b",
            "84",
            "--",
            "/bin/sh",
            "-c",
            "cat; exit 17",
        ],
        raw.as_bytes(),
    );
    assert_eq!(p.status.code(), Some(17));
    let out = String::from_utf8(p.stdout).unwrap();
    assert!(out.starts_with("[preview ") && count(&out) <= 84);
    let first = complete_rows(&out, &raw);
    for i in [0, 1, 6, 8, 9] {
        assert!(first.contains(&i), "{out}");
    }
    assert!(!first.contains(&3));
    let id = digest(&raw);
    let next = dir.ok(
        &["get", &id, "--issues", "-C", "0", "--after-preview", "84"],
        "",
    );
    let rest = complete_rows(&next, &raw);
    assert!(rest.contains(&3));
    assert!(rest.is_disjoint(&first));
    assert_eq!(dir.ok(&["get", &id], ""), raw);
}

#[test]
fn a_status_line_cannot_displace_the_highlighted_type_and_value() {
    let raw = concat!(
        "error[E0308]: mismatched types\n",
        "  --> channels.rs:50:24\n",
        "   |\n",
        "50 |     let channel: u32 = \"experimental\";\n",
        "   |                  ---   ^^^^^^^^^^^^^^ expected `u32`, found `&str`\n",
        "   |                  |\n",
        "   |                  expected due to this\n\n",
        "error: aborting due to 1 previous error\n\n",
        "For more information about this error, try `rustc --explain E0308`.\n",
    );
    let (_, view) = issues::render(raw, &digest(raw), 0, Some(80), true, Some("exit 17")).unwrap();
    assert!(
        view.contains("let channel: u32 = \"experimental\";"),
        "{view}"
    );
    assert!(count(&view) <= 80);
}
