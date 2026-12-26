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
