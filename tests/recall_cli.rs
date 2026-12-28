//! Recovery after a lost receipt and bounded, paged local search.
pub mod support;
use exactfold::{count, storage::digest};
use serde_json::Value;
use std::process::Command;
use support::Sandbox;

#[test]
fn explicit_save_latest_label_and_clear() {
    let dir = Sandbox::new();
    dir.bad(&["get", "last"], b"");
    dir.bad(&["get", "@unset"], b"");
    let a = "unchanged text kept verbatim\r\n";
    let b = "one\ntwo\nthree\ntail";
    let ticket = dir.ok(&["save", "-k", "example"], a);
    assert!(ticket.contains(&digest(a)) && !ticket.contains("unchanged"));
    dir.ok(&["save"], b);
    assert_eq!(dir.ok(&["get", "last"], ""), b);
    assert_eq!(dir.ok(&["get", "@example"], ""), a);
    assert_eq!(dir.ok(&["get", "last", "2:3"], ""), "two\nthree\n");
    dir.ok(&["-k", "example"], b);
    assert_eq!(dir.ok(&["get", "@example"], ""), b);
    let list = dir.ok(&["recent", "--json"], "");
    assert!(!list.contains("example") && !list.contains("verbatim"));
    let root: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(root["total"], 2);
    assert_eq!(root["snapshots"][0]["id"], digest(b));
    assert_eq!(root["snapshots"][1]["source_tokens"], count(a));
    let before = dir.ledger();
    assert_eq!(before["totals"]["ordinary_filter_delta"], 0);
    assert_eq!(
        before["totals"]["read_tokens"],
        count(b) * 2 + count(a) + count("two\nthree\n") + count(&list)
    );
    dir.ok(&["purge"], "");
    dir.bad(&["get", "@example"], b"");
    dir.bad(&["get", "last"], b"");
    assert!(dir.ok(&["recent"], "").starts_with("No retained"));
}

#[test]
fn find_is_unicode_aware_private_and_bounded() {
    let dir = Sandbox::new();
    let data = format!(
        "first line\n{}Straße\nметка \u{1b}[31mОШИБКА\u{1b}[0m\nfinal Strasse",
        "🫐".repeat(480)
    );
    let id = digest(&data);
    dir.ok(&["save"], &data);
    let text = dir.ok(&["find", "STRASSE", "-b", "120"], "");
    assert!(
        count(&text) <= 120 && text.contains(&format!("get {id} 2:2")) && text.contains("2 lines")
    );
    assert!(text.contains("Straße"));
    let russian = dir.ok(&["find", "ошибка"], "");
    assert!(russian.contains(&format!("get {id} 3:3")) && russian.contains("ОШИБКА"));
    assert!(!russian.contains('\u{1b}'));
    assert_eq!(
        dir.ledger()["totals"]["read_tokens"],
        count(&text) + count(&russian)
    );
    let other = dir.call("other", &["find", "STRASSE"], b"");
    assert!(other.status.success());
    assert!(!String::from_utf8(other.stdout).unwrap().contains(&id));
    assert_eq!(
        dir.call("other", &["get", "last"], b"").status.code(),
        Some(2)
    );
    assert_eq!(dir.ok(&["get", "last"], ""), data);
    dir.bad(&["find", "-b", "79", "needle"], b"");
    dir.bad(&["find", ""], b"");
    dir.bad(&["recent", "--limit", "0"], b"");
    dir.bad(&["find", "str", "--offset", "256"], b"");
    dir.bad(&["save", "-k", ""], b"");
}

