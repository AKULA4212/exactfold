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
