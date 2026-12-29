//! Public CLI, private file permissions and v1 snapshot compatibility.
pub mod support;
use exactfold::{count, storage::digest};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    process::Command,
};
use support::Sandbox;

#[test]
fn no_python_cache_or_runtime_needed_for_count() {
    let tmp = Sandbox::new();
    assert_eq!(tmp.ok(&["init"], ""), "o200k_base ready\n");
    assert_eq!(tmp.ok(&["--count"], "Hello, world!"), "4\n");
    assert_eq!(tmp.ok(&["--count"], ""), "0\n");
    assert!(!tmp.file().exists());
}

#[test]
fn input_and_cli_boundaries() {
    let tmp = Sandbox::new();
    for input in [
        &b"not\0text"[..],
        &[0xff],
        b"api_key = dummy",
        b"client-secret: example",
        br#"{"\u0070assword":"dummy"}"#,
        b"-----BEGIN RSA PRIVATE KEY-----",
    ] {
        tmp.bad(&[], input);
        tmp.bad(&["--count"], input);
    }
    tmp.bad(&[], &vec![b'a'; 8193]);
    tmp.bad(&[], "аб".repeat(16384).as_bytes());
    tmp.bad(&[], &b"a\n".repeat(100001));
    tmp.bad(&[], &vec![b' '; exactfold::MAX + 1]);
    for args in [
        vec!["-b", "79"],
        vec!["get"],
        vec!["get", "invalid"],
        vec!["-q", ""],
        vec!["--related"],
        vec!["-s", "not-valid"],
        vec!["-k", "x", "--independent"],
        vec!["-q", "x", "--pointer", "/x"],
        vec!["--all"],
        vec!["purge", "--budget", "100"],
        vec!["stats", "-s", "x"],
        vec!["--baseline", ""],
        vec!["--against", "123"],
        vec!["--count", "-b", "80"],
    ] {
        tmp.bad(&args, b"");
    }
    assert!(!tmp.file().exists());
}

#[test]
fn receipt_recall_scope_purge() {
    let tmp = Sandbox::new();
    let s = "готово\r\n".repeat(300) + "Ошибка #18\nend";
    let id = digest(&s);
    assert!(tmp.ok(&[], &s).contains(&id));
    assert_eq!(tmp.ok(&["get", &id], ""), s);
    assert_eq!(tmp.ok(&["get", &id, "301:301"], ""), "Ошибка #18\n");
    assert_eq!(tmp.ok(&["get", &id, "302:400"], ""), "end");
    for range in ["0:2", "2:1", "1:", "303:303"] {
        tmp.bad(&["get", &id, range], b"");
    }
    let other = tmp.call("different", &["get", &id], b"");
    assert_eq!(other.status.code(), Some(2));
    assert!(other.stdout.is_empty());
    assert_eq!(tmp.ledger()["modes"]["read"]["calls"], 3);
    tmp.ok(&["purge"], "");
    tmp.bad(&["get", &id], b"");
    assert_eq!(tmp.ledger()["totals"]["calls"], 0);
}

#[test]
fn sparse_edits_survive_fixed_and_moving_comparisons() {
    let tmp = Sandbox::new();
    let a = (0..12000)
        .map(|i| format!("worker {i}  ready\n"))
        .collect::<String>();
    let b = a
        .replace(" 3  ready", " 3  down")
        .replace(" 11000  ready", " 11000  offline");
    let base = digest(&a);
    let current = digest(&b);
    assert!(tmp.ok(&["--baseline", "run"], &a).contains("12000 lines"));
    tmp.bad(&["--baseline", "run"], b"");
    let view = tmp.ok(&["--against", &base], &b);
    assert!(view.contains("+worker 3  down") && view.contains("+worker 11000  offline"));
    assert_eq!(view.matches("\n@@ -").count(), 2);
    assert!(tmp.ok(&["-k", "run"], &a).contains("unchanged"));
    assert_eq!(view, tmp.ok(&["-k", "run"], &b));
    assert_eq!(tmp.ok(&["get", &base], ""), a);
    assert_eq!(tmp.ok(&["get", &current], ""), b);
    assert_eq!(tmp.ledger()["totals"]["ordinary_filter_delta"], 0);
}

