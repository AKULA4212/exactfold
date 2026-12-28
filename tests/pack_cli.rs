pub mod support;
use exactfold::{count, storage::digest};
use std::fs;
use support::Sandbox;

#[test]
fn one_budget_preserves_each_source_and_signed_values() {
    let dir = Sandbox::new();
    let a = (0..1000)
        .map(|i| format!("worker {i} up\n"))
        .collect::<String>()
        .replace("worker 255 up", "ERROR 255 missing disk");
    let b = (0..250)
        .map(|i| format!("step {i} ready = {}\n", i % 7))
        .collect::<String>()
        .replace("step 196 ready = 0", "FATAL 196: amount=-5.15");
    let c = "short ✅\r\n";
    for (name, data) in [
        ("before log.txt", a.as_str()),
        ("после.txt", b.as_str()),
        ("-last", c),
    ] {
        fs::write(dir.0.join(name), data).unwrap();
    }
    let body = dir.ok(
        &[
            "pack",
            "-b",
            "340",
            "--",
            "before log.txt",
            "после.txt",
            "-last",
        ],
        "",
    );
    assert!(body.contains("missing disk") && body.contains("amount=-5.15") && body.contains(c));
    assert!(body.contains("before log.txt") && body.contains("после.txt"));
    assert!(count(&body) <= 340);
    let ledger = dir.ledger();
    assert_eq!(ledger["totals"]["shown"], count(&body));
    assert_eq!(ledger["totals"]["source"], count(&a) + count(&b) + count(c));
    assert_eq!(ledger["totals"]["ordinary_filter_delta"], 0);
    for original in [&*a, &*b, c] {
        let id = digest(original);
        assert!(body.contains(&format!("exactfold get {id}")));
        assert_eq!(dir.ok(&["get", &id], ""), original);
    }
}

#[test]
fn literal_search_including_stdin_records_empty_files_and_misses() {
    let dir = Sandbox::new();
    fs::write(dir.0.join("empty"), "").unwrap();
    fs::write(dir.0.join("other"), "different line\n").unwrap();
    fs::write(dir.0.join("one"), "Straße A\nhide\n").unwrap();
    let stdin = "padding\n".repeat(700) + "needle last line";
    let view = dir.ok(
        &[
            "pack", "-q", "NEEDLE", "-q", "strasse", "-C", "0", "-b", "400", "one", "-", "other",
            "empty",
        ],
        &stdin,
    );
    assert!(view.contains("701|needle last line"));
    assert!(view.contains("1|Straße A") && !view.contains("2|hide"));
    assert_eq!(view.matches("0 literal matches").count(), 2);
    assert_eq!(view.matches("exactfold get").count(), 4);
    assert_eq!(dir.ok(&["get", &digest(&stdin)], ""), stdin);
}

#[test]
fn too_little_budget_or_invalid_inputs_leave_no_snapshots() {
    let dir = Sandbox::new();
    let big = "ordinary 1\n".repeat(1000);
    let many = (0..1000)
        .map(|i| format!("entry {i} pattern {} code {}\n", i % 7, i % 31))
        .collect::<String>();
    for (name, text) in [
        ("good", &*big),
        ("varied", &*many),
        ("sensitive", "password=do-not-show"),
    ] {
        fs::write(dir.0.join(name), text).unwrap();
    }
    dir.bad(&["pack", "good", "missing"], b"");
    dir.bad(&["pack", "good", "-", "-"], b"");
    dir.bad(&["pack", "good", "sensitive"], b"");
    dir.bad(&["pack", "-b", "80", "varied", "good"], b"");
    dir.bad(&["pack", "-q", "", "good"], b"");
    let mut args = vec!["pack"];
    args.extend(["good"; 17]);
    dir.bad(&args, b"");
    assert!(!dir.file().exists());
}

