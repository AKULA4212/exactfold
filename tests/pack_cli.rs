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
