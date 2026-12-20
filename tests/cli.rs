//! Public CLI, private file permissions and v1 snapshot compatibility.
use exactfold::{count, storage::digest};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    fs::{self, DirBuilder},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "exactfold-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn file(&self) -> PathBuf {
        self.0.join("exactfold-v1/views.sqlite")
    }
    fn sql(&self) -> Connection {
        Connection::open(self.file()).unwrap()
    }
    fn call(&self, ns: &str, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_exactfold"))
            .env_clear()
            .env("CODEX_THREAD_ID", ns)
            .env("XDG_RUNTIME_DIR", &self.0)
            .current_dir(&self.0)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if !input.is_empty() {
            child.stdin.take().unwrap().write_all(input).unwrap();
        }
        child.wait_with_output().unwrap()
    }
    fn ok(&self, args: &[&str], s: &str) -> String {
        let p = self.call("test", args, s.as_bytes());
        assert!(
            p.status.success(),
            "{:?}: {}",
            args,
            String::from_utf8_lossy(&p.stderr)
        );
        assert!(p.stderr.is_empty());
        String::from_utf8(p.stdout).unwrap()
    }
    fn bad(&self, args: &[&str], s: &[u8]) {
        let p = self.call("test", args, s);
        assert!(p.stdout.is_empty());
        assert_eq!(p.status.code(), Some(2), "{args:?}");
    }
    fn ledger(&self) -> Value {
        serde_json::from_str(&self.ok(&["stats", "--json"], "")).unwrap()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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
