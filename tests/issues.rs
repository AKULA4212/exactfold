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