#[test]
fn json_numbers_pointers_and_ambiguity() {
    let tmp = Sandbox::new();
    let s = r#"{"a/b":{"~1":[-0.00e+3,"☃",0.00000]},"":{"~":true},"01":9}"#;
    let id = digest(s);
    assert!(
        tmp.ok(&["--pointer", "/a~1b/~01/0"], s)
            .ends_with("-0.00e+3\n")
    );
    assert_eq!(tmp.ok(&["get", &id, "--pointer", "//~0"], ""), "true\n");
    assert_eq!(tmp.ok(&["get", &id, "--pointer", "/01"], ""), "9\n");
    tmp.bad(&["get", &id, "--pointer", "/a~1b/~01/01"], b"");
    for raw in [
        r#"{"a":1,"\u0061":2}"#,
        r#"[NaN]"#,
        r#"[01]"#,
        r#"["\ud800"]"#,
        "[1,]",
    ] {
        tmp.bad(&["--pointer", ""], raw.as_bytes());
    }
}

#[test]
fn python_static_ranges_and_dependencies() {
    let tmp = Sandbox::new();
    let s = "import math as m\nBASE = 12\nraise SystemExit(99)\nclass A:\n    @classmethod\n    async def ф(cls):\n        return m.ceil(BASE)\n";
    let id = digest(s);
    assert!(tmp.ok(&["--outline"], s).contains("5-7 def A.ф\n"));
    let v = tmp.ok(&["get", &id, "-s", "A.ф", "-s", "unknown", "--related"], "");
    for text in [
        "@classmethod",
        "Not found: unknown",
        "L1:1 m",
        "L2:2 BASE",
        "return m.ceil(BASE)",
    ] {
        assert!(v.contains(text));
    }
    assert!(!v.contains("raise SystemExit"));
    tmp.bad(&["--outline"], b"def ???");
    tmp.bad(&["-s", "a"], "(".repeat(3000).as_bytes());
}

#[test]
fn bounded_diagnostics_and_queries() {
    let tmp = Sandbox::new();
    let log = "WARNING retry\n".repeat(650)
        + "FATAL disk full\n"
        + &"WARNING retry\n".repeat(400)
        + "Ran 70 tests in 0.02s\nFAILED (errors=1)\n";
    let id = digest(&log);
    let output = tmp.ok(&["-b", "80"], &log);
    assert!(count(&output) <= 80);
    assert!(output.contains("FATAL disk full") && output.contains("FAILED"));
    assert_eq!(tmp.ok(&["get", &id], ""), log);
    let v = tmp.ok(
        &["-q", "STRASSE", "-q", "ПрИвЕт", "-C", "0"],
        "ERROR hidden\nStraße\nпривет\n",
    );
    assert!(v.contains("2 matching lines") && v.contains("2|Straße") && v.contains("3|привет"));
    assert!(v.contains("possible diagnostics omitted") && !v.contains("ERROR hidden"));
}