#[test]
fn query_can_reduce_one_large_file_without_starving_the_rest() {
    let dir = Sandbox::new();
    let mut args = vec!["pack", "-q", "needle", "-C", "1", "-b", "600"];
    let mut originals = Vec::new();
    for (i, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        let text = (0..=700)
            .map(|j| {
                if i == 0 || j == 500 {
                    format!("needle{i}.{j} in record {}\n", j % 17)
                } else {
                    format!("{j} data\n")
                }
            })
            .collect::<String>();
        fs::write(dir.0.join(name), &text).unwrap();
        args.push(name);
        originals.push(text);
    }
    let out = dir.ok(&args, "");
    assert!(count(&out) <= 600);
    for (i, src) in originals.iter().enumerate() {
        assert!(out.contains(&format!("needle{i}.")));
        assert!(out.contains(&digest(src)));
    }
}

#[test]
fn shared_outline_and_symbols_remember_each_language() {
    let dir = Sandbox::new();
    let a = "def retry():\n    return 'yes'\n\ndef skip():\n    return 'never-read'\n";
    let b = "# retry\nmore instructions\n# skip\nFATAL never-read\n";
    for (name, data) in [("one.py", a), ("two.md", b)] {
        fs::write(dir.0.join(name), data).unwrap();
    }
    let outline = dir.ok(&["pack", "--outline", "one.py", "two.md"], "");
    for key in [
        "1-2 def retry",
        "1-2 # retry",
        "python outline",
        "markdown outline",
    ] {
        assert!(outline.contains(key), "{key}: {outline}")
    }
    let body = dir.ok(
        &["pack", "-s", "retry", "one.py", "two.md", "-b", "180"],
        "",
    );
    assert!(
        body.contains("return 'yes'")
            && body.contains("more instructions")
            && !body.contains("never-read")
    );
    assert!(count(&body) <= 180);
    let id = digest(b);
    assert!(
        dir.ok(&["get", &id, "-s", "skip"], "")
            .contains("FATAL never-read")
    );
    assert_eq!(dir.ok(&["get", &id], ""), b);
    dir.bad(&["pack", "--lang", "md", "one.py"], b"");
    dir.bad(&["pack", "-q", "yes", "--outline", "one.py"], b"");
}

#[cfg(feature = "syntax")]
#[test]
fn partial_code_pack_stays_inside_declarations_and_rolls_back() {
    let dir = Sandbox::new();
    let a = format!(
        "fn analyze() {{\n{}\n}}\nfn skip() {{ panic!(\"FATAL_NEVER\"); }}\n",
        (0..100)
            .map(|i| format!("    print!(\"inside {i}\");\n"))
            .collect::<String>()
    );
    let b = "function analyze() { return 12; }\nfunction nope() { throw 'FATAL_NEVER'; }\n";
    let bad = "fn (broken;\n";
    for (name, body) in [("large.rs", a.as_str()), ("ok.js", b), ("bad.rs", bad)] {
        fs::write(dir.0.join(name), body).unwrap()
    }
    dir.bad(&["pack", "--outline", "large.rs", "ok.js", "bad.rs"], b"");
    assert!(dir.ok(&["recent"], "").contains("No retained"));
    for limit in [180, 240, 480] {
        let v = dir.ok(
            &[
                "pack",
                "-s",
                "analyze",
                "-b",
                &limit.to_string(),
                "large.rs",
                "ok.js",
            ],
            "",
        );
        assert!(
            count(&v) <= limit
                && v.contains("preview")
                && v.contains("return 12;")
                && v.contains("inside")
                && !v.contains("FATAL_NEVER"),
            "{v}"
        );
        assert!(v.contains(&digest(&a)) && v.contains(&digest(b)));
    }
    for body in [a.as_str(), b] {
        assert_eq!(dir.ok(&["get", &digest(body)], ""), body);
    }
}