#[test]
fn pagination_never_skips_an_unshown_match() {
    let dir = Sandbox::new();
    let mut ids = Vec::new();
    for i in 0..21 {
        let s = if i % 3 == 0 {
            format!("{i}: other\n")
        } else {
            let text = format!("{i}: matched {} 🌿", "a long description ".repeat(20));
            ids.push(digest(&text));
            text
        };
        dir.ok(&["save"], &s);
    }
    ids.reverse();
    let mut found = Vec::new();
    let mut offset = 0;
    for _ in 0..22 {
        let page = dir.ok(
            &[
                "find",
                "matched",
                "-b",
                "80",
                "--limit",
                "5",
                "--offset",
                &offset.to_string(),
            ],
            "",
        );
        assert!(count(&page) <= 80);
        for line in page.lines().skip(1) {
            found.push(line.split_whitespace().nth(2).unwrap().to_owned());
        }
        let Some((_, tail)) = page.lines().next().unwrap().split_once("next --offset ") else {
            break;
        };
        let next = tail.trim_end_matches(']').parse::<usize>().unwrap();
        assert!(next > offset, "no progress on page {offset}");
        offset = next;
    }
    assert_eq!(found, ids);
}

#[test]
fn named_session_overrides_thread_but_never_leaks_its_name() {
    let dir = Sandbox::new();
    let call = |ns: &str, thread: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_exactfold"))
            .env_clear()
            .env("XDG_RUNTIME_DIR", &dir.0)
            .env("CODEX_THREAD_ID", thread)
            .env("EXACTFOLD_SESSION", ns)
            .current_dir(&dir.0)
            .args(args)
            .output()
            .unwrap()
    };
    std::fs::write(dir.0.join("data"), "marker").unwrap();
    assert!(
        call("my-named-session", "x", &["save", "data"])
            .status
            .success()
    );
    assert_eq!(
        call("my-named-session", "y", &["get", "last"]).stdout,
        b"marker"
    );
    assert!(!call("other", "y", &["get", "last"]).status.success());
    assert!(
        !call("", "my-named-session", &["get", "last"])
            .status
            .success()
    );
    let info = call("my-named-session", "x", &["doctor", "--json"]);
    let text = String::from_utf8(info.stdout).unwrap();
    assert!(!text.contains("my-named-session"));
    let obj: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(obj["session"], "explicit");
    assert_eq!(obj["snapshots"], 1);
    assert_eq!(obj["ok"], true);
}