#[test]
fn database_permissions_and_symlinks() {
    let tmp = Sandbox::new();
    tmp.ok(&["stats"], "");
    let file = tmp.file();
    assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
    assert_eq!(
        file.parent().unwrap().metadata().unwrap().mode() & 0o777,
        0o700
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    tmp.bad(&["stats"], b"");
    fs::remove_file(&file).unwrap();
    let target = tmp.0.join("untouched");
    fs::write(&target, b"leave me alone").unwrap();
    symlink(&target, &file).unwrap();
    tmp.bad(&["stats"], b"");
    assert_eq!(fs::read(&target).unwrap(), b"leave me alone");
    fs::set_permissions(&tmp.0, fs::Permissions::from_mode(0o755)).unwrap();
    tmp.bad(&["stats"], b"");
}

#[test]
fn migration_expiry_and_corruption() {
    let tmp = Sandbox::new();
    let body = "legacy snapshot\n".repeat(200);
    let id = digest(&body);
    tmp.ok(&["--baseline", "data"], &body);
    tmp.sql().execute("DELETE FROM token_counts", []).unwrap();
    assert_eq!(tmp.ok(&["get", &id], ""), body);
    let rows = |table: &str| {
        tmp.sql()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(rows("token_counts"), 1);
    let blob: Vec<u8> = tmp
        .sql()
        .query_row("SELECT raw FROM cache", [], |row| row.get(0))
        .unwrap();
    let mut broken = blob.clone();
    broken[0] ^= 1;
    for invalid in [
        broken,
        blob[..blob.len() - 1].to_vec(),
        [blob.clone(), vec![1, 2, 3]].concat(),
    ] {
        tmp.sql()
            .execute("UPDATE cache SET raw=?", [invalid])
            .unwrap();
        tmp.bad(&["get", &id], b"");
        tmp.bad(&["-k", "data"], b"not a new baseline");
        assert_eq!(rows("cache"), 1);
    }
    tmp.sql()
        .execute("UPDATE cache SET raw=?,ts=0", [blob])
        .unwrap();
    tmp.bad(&["get", &id], b"");
    assert_eq!(rows("cache"), 0);
    assert_eq!(rows("token_counts"), 0);
}

#[test]
fn concurrent_sessions_do_not_mix() {
    let tmp = Sandbox::new();
    std::thread::scope(|scope| {
        for i in 0..8 {
            let env = &tmp;
            scope.spawn(move || {
                let session = format!("thread-{i}");
                for j in 0..3 {
                    let data = format!("stored sample {i}/{j}\n");
                    let id = digest(&data);
                    let result = env.call(&session, &["--baseline", "same"], data.as_bytes());
                    assert!(
                        result.status.success(),
                        "{}",
                        String::from_utf8_lossy(&result.stderr)
                    );
                    assert_eq!(
                        env.call(&session, &["get", &id], b"").stdout,
                        data.as_bytes()
                    );
                    assert_eq!(env.call("other", &["get", &id], b"").status.code(), Some(2));
                }
            });
        }
    });
    let all: Value = serde_json::from_str(&tmp.ok(&["stats", "--all", "--json"], "")).unwrap();
    assert_eq!(all["totals"]["calls"], 48);
    let integrity: String = tmp
        .sql()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn aggregate_snapshot_limit() {
    let tmp = Sandbox::new();
    // Age ordering is independent of the current thread.
    tmp.ok(&["stats"], "");
    let db = tmp.sql();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    db.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<256)
        INSERT INTO cache SELECT 'elsewhere',CAST(i AS TEXT),?+i,zeroblob(10) FROM n",
        [now - 1000.],
    )
    .unwrap();
    tmp.ok(&["--baseline", "last"], "last row");
    let n = || {
        db.query_row("SELECT count(*) FROM cache", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(n(), 256);
    db.execute(
        "INSERT INTO cache VALUES('foreign','big',?,zeroblob(33554432))",
        [now - 2.],
    )
    .unwrap();
    tmp.ok(&["--baseline", "current"], "current row");
    assert_eq!(n(), 2);
    assert_eq!(tmp.ok(&["get", &digest("current row")], ""), "current row");
}

#[test]
fn command_status_stderr_and_raw_recovery() {
    let tmp = Sandbox::new();
    let result = tmp.call(
        "test",
        &[
            "run",
            "-q",
            "never",
            "--",
            "/bin/sh",
            "-c",
            "printf 'start\\n'; printf 'fatal: bad format\\n' >&2; printf 'last'; exit 42",
        ],
        b"",
    );
    assert_eq!(result.status.code(), Some(42));
    assert!(result.stderr.is_empty());
    let body = "start\nfatal: bad format\nlast";
    let id = digest(body);
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        format!("[exit 42 · exactfold get {id}]\n{body}")
    );
    assert_eq!(tmp.ok(&["get", &id], ""), body);
    let status = tmp.call(
        "test",
        &["run", "--", "/bin/sh", "-c", "kill -TERM $$"],
        b"",
    );
    assert_eq!(status.status.code(), Some(143));
    assert_eq!(status.stdout, b"[signal 15 \xc2\xb7 no output]\n");
    let status = tmp.call("test", &["run", "--", "/bin/sh", "-c", "exit 5"], b"");
    assert_eq!(status.status.code(), Some(5));
    assert!(String::from_utf8(status.stdout).unwrap().contains("exit 5"));
}

#[test]
fn delta_advances_only_after_success_and_never_reruns() {
    let tmp = Sandbox::new();
    let run = [
        "run",
        "--delta",
        "--",
        "/bin/sh",
        "-c",
        "printf x >> times; cat output; test ! -f broken",
    ];
    let file = tmp.0.join("output");
    let sentinel = tmp.0.join("broken");
    let a = (1..=250)
        .map(|i| format!("worker {i} idle\n"))
        .collect::<String>();
    let b = a.replace("worker 87 idle", "worker 87 ready");
    fs::write(&file, &a).unwrap();
    let first = tmp.ok(&run, "");
    assert!(first.contains("no prior baseline") && first.contains(&digest(&a)));
    fs::write(&sentinel, "").unwrap();
    fs::write(&file, "incomplete").unwrap();
    let failed = tmp.call("test", &run, b"");
    assert_eq!(failed.status.code(), Some(1));
    let out = String::from_utf8(failed.stdout).unwrap();
    assert!(out.contains("exit 1") && out.contains("incomplete"));
    fs::remove_file(sentinel).unwrap();
    fs::write(&file, &b).unwrap();
    let diff = tmp.ok(&run, "");
    assert!(diff.contains(&digest(&a)) && diff.contains(&digest(&b)));
    assert!(diff.contains("-worker 87 idle\n+worker 87 ready"));
    assert!(tmp.ok(&run, "").contains("unchanged"));
    assert_eq!(fs::read(tmp.0.join("times")).unwrap(), b"xxxx");
    assert_eq!(tmp.ok(&["get", &digest("incomplete")], ""), "incomplete");
}

#[test]
fn failed_labeled_runs_do_not_overwrite_the_checkpoint() {
    let tmp = Sandbox::new();
    let initial = "last known good\n".repeat(90);
    tmp.ok(
        &["run", "--baseline", "reference", "--", "/bin/cat"],
        &initial,
    );
    for mode in ["--baseline", "-k"] {
        let p = tmp.call(
            "test",
            &[
                "run",
                mode,
                "reference",
                "--",
                "/bin/sh",
                "-c",
                "printf 'new output'; exit 2",
            ],
            b"",
        );
        assert_eq!(p.status.code(), Some(2));
        assert!(p.stdout.ends_with(b"new output"));
        assert!(tmp.ok(&["-k", "reference"], &initial).contains("unchanged"));
    }
}

#[test]
fn child_arguments_stdin_mask_and_distinct_watch_keys() {
    let tmp = Sandbox::new();
    let literal = "a b; echo unsafe $(touch forbidden) * $PATH";
    let result = tmp.ok(
        &[
            "run",
            "--",
            "/bin/sh",
            "-c",
            "printf '%s' \"$1\"",
            "sh",
            literal,
        ],
        "",
    );
    assert_eq!(result, literal);
    assert!(!tmp.0.join("forbidden").exists());
    assert_eq!(
        tmp.ok(&["run", "--", "/bin/cat"], "input without LF"),
        "input without LF"
    );
    for (a, b) in [("ab", "c"), ("a", "bc")] {
        let args = [
            "run",
            "--delta",
            "--",
            "/bin/sh",
            "-c",
            "printf '%s%s' \"$1\" \"$2\"",
            "sh",
            a,
            b,
        ];
        assert!(tmp.ok(&args, "").contains("no prior baseline"));
        assert!(tmp.ok(&args, "").contains("unchanged"));
    }
    let mask = tmp.ok(&["run", "--", "/bin/sh", "-c", "umask"], "");
    let direct = Command::new("/bin/sh")
        .env_clear()
        .args(["-c", "umask"])
        .output()
        .unwrap();
    assert_eq!(mask.as_bytes(), direct.stdout);
    assert_eq!(fs::metadata(tmp.file()).unwrap().mode() & 0o077, 0);
}

#[test]
fn command_rejections_happen_before_start_and_do_not_leak_data() {
    let tmp = Sandbox::new();
    for flags in [
        vec!["run", "-b", "79", "--", "/bin/sh", "-c", "touch started"],
        vec![
            "run",
            "--delta",
            "-k",
            "label",
            "--",
            "/bin/sh",
            "-c",
            "touch started",
        ],
        vec!["run", "/bin/sh", "-c", "touch started"],
        vec![
            "run",
            "--against",
            "bad",
            "--",
            "/bin/sh",
            "-c",
            "touch started",
        ],
        vec![
            "run",
            "--against",
            "0123456789abcdef",
            "--",
            "/bin/sh",
            "-c",
            "touch started",
        ],
    ] {
        let p = tmp.call("test", &flags, b"");
        assert!(!p.status.success());
        assert!(!tmp.0.join("started").exists());
    }
    let p = tmp.call(
        "test",
        &["run", "--", "/invalid/exactfold-missing-executable"],
        b"",
    );
    assert_eq!(p.status.code(), Some(127));
    let p = tmp.call(
        "test",
        &[
            "run",
            "--",
            "/bin/sh",
            "-c",
            "printf 'password=sentinel'; exit 19",
        ],
        b"",
    );
    assert_eq!(p.status.code(), Some(19));
    assert!(p.stdout.is_empty());
    let msg = String::from_utf8(p.stderr).unwrap();
    assert!(msg.contains("credential") && msg.contains("exit 19") && !msg.contains("sentinel"));
    let p = tmp.call("test", &["run", "--", "/bin/cat"], b"binary\0payload");
    assert_eq!(p.status.code(), Some(125));
    assert!(p.stdout.is_empty());
    let n: i64 = tmp
        .sql()
        .query_row("SELECT count(*) FROM cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn bounded_failure_never_hides_exit_and_oversize_never_commits() {
    let tmp = Sandbox::new();
    let input = "waiting\n".repeat(250) + "connection refused\n";
    for cap in [80, 140, 400] {
        let result = tmp.call(
            "test",
            &[
                "run",
                "-b",
                &cap.to_string(),
                "--",
                "/bin/sh",
                "-c",
                "cat; echo ERROR missing-library >&2; exit 6",
            ],
            input.as_bytes(),
        );
        assert_eq!(result.status.code(), Some(6));
        let out = String::from_utf8(result.stdout).unwrap();
        assert!(
            count(&out) <= cap && out.contains("exit 6") && out.contains("ERROR missing-library")
        );
        let raw = input.clone() + "ERROR missing-library\n";
        let id = digest(&raw);
        assert!(out.contains(&id));
        assert_eq!(tmp.ok(&["get", &id], ""), raw);
    }
    let initial = "approved\n";
    tmp.ok(&["--baseline", "key"], initial);
    let data = b"abcdef\n".repeat(900000);
    let result = tmp.call(
        "test",
        &[
            "run",
            "-k",
            "key",
            "--",
            "/bin/sh",
            "-c",
            "cat && touch drained",
        ],
        &data,
    );
    assert_eq!(result.status.code(), Some(125));
    assert!(tmp.0.join("drained").exists());
    assert!(result.stdout.is_empty());
    assert!(tmp.ok(&["-k", "key"], initial).contains("unchanged"));
}

#[test]
fn short_new_template_cannot_replace_bounded_change_evidence() {
    let dir = Sandbox::new();
    let before = (0..500)
        .map(|i| format!("row {i} status normal\n"))
        .collect::<String>();
    let after = before
        .replace("row 201 status normal", "row 201 status ERROR")
        .replace("normal", "healthy");
    dir.ok(&["--baseline", "data"], &before);
    let view = dir.ok(&["-b", "120", "-k", "data"], &after);
    assert!(count(&view) <= 120);
    assert!(
        view.contains("+202|row 201 status ERROR") && view.contains("-202|row 201 status normal")
    );
    assert_eq!(dir.ok(&["get", "@data"], ""), after);
}

#[test]
fn unchanged_requires_real_bytes_and_budget_ignores_forged_accounting() {
    let dir = Sandbox::new();
    let text = "line 1: the disk is mounted\n".repeat(160);
    let id = exactfold::storage::digest(&text);
    dir.ok(&["--baseline", "same"], &text);
    dir.sql()
        .execute("UPDATE token_counts SET source=1", [])
        .unwrap();
    let excerpt = dir.ok(&["get", &id, "-b", "90"], "");
    assert!(excerpt.contains("preview") && exactfold::count(&excerpt) <= 90);
    dir.ok(&["save"], "another string\n");
    dir.sql()
        .execute(
            "UPDATE cache SET raw=(SELECT raw FROM cache WHERE id<>?1 LIMIT 1) WHERE id=?1",
            [&id],
        )
        .unwrap();
    dir.bad(&["-k", "same"], text.as_bytes());
    dir.bad(&["--against", &id], text.as_bytes());
    dir.sql()
        .execute("DELETE FROM cache WHERE id=?", [&id])
        .unwrap();
    dir.bad(&["--against", &id], text.as_bytes());
    let rebuilt = dir.ok(&["-k", "same"], &text);
    assert!(rebuilt.contains("no prior baseline"));
    assert_eq!(dir.ok(&["get", &id], ""), text);
}

#[test]
fn json_fields_are_strict_ordered_and_lossless_for_numbers() {
    let dir = Sandbox::new();
    let raw = r#"{"x,y":[1.0500e+02],"a/b":{"~m":-0},"":null,"n":"\u0061","01":true}"#;
    let id = digest(raw);
    let args = [
        "-p",
        "/a~1b/~0m",
        "--pointer",
        "/x,y/0",
        "-p",
        "/",
        "-p",
        "/01",
        "-p",
        "/n",
    ];
    let result = "{\"/a~1b/~0m\":-0,\"/x,y/0\":1.0500e+02,\"/\":null,\"/01\":true,\"/n\":\"a\"}\n";
    assert_eq!(
        dir.ok(&args, raw),
        format!("[JSON fields · exactfold get {id}]\n{result}")
    );
    let mut get = vec!["get", &id];
    get.extend(args);
    assert_eq!(dir.ok(&get, ""), result);
    assert_eq!(dir.ok(&["get", &id], ""), raw);
    for other in ["/x,y/01", "/x,y", "/~3", "absent", "", "/x,y/0", "/x,y/0/1"] {
        dir.bad(&["-p", "/x,y/0", "-p", other], raw.as_bytes());
    }
    dir.bad(
        &["-p", "/a", "-p", "/b"],
        br#"{"a":1,"b":true,"\u0061":null}"#,
    );
    dir.bad(
        &["-p", "/a", "-p", "/b", "-b", "80"],
        format!("{{\"a\":\"{}\",\"b\":2}}", "field ".repeat(140)).as_bytes(),
    );
}

#[test]
fn json_table_returns_disjoint_complete_pages_or_nothing() {
    let dir = Sandbox::new();
    let rows = (0..119)
        .map(|i| {
            format!(
                r#"{{"x/y":{i}.00,"i":[null,{{"c":"🌍"}}],"z":{}}}"#,
                i + 1000
            )
        })
        .collect::<Vec<_>>();
    let raw = format!(r#"{{"a": [{}]}}"#, rows.join(","));
    let expected = (0..119)
        .map(|i| format!("[{i}.00,null,\"🌍\"]"))
        .collect::<Vec<_>>();
    let id = digest(&raw);
    let fields = ["--each", "/a", "-p", "/x~1y", "-p", "/i/0", "-p", "/i/1/c"];
    dir.ok(&["save"], &raw);
    for cap in [80, 81, 114, 200, 401, 4096] {
        let cap_text = cap.to_string();
        let mut next = 0;
        while next < expected.len() {
            let at = next.to_string();
            let mut args = vec!["get", &id, "-b", &cap_text, "--skip-rows", &at];
            args.extend(fields);
            let result = dir.ok(&args, "");
            assert!(count(&result) <= cap);
            let (title, body) = if result.starts_with('[') {
                result.split_once('\n').unwrap()
            } else {
                ("", result.as_str())
            };
            let parsed: Value = serde_json::from_str(body).unwrap();
            let got = parsed["rows"].as_array().unwrap().len();
            assert!(got > 0);
            let end = next + got;
            assert_eq!(
                body,
                format!(
                    "{{\"columns\":[\"/x~1y\",\"/i/0\",\"/i/1/c\"],\"rows\":[{}]}}\n",
                    expected[next..end].join(",")
                )
            );
            if end < expected.len() {
                assert!(
                    title.starts_with("[preview JSON rows ")
                        && title.contains(&format!(" · --skip-rows {end} · exactfold get {id}]"))
                );
            } else {
                assert!(title.is_empty());
            }
            next = end;
        }
    }
    assert_eq!(dir.ok(&["get", &id], ""), raw);
}

#[test]
fn array_validation_covers_skipped_and_unshown_rows() {
    let dir = Sandbox::new();
    let raw = br#"[{"a":1},{"a":2}]"#;
    for args in [
        vec!["--each", ""],
        vec!["-p", "/a", "--skip-rows", "1"],
        vec!["--each", "", "-p", "/a", "--skip-rows", "3"],
        vec!["--each", "/0", "-p", "/a"],
        vec!["--each", "", "-p", "/a", "--issues"],
        vec!["-p", "/a", "--each", "", "-q", "a"],
    ] {
        dir.bad(&args, raw);
    }
    let long = format!("{{\"a\":\"{}\"}}", "abc ".repeat(150));
    for raw in [
        format!("[{{\"b\":0}},{long}]"),
        format!("[{long},{{\"b\":0}}]"),
    ] {
        dir.bad(
            &["--each", "", "-p", "/a", "--skip-rows", "1"],
            raw.as_bytes(),
        );
        dir.bad(&["--each", "", "-p", "/a", "-b", "80"], raw.as_bytes());
    }
    dir.bad(
        &["--each", "", "-p", "/a", "-b", "80"],
        format!("[{long}]").as_bytes(),
    );
    assert!(!dir.file().exists());
    assert!(
        dir.ok(&["--each", "", "-p", "/a"], "[]")
            .ends_with("{\"columns\":[\"/a\"],\"rows\":[]}\n")
    );
    assert!(
        dir.ok(&["--each", "", "-p", ""], "[null,[],{}]")
            .ends_with("{\"columns\":[\"\"],\"rows\":[[null],[[]],[{}]]}\n")
    );
}

#[test]
fn json_pointer_limit_is_applied_before_any_storage_write() {
    let dir = Sandbox::new();
    let pairs = (0..65)
        .map(|i| format!("\"key{i}\":{i}"))
        .collect::<Vec<_>>();
    let raw = format!("{{{}}}", pairs.join(","));
    let flags = (0..65)
        .map(|i| format!("--pointer=/key{i}"))
        .collect::<Vec<_>>();
    let args = flags.iter().map(String::as_str).collect::<Vec<_>>();
    dir.bad(&args, raw.as_bytes());
    assert!(!dir.file().exists());
    assert!(dir.ok(&args[..64], &raw).contains("\"/key63\":63}"));
}