#[test]
fn pack_delta_uses_paths_across_reordering_and_sessions() {
    let dir = Sandbox::new();
    let a = "timeout = 3\n";
    let b = "status OK\r\n".repeat(220);
    fs::write(dir.0.join("client.py"), a).unwrap();
    fs::write(dir.0.join("doc file.md"), &b).unwrap();
    let args = ["pack", "--delta", "-b", "320", "client.py", "doc file.md"];
    let first = dir.ok(&args, "");
    assert_eq!(first.matches("no baseline").count(), 2);
    assert!(count(&first) <= 320);
    let same = dir.ok(&args, "");
    assert!(same.starts_with("[2 unchanged · input order · exactfold get ID]"));
    assert_eq!(
        same.lines().skip(1).collect::<Vec<_>>(),
        [digest(a), digest(&b)]
    );
    let latest = "timeout = 15\n";
    fs::write(dir.0.join("client.py"), latest).unwrap();
    let output = dir.ok(
        &["pack", "--delta", "-b", "180", "doc file.md", "client.py"],
        "",
    );
    assert!(count(&output) <= 180);
    assert!(output.contains("[1 \"doc file.md\" · unchanged"));
    assert!(output.contains("-timeout = 3\n+timeout = 15\n"));
    for s in [&b[..], a, latest] {
        assert!(output.contains(&digest(s)));
        assert_eq!(dir.ok(&["get", &digest(s)], ""), s);
    }
    let fresh = dir.call("other", &args, b"");
    assert!(fresh.status.success());
    assert_eq!(
        String::from_utf8(fresh.stdout)
            .unwrap()
            .matches("no baseline")
            .count(),
        2
    );
    assert!(dir.ledger()["modes"].get("pack/delta").is_some());
    let keys = dir
        .sql()
        .query_row("SELECT group_concat(k) FROM track", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap();
    assert!(!keys.contains("client") && !keys.contains("doc"));
    dir.bad(&["pack", "--delta", "client.py", "client.py"], b"");
    dir.bad(&["pack", "--delta", "-"], b"");
    dir.bad(&["pack", "--delta", "--outline", "client.py"], b"");
    dir.bad(&["pack", "--delta", "-q", "15", "client.py"], b"");
}

#[test]
fn pack_delta_rolls_back_the_whole_set_on_failure() {
    let dir = Sandbox::new();
    let cmd = ["pack", "--delta", "-b", "320", "a", "b"];
    let write = |which: &str, text: &str| fs::write(dir.0.join(which), text).unwrap();
    let base = ("old A\n".repeat(300), "old B\n".repeat(300));
    write("a", &base.0);
    write("b", &base.1);
    dir.ok(&cmd, "");
    let prior = dir.ledger();
    let later = ("new A\n".repeat(300), "new B\n".repeat(300));
    write("a", &later.0);
    write("b", "Authorization: Bearer abcdefghijklmnopqrstuvwxyz");
    dir.bad(&cmd, b"");
    write("b", &later.1);
    dir.bad(&["pack", "--delta", "-b", "80", "a", "b"], b"");
    assert_eq!(dir.ledger(), prior);
    for s in [&later.0, &later.1] {
        dir.bad(&["get", &digest(s)], b"");
    }
    let sql = dir.sql();
    sql.execute_batch("CREATE TRIGGER fail_metrics BEFORE INSERT ON metrics BEGIN SELECT RAISE(ABORT,'rollback'); END;").unwrap();
    dir.bad(&cmd, b"");
    sql.execute_batch("DROP TRIGGER fail_metrics").unwrap();
    assert_eq!(dir.ledger(), prior);
    let result = dir.ok(&cmd, "");
    assert!(count(&result) <= 320);
    assert_eq!(result.matches("changes -").count(), 2);
    for prior_source in [&base.0, &base.1] {
        assert!(result.contains(&digest(prior_source)));
    }
    for s in [&later.0, &later.1] {
        assert_eq!(dir.ok(&["get", &digest(s)], ""), *s);
    }
    assert!(dir.ok(&cmd, "").starts_with("[2 unchanged"));
}

#[test]
fn pack_does_not_advertise_evicted_prior_or_current_ids() {
    let dir = Sandbox::new();
    let path = dir.0.join("settings");
    let args = ["pack", "--delta", "settings"];
    fs::write(&path, "first").unwrap();
    dir.ok(&args, "");
    let sql = dir.sql();
    sql.execute_batch(&format!("CREATE TRIGGER test_evict AFTER INSERT ON cache BEGIN DELETE FROM cache WHERE id='{}'; END;",digest("first"))).unwrap();
    fs::write(&path, "second").unwrap();
    let fresh = dir.ok(&args, "");
    assert!(fresh.contains("no baseline") && !fresh.contains(&digest("first")));
    assert_eq!(dir.ok(&["get", &digest("second")], ""), "second");
    sql.execute_batch("DROP TRIGGER test_evict; CREATE TRIGGER evict_current AFTER INSERT ON cache BEGIN DELETE FROM cache WHERE id=NEW.id; END;").unwrap();
    fs::write(&path, "third").unwrap();
    dir.bad(&args, b"");
    dir.bad(&["pack", "settings"], b"");
    sql.execute_batch("DROP TRIGGER evict_current").unwrap();
    let changed = dir.ok(&args, "");
    assert!(changed.contains(&digest("second")) && changed.contains(&digest("third")));
}

#[test]
fn keep_every_edit_before_spending_the_cap_on_context() {
    let dir = Sandbox::new();
    let row = "context ".repeat(110);
    let before = format!("{row}\n{row}\nprev\n{row}\n{row}\n");
    let after = before.replace("prev\n", "current\n");
    let path = dir.0.join("config");
    fs::write(&path, &before).unwrap();
    let cmd = ["pack", "--delta", "-b", "140", "config"];
    dir.ok(&cmd, "");
    fs::write(&path, &after).unwrap();
    let pack = dir.ok(&cmd, "");
    dir.ok(&["--baseline", "compare"], &before);
    let single = dir.ok(&["-b", "140", "-k", "compare"], &after);
    for v in [pack, single] {
        assert!(v.contains("[diff ·") && !v.contains("preview"), "{v}");
        assert!(v.contains("@@ -3 +3 @@\n-prev\n+current\n"));
        assert!(count(&v) <= 140);
    }
}

#[test]
fn diagnostics_share_one_budget_and_keep_separate_originals() {
    let dir = Sandbox::new();
    let first = "processing request\n".repeat(240) + "ERROR api route 17\n";
    let second = (0..180)
        .map(|i| format!("WARNING {:?}: job {i} slow\n", i * 29))
        .collect::<String>()
        + "FATAL storage offline";
    let third = "uncategorized result";
    fs::write(dir.0.join("a.log"), &first).unwrap();
    fs::write(dir.0.join("b.log"), &second).unwrap();
    fs::write(dir.0.join("c.log"), third).unwrap();
    let files = ["a.log", "b.log", "c.log"];
    dir.bad(&["pack", "--issues", "--delta", "a.log"], b"");
    dir.bad(&["pack", "--issues", "-q", "route", "a.log"], b"");
    dir.bad(&["pack", "--issues", "-b", "80", "a.log", "b.log"], b"");
    assert!(!dir.file().exists());
    for budget in [360, 960, 9000] {
        let mut args = vec!["pack", "--issues", "-b"];
        let cap = budget.to_string();
        args.push(&cap);
        args.extend_from_slice(&files);
        let got = dir.ok(&args, "");
        assert!(got.contains("[pack issues · 3 files]\n") && count(&got) <= budget);
        assert!(
            got.contains("api route 17") && got.contains("storage offline") && got.contains(third)
        );
        for raw in [&first[..], &second[..], third] {
            let id = digest(raw);
            assert!(got.contains(&id));
            assert_eq!(dir.ok(&["get", &id], ""), raw);
        }
    }
    assert_eq!(dir.ledger()["totals"]["ordinary_filter_delta"], 0);
}