#[test]
fn doctor_rolls_back_and_search_rejects_bad_snapshots() {
    let dir = Sandbox::new();
    let s = "stored text";
    dir.ok(&["save"], s);
    let before = dir.ledger();
    assert!(dir.ok(&["doctor"], "").contains("read/write verified"));
    assert_eq!(dir.ledger(), before);
    assert_eq!(dir.ok(&["get", "last"], ""), s);
    let db = dir.sql();
    let ids: i64 = db
        .query_row("SELECT count(*) FROM cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(ids, 1);
    db.execute("UPDATE cache SET raw=x'1234'", []).unwrap();
    dir.bad(&["find", "stored"], b"");
    dir.bad(&["get", "last"], b"");
    db.execute("UPDATE cache SET ts=0", []).unwrap();
    assert!(dir.ok(&["find", "stored"], "").contains("0/0 matching"));
    dir.bad(&["get", "last"], b"");
}

#[test]
fn accounting_has_no_ordinary_credit_for_selections_or_checkpoints() {
    let dir = Sandbox::new();
    let data = format!("# Main\n{}\n# End\n", "some details on a page\n".repeat(90));
    let receipt = dir.ok(&["save"], &data);
    let base = dir.ok(&["--baseline", "data"], &data);
    let saved = dir.ledger();
    assert_eq!(
        saved["totals"]["checkpoint_source"],
        2 * exactfold::count(&data)
    );
    assert_eq!(
        saved["totals"]["delta_without_checkpoint_credit"],
        -((exactfold::count(&receipt) + exactfold::count(&base)) as i64)
    );
    let _ = dir.ok(&["--lang", "md", "--outline"], &data);
    let _ = dir.ok(&["--lang", "md", "-s", "End"], &data);
    #[cfg(feature = "syntax")]
    let _ = dir.ok(
        &["--lang", "rs", "--outline"],
        "fn loader() {}\nfn validator() {}\n",
    );
    dir.ok(&["get", "last"], "");
    let ledger = dir.ledger();
    assert_eq!(ledger["totals"]["ordinary_filter_delta"], 0);
    assert!(ledger["totals"]["read_tokens"].as_i64().unwrap() > 0);
    let before = ledger["totals"]["delta"].as_i64().unwrap();
    assert_eq!(
        ledger["totals"]["delta_without_checkpoint_credit"],
        before - 2 * exactfold::count(&data) as i64
    );
}

#[test]
fn doctor_reports_capabilities_and_returns_json_on_failure() {
    let dir = Sandbox::new();
    let data: Value = serde_json::from_str(&dir.ok(&["doctor", "--json"], "")).unwrap();
    assert_eq!(data["ttl_seconds"], 7200);
    let list = data["languages"].as_array().unwrap();
    assert!(list.contains(&"python".into()) && list.contains(&"markdown".into()));
    assert_eq!(list.contains(&"rust".into()), cfg!(feature = "syntax"));
    let bad = Command::new(env!("CARGO_BIN_EXE_exactfold"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", "private-bad-runtime")
        .env("EXACTFOLD_SESSION", "sensitive-name")
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stderr.is_empty());
    let report: Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["stage"], "storage");
    let body = report.to_string();
    assert!(!body.contains("private-bad-runtime") && !body.contains("sensitive-name"));
}

#[test]
fn exact_characters_are_relative_to_the_snapshot_or_one_original_line() {
    let dir = Sandbox::new();
    let raw = "界\r\n🥁e\u{301}β\nбез перевода";
    dir.ok(&["save", "-k", "ref"], raw);
    let slice = |id: &str, range: &str| dir.ok(&["get", id, "--chars", range], "");
    assert_eq!(slice("last", "2:4"), "\r\n🥁");
    assert_eq!(slice("@ref", "1:1"), "界");
    assert_eq!(slice(&digest(raw), "6:6"), "\u{301}");
    assert_eq!(
        dir.ok(&["get", "last", "2:2", "--chars", "2:5"], ""),
        "e\u{301}β\n"
    );
    assert_eq!(dir.ok(&["get", "last", "3:3", "--chars", "12:12"], ""), "а");
    let ledger = dir.ledger()["totals"]["read_tokens"].clone();
    for invalid in [
        "0:2",
        "2:1",
        "-1:2",
        "2:",
        "2:02",
        "1:900",
        "1:999999999999999999999999",
    ] {
        dir.bad(&["get", "@ref", "--chars", invalid], b"");
    }
    for args in [
        &["get", "last", "2:2", "--chars", "1:6"][..],
        &["get", "last", "1:2", "--chars", "1:1"],
        &["get", "last", "4:4", "--chars", "1:1"],
        &["get", "last", "--chars", "1:2", "-q", "e"],
        &["get", "last", "--chars", "1:2", "--outline"],
        &["get", "last", "--chars", "1:2", "--pointer", ""],
        &["--chars", "1:1"],
    ] {
        dir.bad(args, b"");
    }
    assert_eq!(dir.ledger()["totals"]["read_tokens"], ledger);
    dir.ok(&["save"], &"🥁β ".repeat(100));
    dir.bad(&["get", "last", "--chars", "1:300", "-b", "80"], b"");
    assert_eq!(
        dir.ok(&["get", "last", "--chars", "1:3", "-b", "80"], ""),
        "🥁β "
    );
    dir.ok(&["save"], "a\x1b[34mb\x1b[m");
    for cut in ["1:4", "2:5", "4:7", "6:10"] {
        dir.bad(&["get", "last", "--chars", cut], b"");
    }
    assert_eq!(slice("last", "2:6"), "\x1b[34m");
}

#[test]
fn find_prints_runnable_bounded_windows_for_minified_text() {
    let dir = Sandbox::new();
    let line = format!("{}Straße🎶{}", "α👍".repeat(1800), "文".repeat(500));
    let data = format!("head\r\n{line}\r\ntail");
    dir.ok(&["save"], &data);
    for cap in ["80", "90", "400"] {
        let find = dir.ok(&["find", "STRASSE", "-b", cap], "");
        assert!(count(&find) <= cap.parse().unwrap());
        let words = find
            .lines()
            .nth(1)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>();
        assert_eq!(
            &words[0..6],
            &[
                "exactfold",
                "get",
                &digest(&data),
                "2:2",
                "--chars",
                "3553:3792"
            ]
        );
        let exact = dir.ok(&words[1..6], "");
        assert_eq!(exact, line.chars().skip(3552).take(240).collect::<String>());
        assert!(exact.contains("Straße🎶"));
    }
}

#[test]
fn diff_two_saved_inputs_without_moving_either_or_inflating_savings() {
    let dir = Sandbox::new();
    let before = "start\nмалый\nfinish\n";
    let after = "start\nбольшой\nfinish\n";
    let (a, b) = (digest(before), digest(after));
    dir.ok(&["save", "-k", "a"], before);
    dir.ok(&["save", "-k", "b"], after);
    let initial = dir.ledger();
    let first = dir.ok(&["get", "last", "--against", "@a"], "");
    for expected in [
        format!("get {b}"),
        format!("--- {a}"),
        "-малый\n+большой".into(),
    ] {
        assert!(first.contains(&expected), "{first}");
    }
    let reverse = dir.ok(&["get", &a, "--against", &b, "-C", "0"], "");
    assert!(reverse.contains("-большой\n+малый") && !reverse.contains("start"));
    let same = dir.ok(&["get", "@a", "--against", &a], "");
    assert!(same.contains("unchanged") && same.contains(&a));
    let ledger = dir.ledger();
    assert_eq!(ledger["totals"]["source"], initial["totals"]["source"]);
    assert_eq!(
        ledger["totals"]["read_tokens"],
        count(&first) + count(&reverse) + count(&same)
    );
    assert_eq!(ledger["modes"]["read/diff"]["calls"], 3);
    assert_eq!(ledger["totals"]["ordinary_filter_delta"], 0);
    assert_eq!(dir.ok(&["get", "last"], ""), after);
    assert_eq!(dir.ok(&["get", "@a"], ""), before);
    assert_eq!(dir.ok(&["get", "@b"], ""), after);
    let listing: Value = serde_json::from_str(&dir.ok(&["recent", "--json"], "")).unwrap();
    assert_eq!(listing["total"], 2);
    assert_eq!(listing["snapshots"][0]["id"], b);
}

#[test]
fn bounded_snapshot_diffs_require_both_whole_inputs_in_the_same_session() {
    let dir = Sandbox::new();
    let a = (0..160)
        .map(|i| format!("old test item {i}\n"))
        .collect::<String>();
    let b = (0..160)
        .map(|i| format!("new test item {i}\n"))
        .collect::<String>();
    dir.ok(&["save", "-k", "base"], &a);
    dir.ok(&["save"], &b);
    for cap in [80, 81, 123, 240, 400] {
        let v = dir.ok(
            &["get", "last", "--against", "@base", "-b", &cap.to_string()],
            "",
        );
        assert!(
            count(&v) <= cap
                && v.starts_with("[preview")
                && v.contains(&digest(&a))
                && v.contains(&digest(&b)),
            "{v}"
        );
    }
    let ledger = dir.ledger();
    for invalid in [
        &["get", "last", "--against", "@missing"][..],
        &["get", "last", "--against", "@"],
        &["get", "last", "--against", "0000000000000000"],
        &["get", "last", "--against", "@base", "-q", "txt"],
        &["get", "last", "--against", "@base", "--chars", "2:4"],
        &["get", "last", "--against", "@base", "2:4"],
        &["get", "last", "--against", "@base", "-k", "other"],
        &["stats", "--against", "last"],
    ] {
        dir.bad(invalid, b"");
    }
    assert_eq!(dir.ledger(), ledger);
    assert!(dir.call("other", &["save"], b"other text").status.success());
    let p = dir.call("other", &["get", "last", "--against", &digest(&a)], b"");
    assert!(p.stdout.is_empty() && p.status.code() == Some(2));
    assert_eq!(dir.ok(&["get", "@base"], ""), a);
    assert_eq!(dir.ok(&["get", "last"], ""), b);
}

#[test]
fn run_pins_the_base_before_a_child_can_change_the_label() {
    let dir = Sandbox::new();
    let source = (0..120)
        .map(|i| format!("original item number {i}\n"))
        .collect::<String>();
    let next = source.replace("item number 88", "item number 88 new");
    dir.ok(&["save", "-k", "check"], &source);
    let plain = dir.ok(&["--against", "@check"], &next);
    assert!(plain.contains(&digest(&source)) && plain.contains("-original item number 88\n"));
    assert_eq!(dir.ok(&["get", "@check"], ""), source);
    std::fs::write(dir.0.join("next"), &next).unwrap();
    let out = dir.ok(
        &[
            "run",
            "--against",
            "@check",
            "--",
            "/bin/sh",
            "-c",
            "printf 'other' | \"$1\" save -k check >/dev/null && /bin/cat next",
            "probe",
            env!("CARGO_BIN_EXE_exactfold"),
        ],
        "",
    );
    assert_eq!(out, plain);
    assert_eq!(dir.ok(&["get", "@check"], ""), "other");
    let p = dir.call(
        "test",
        &[
            "run",
            "--against",
            "@absent",
            "--",
            "/bin/sh",
            "-c",
            "echo bad > marker",
        ],
        b"",
    );
    assert!(!p.status.success() && !dir.0.join("marker").exists());
}

#[test]
fn one_read_can_recover_disjoint_overlapping_and_unsorted_lines() {
    let dir = Sandbox::new();
    let raw = "one\r\nдва 🧭\r\n\nfour\nfive\nsix\nseven\n終";
    let id = digest(raw);
    let list = "8,2:3,5,1:2,8:8";
    let body = "[L1:3]\none\r\nдва 🧭\r\n\n[L5]\nfive\n[L8]\n終";
    assert_eq!(
        dir.ok(&["-L", list], raw),
        format!("[lines · exactfold get {id}]\n{body}")
    );
    assert_eq!(dir.ok(&["get", &id, list], ""), body);
    assert_eq!(dir.ok(&["get", "last", "--lines", list], ""), body);
    let ledger = dir.ledger();
    assert_eq!(ledger["totals"]["read_tokens"], 2 * count(body));
    assert_eq!(ledger["totals"]["ordinary_filter_delta"], 0);
    assert_eq!(dir.ok(&["get", &id, "2"], ""), "два 🧭\r\n");
    assert_eq!(dir.ok(&["get", &id, "2", "--chars", "5:5"], ""), "🧭");
    assert_eq!(dir.ok(&["get", &id, "7:100"], ""), "seven\n終");
    assert_eq!(dir.ok(&["get", &id, "3,4,5"], ""), "[L3:5]\n\nfour\nfive\n");
    assert_eq!(dir.ok(&["get", &id], ""), raw);
}

#[test]
fn a_bad_or_oversized_block_aborts_the_whole_selection() {
    let dir = Sandbox::new();
    let raw = format!("one\n{}\nprivate fixture\nfinal", "ab cd ".repeat(120));
    let large = "1,".repeat(64) + "2";
    for list in [
        "1:2,4:7",
        "1,0",
        "2,01",
        "2, 4",
        "2,,3",
        "1,",
        "1,4:1",
        "4,:2",
        "99999999999999999999999,2",
        &large,
    ] {
        dir.bad(&["-L", list], raw.as_bytes());
    }
    dir.bad(&["-L", "2:4", "-b", "80"], raw.as_bytes());
    dir.bad(&["--lines", "1:3", "-q", "data"], raw.as_bytes());
    assert!(!dir.file().exists());
    dir.ok(&["save"], &raw);
    let before = dir.ledger();
    for spec in ["1,2:5", "1,", "2,03", &large] {
        dir.bad(&["get", "last", spec], b"");
    }
    dir.bad(&["get", "last", "1,3", "--chars", "1:2"], b"");
    dir.bad(&["get", "last", "1,3", "--lines", "1:2"], b"");
    dir.bad(&["get", "last", "1,2", "-b", "80"], b"");
    assert_eq!(dir.ledger(), before);
    let out = dir.ok(&["get", "last", "2,4"], "");
    let exact = count(&out);
    assert!(exact > 80);
    assert_eq!(
        dir.ok(&["get", "last", "2,4", "-b", &exact.to_string()], ""),
        out
    );
    dir.bad(&["get", "last", "2,4", "-b", &(exact - 1).to_string()], b"");
}
