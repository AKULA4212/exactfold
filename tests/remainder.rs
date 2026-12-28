//! Read a plain preview and its complement using just the public CLI.
#[allow(dead_code)]
mod support;
use exactfold::{count, storage::digest};
use support::Sandbox;

fn numbered(line: &str) -> (usize, &str) {
    let (label, value) = line.split_once('|').unwrap();
    (label.parse::<usize>().unwrap() - 1, value)
}

// Range lengths, never the appearance of a payload line, terminate a block.
// A clipped line may be replaced in full or continued at a trailing ellipsis.
fn stitch(first: &str, rest: &str, source: &str) {
    let expected = source.split_inclusive('\n').collect::<Vec<_>>();
    let mut result = vec![None::<String>; expected.len()];
    let mut seen = vec![false; expected.len()];
    let mut preview = first.split_inclusive('\n');
    assert!(preview.next().unwrap().starts_with("[preview "));
    for line in preview {
        let (i, value) = numbered(line);
        assert!(result[i].replace(value.to_owned()).is_none());
    }
    let mut input = rest.split_inclusive('\n');
    let header = input.next().unwrap();
    if header == "[full]\n" {
        assert_eq!(input.collect::<String>(), source);
        return;
    }
    assert!(header.starts_with("[rest "));
    let mut place = |i: usize, payload: &str, joined: bool| {
        let value = if joined {
            assert!(header.contains("N+|"));
            let head = result[i].take().unwrap();
            format!("{}{payload}", head.strip_suffix("…\n").unwrap())
        } else {
            payload.to_owned()
        };
        assert_eq!(expected[i], value);
        assert!(!seen[i]);
        seen[i] = true;
        result[i] = Some(value);
    };
    while let Some(line) = input.next() {
        if let Some(span) = line.strip_prefix("[L") {
            let (a, b) = span.strip_suffix("]\n").unwrap().split_once(':').unwrap();
            for i in a.parse::<usize>().unwrap() - 1..b.parse::<usize>().unwrap() {
                place(i, input.next().unwrap(), false);
            }
        } else {
            let (label, value) = line.split_once('|').unwrap();
            let i = label.trim_end_matches('+').parse::<usize>().unwrap() - 1;
            place(i, value, label.ends_with('+'));
        }
    }
    if header.contains("retained rows use CRLF") {
        for (i, sent) in seen.iter().enumerate() {
            if !sent {
                let v = result[i].take().unwrap();
                result[i] = Some(format!("{}\r\n", v.strip_suffix('\n').unwrap()));
            }
        }
    }
    let n = seen.into_iter().filter(|&x| x).count();
    assert!(header.starts_with(&format!("[rest {n}/{}", expected.len())));
    assert_eq!(
        result.into_iter().map(Option::unwrap).collect::<String>(),
        source
    );
}

fn varied() -> String {
    (0..100)
        .map(|i| format!("{}  {}  {:08X}  λ{}\n", i, i * 43, i * 3127, i * i))
        .collect()
}

#[test]
fn same_display_and_settings_required_even_after_other_reads() {
    let tmp = Sandbox::new();
    let raw = varied();
    let id = digest(&raw);
    let args = ["get", &id, "--after-preview", "400"];
    tmp.ok(&["save"], &raw);
    tmp.bad(&args, b"");
    let first = tmp.ok(&["-b", "400"], &raw);
    let rest = tmp.ok(&args, "");
    stitch(&first, &rest, &raw);
    assert!(count(&rest) + 100 < count(&raw));
    let second = tmp.ok(&["get", &id, "-b", "180", "-C", "0"], "");
    tmp.bad(&["get", &id, "--after-preview", "180"], b"");
    let rest2 = tmp.ok(&["get", &id, "--after-preview", "180", "-C", "0"], "");
    stitch(&second, &rest2, &raw);
    assert_eq!(tmp.ok(&args, ""), rest);
    let bounded = tmp.ok(&["get", &id, "--after-preview", "400", "-b", "130"], "");
    assert!(bounded.starts_with("[preview ") && count(&bounded) <= 130);
    assert_eq!(tmp.ok(&args, ""), rest);
    assert_eq!(tmp.ok(&["get", &id], ""), raw);
    for cmd in [
        &["get", "last", "--after-preview", "400"][..],
        &["get", &id, "--after-preview", "399"],
        &["get", &id, "--after-preview", "400", "-C", "3"],
        &["get", &id, "--after-preview", "400", "--at", "3"],
        &["get", &id, "--after-preview", "400", "-q", "λ"],
        &["get", &id, "--after-preview", "400", "-L", "1"],
        &["get", &id, "1:2", "--after-preview", "400"],
        &["get", &id, "--chars", "2:7", "--after-preview", "400"],
        &["get", &id, "--after-preview", "79"],
        &["--after-preview", "400"],
    ] {
        tmp.bad(cmd, b"");
    }
}

