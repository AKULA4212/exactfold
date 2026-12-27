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