#[test]
fn fragments_fake_markers_and_normalized_endings_are_never_lost() {
    let tmp = Sandbox::new();
    let mut raw = format!("error: {}\n", "☃漢β".repeat(1550));
    for (i, s) in varied().lines().enumerate() {
        raw += s;
        raw += if i % 3 == 0 { "\r\n" } else { "\n" };
        if i % 7 == 0 {
            raw += "[L1:700]\n777|payload\n\n";
        }
    }
    raw += "[after -b 80 -C 2 · 0/0 lines]";
    let id = digest(&raw);
    tmp.ok(&["save"], &raw);
    for n in ["80", "81", "127", "213", "400", "801"] {
        let first = tmp.ok(&["get", &id, "-b", n], "");
        let rest = tmp.ok(&["get", &id, "--after-preview", n], "");
        stitch(&first, &rest, &raw);
        assert!(rest.contains("error: ☃漢β"));
        assert!(rest.ends_with("0/0 lines]"));
    }
}

#[test]
fn receipts_are_bounded_isolated_and_deleted_with_the_snapshot() {
    let tmp = Sandbox::new();
    let raw = varied();
    let id = digest(&raw);
    let args = ["get", &id, "--after-preview", "400"];
    tmp.ok(&["save"], &raw);
    for n in 390..=400 {
        tmp.ok(&["get", &id, "-b", &n.to_string()], "");
    }
    tmp.bad(&["get", &id, "--after-preview", "390"], b"");
    tmp.ok(&args, "");
    let sql = tmp.sql();
    let count = || {
        sql.query_row(
            "SELECT count(*) FROM previews WHERE length(proof)=32",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(count(), 8);
    assert!(
        tmp.call("other", &["save"], raw.as_bytes())
            .status
            .success()
    );
    let refused = tmp.call("other", &args, b"");
    assert!(refused.stdout.is_empty() && !refused.status.success());
    sql.execute("UPDATE previews SET proof=randomblob(32)", [])
        .unwrap();
    tmp.bad(&args, b"");
    tmp.ok(&["get", &id, "-b", "400"], "");
    sql.execute("UPDATE cache SET ts=0", []).unwrap();
    tmp.bad(&args, b"");
    assert_eq!(count(), 0);
    tmp.ok(&["-b", "400"], &raw);
    assert_eq!(count(), 1);
    tmp.ok(&["purge"], "");
    assert_eq!(count(), 0);
}

#[test]
fn a_selector_or_structured_preview_is_not_a_plain_preview() {
    let tmp = Sandbox::new();
    let data: Vec<_> = (0..180)
        .map(|n| serde_json::json!({"weight":n,"note":"雪"}))
        .collect();
    let raw = serde_json::to_string(&data).unwrap();
    let id = digest(&raw);
    tmp.ok(&["save"], &raw);
    assert!(tmp.ok(&["get", &id, "-b", "120"], "").contains("--pointer"));
    tmp.bad(&["get", &id, "--after-preview", "120"], b"");
    let s = varied();
    tmp.ok(&["-q", "λ", "-b", "120"], &s);
    tmp.bad(&["get", &digest(&s), "--after-preview", "120"], b"");
}

#[test]
fn a_long_unicode_prefix_is_continued_only_at_the_verified_cut() {
    let dir = Sandbox::new();
    let line = (0..640)
        .map(|i| format!("v{i}={}…☎日/", i * 7))
        .collect::<String>();
    for tail in ["", "\n", "\r\n", "\n\n12+|payload\n[L3:99]\n"] {
        let s = format!("{line}{tail}");
        let id = digest(&s);
        dir.ok(&["save"], &s);
        let full = dir.ok(&["get", &id, "-b", "400"], "");
        let rest = dir.ok(&["get", &id, "--after-preview", "400"], "");
        assert!(rest.contains("\n1+|"));
        assert!(count(&rest) + 220 < count(&s));
        stitch(&full, &rest, &s);
        let next = dir.ok(&["get", &id, "--after-preview", "400", "-b", "200"], "");
        assert!(next.starts_with("[preview ") && next.contains("\n1+|"));
        assert!(count(&next) <= 200);
        let a = full
            .lines()
            .nth(1)
            .unwrap()
            .strip_prefix("1|")
            .unwrap()
            .strip_suffix('…')
            .unwrap();
        let b = next
            .lines()
            .nth(1)
            .unwrap()
            .strip_prefix("1+|")
            .unwrap()
            .strip_suffix('…')
            .unwrap();
        assert!(line.starts_with(&format!("{a}{b}")));
    }
}

#[test]
fn uniform_crlf_is_marked_and_mixed_endings_stay_literal() {
    let dir = Sandbox::new();
    let crlf = varied().replace('\n', "\r\n");
    for s in [&crlf, &crlf.replacen("\r\n", "\n", 1)] {
        let id = digest(s);
        let first = dir.ok(&["-b", "400"], s);
        let rest = dir.ok(&["get", &id, "--after-preview", "400"], "");
        assert_eq!(rest.contains("retained rows use CRLF"), *s == crlf);
        stitch(&first, &rest, s);
    }
}

#[test]
fn successful_and_failing_previews_can_only_share_matching_fragments() {
    let dir = Sandbox::new();
    let raw = varied();
    let id = digest(&raw);
    std::fs::write(dir.0.join("log"), &raw).unwrap();
    let first = dir.ok(&["-b", "180", "-C", "0"], &raw);
    let get = ["get", &id, "--after-preview", "180", "-C", "0"];
    stitch(&first, &dir.ok(&get, ""), &raw);
    for (script, code, label) in [
        ("cat log; exit 127", 127, "exit 127"),
        ("cat log; kill -TERM $$", 143, "signal 15"),
    ] {
        let out = dir.call(
            "test",
            &["run", "-b", "180", "-C", "0", "--", "/bin/sh", "-c", script],
            b"",
        );
        assert_eq!(out.status.code(), Some(code));
        let other = String::from_utf8(out.stdout).unwrap();
        assert!(other.lines().next().unwrap().contains(label));
        let rest = dir.ok(&get, "");
        stitch(&first, &rest, &raw);
        stitch(&other, &rest, &raw);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn failed_writes_cannot_mark_any_preview_or_raw_line_as_delivered() {
    use std::{
        fs,
        process::{Command, Stdio},
    };
    let dir = Sandbox::new();
    let fail = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_exactfold"))
            .env_clear()
            .env("CODEX_THREAD_ID", "test")
            .env("XDG_RUNTIME_DIR", &dir.0)
            .current_dir(&dir.0)
            .args(args)
            .stdin(Stdio::null())
            .stdout(
                fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/full")
                    .unwrap(),
            )
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(!out.stderr.is_empty());
    };
    dir.ok(&["save"], "no final newline");
    fail(&["get", "last"]);
    let raw = varied();
    fs::write(dir.0.join("log"), &raw).unwrap();
    fail(&["log"]);
    let recent = || {
        dir.sql()
            .query_row("SELECT count(*) FROM recent", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(recent(), 0);
    assert_eq!(dir.ok(&["log"], ""), raw);
    assert_eq!(recent(), 1);
    let alerts = (0..100)
        .map(|i| format!("error: invalid input at {i}\n"))
        .collect::<String>();
    let id = digest(&alerts);
    dir.ok(&["save"], &alerts);
    for flags in [&[][..], &["--issues"]] {
        let show = [&["get", &id, "-b", "80"][..], flags].concat();
        let get = [&["get", &id, "--after-preview", "80"][..], flags].concat();
        fail(&show);
        dir.bad(&get, b"");
        assert!(dir.ok(&show, "").starts_with("[preview "));
        let expected = dir.ok(&get, "");
        fail(&show);
        assert_eq!(dir.ok(&get, ""), expected);
    }
}

#[test]
fn eviction_keeps_both_header_widths_together_and_rejects_stale_pairs() {
    let source = (0..260)
        .map(|n| format!("frag{n}=雪{}", 3 * n))
        .collect::<Vec<_>>()
        .join(" ");
    let id = digest(&source);
    let read = ["get", &id, "--after-preview", "180"];
    for failed_first in [true, false] {
        let home = Sandbox::new();
        std::fs::write(home.0.join("data"), &source).unwrap();
        let show = |failed: bool| {
            if !failed {
                return home.ok(&["-b", "180", "data"], "");
            }
            let out = home.call(
                "test",
                &[
                    "run",
                    "-b",
                    "180",
                    "--",
                    "/bin/sh",
                    "-c",
                    "cat data; exit 7",
                ],
                b"",
            );
            assert_eq!(out.status.code(), Some(7));
            String::from_utf8(out.stdout).unwrap()
        };
        let first = show(failed_first);
        let second = show(!failed_first);
        assert_ne!(first.lines().nth(1), second.lines().nth(1));
        for n in 181..188 {
            home.ok(&["get", &id, "-b", &n.to_string()], "");
        }
        let rest = home.ok(&read, "");
        stitch(&first, &rest, &source);
        stitch(&second, &rest, &source);
        home.sql()
            .execute(
                "UPDATE previews SET failure=randomblob(32) WHERE failure IS NOT NULL",
                [],
            )
            .unwrap();
        home.bad(&read, b"");
        show(true);
        assert_eq!(home.ok(&read, ""), rest);
        for n in 188..196 {
            home.ok(&["get", &id, "-b", &n.to_string()], "");
        }
        home.bad(&read, b"");
        assert_eq!(home.ok(&["get", &id], ""), source);
    }
}
