//! Concurrency and rollback checks for staged rendering.
#[allow(dead_code)]
mod support;
use exactfold::storage::digest;
use std::collections::BTreeMap;
use std::sync::Barrier;
use support::Sandbox;

fn report(i: usize) -> String {
    let mut s = String::new();
    for j in 0..180 {
        if j == 96 {
            s.push_str(&format!("current worker {i}\n"));
        } else {
            s.push_str(&format!("job {j} completed successfully\n"));
        }
    }
    s
}

#[test]
fn concurrent_comparisons_form_one_history() {
    const N: usize = 14;
    let home = Sandbox::new();
    let first = report(0);
    home.ok(&["--baseline", "deploy"], &first);
    let start = Barrier::new(N);
    let changes = std::thread::scope(|scope| {
        let handles = (1..=N)
            .map(|i| {
                let gate = &start;
                let home = &home;
                scope.spawn(move || {
                    let s = report(i);
                    gate.wait();
                    let text = home.ok(&["-k", "deploy"], &s);
                    let current = digest(&s);
                    assert!(
                        text.contains(&current) && text.contains(&format!("+current worker {i}\n"))
                    );
                    let prev = text
                        .lines()
                        .find_map(|x| x.strip_prefix("--- "))
                        .unwrap()
                        .to_owned();
                    (prev, current)
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<BTreeMap<_, _>>()
    });
    // The order of individual processes is unspecified. Every output must
    // have a distinct predecessor. Follow the chain all the way to @deploy.
    assert_eq!(changes.len(), N);
    let mut current = digest(first);
    for _ in 0..N {
        current = changes.get(&current).unwrap().to_owned();
    }
    assert!(!changes.contains_key(&current));
    assert_eq!(digest(home.ok(&["get", "@deploy"], "")), current);
    assert_eq!(home.ledger()["modes"]["watch/diff"]["calls"], N);
}

#[test]
fn failed_ledger_write_rolls_back_snapshots_labels_and_recent_lines() {
    let home = Sandbox::new();
    let first = report(1);
    let second = report(2);
    home.ok(&["--baseline", "deploy"], &first);
    let before = home.ledger();
    let db = home.sql();
    db.execute_batch("CREATE TRIGGER deny_insert BEFORE INSERT ON metrics BEGIN SELECT RAISE(ABORT,'test rollback'); END;").unwrap();
    for args in [
        &["-k", "deploy"][..],
        &["--baseline", "deploy"],
        &["save", "-k", "deploy"],
        &["-b", "120"],
        &["-q", "worker"],
        &["pack", "-b", "150", "-"],
        &[],
    ] {
        home.bad(args, second.as_bytes());
    }
    db.execute_batch("DROP TRIGGER deny_insert").unwrap();
    assert_eq!(home.ledger(), before);
    assert_eq!(home.ok(&["get", "@deploy"], ""), first);
    home.bad(&["get", &digest(&second)], b"");
    for table in ["recent", "languages"] {
        let n: i64 = db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}

#[test]
fn concurrent_plain_previews_commit_only_their_own_bytes() {
    const N: usize = 16;
    let home = Sandbox::new();
    let gate = Barrier::new(N);
    let observed = std::thread::scope(|scope| {
        let handles = (0..N)
            .map(|i| {
                let home = &home;
                let gate = &gate;
                scope.spawn(move || {
                    let body = report(i);
                    gate.wait();
                    let out = home.ok(&["-q", "worker", "-b", "115"], &body);
                    assert!(out.contains(&format!("current worker {i}\n")));
                    assert!(out.contains(&digest(&body)));
                    (exactfold::count(&body), exactfold::count(&out))
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .fold((0, 0), |(a, b), (x, y)| (a + x, b + y))
    });
    let total = &home.ledger()["totals"];
    assert_eq!(total["calls"], N);
    assert_eq!(total["source"], observed.0);
    assert_eq!(total["shown"], observed.1);
    for i in 0..N {
        let text = report(i);
        assert_eq!(home.ok(&["get", &digest(&text)], ""), text);
    }
}

#[test]
fn competing_pack_updates_advance_both_files_once() {
    const N: usize = 12;
    let home = Sandbox::new();
    let x = report(1);
    let y = report(2);
    let put = |a: &str, b: &str| {
        std::fs::write(home.0.join("a"), a).unwrap();
        std::fs::write(home.0.join("b"), b).unwrap();
    };
    put(&report(10), &report(11));
    let first = home.ok(&["pack", "--delta", "a", "b"], "");
    assert_eq!(first.matches("no baseline").count(), 2);
    put(&x, &y);
    let start = Barrier::new(N);
    std::thread::scope(|scope| {
        let handles = (0..N)
            .map(|i| {
                let (home, start) = (&home, &start);
                scope.spawn(move || {
                    let (u, v) = if i % 2 == 0 { ("a", "b") } else { ("b", "a") };
                    start.wait();
                    home.ok(&["pack", "--delta", "-b", "400", u, v], "")
                })
            })
            .collect::<Vec<_>>();
        let mut transitions = 0;
        for (i, h) in handles.into_iter().enumerate() {
            let out = h.join().unwrap();
            assert!(exactfold::count(&out) <= 400);
            if out.starts_with("[2 unchanged") {
                let mut ids = [digest(&x), digest(&y)];
                if i % 2 == 1 {
                    ids.reverse();
                }
                assert_eq!(out.lines().skip(1).collect::<Vec<_>>(), ids);
            } else {
                transitions += 1;
                assert_eq!(out.matches("[diff ·").count(), 2);
                for n in [10, 11] {
                    assert!(out.contains(&format!("-current worker {n}\n")));
                }
                for n in [1, 2] {
                    assert!(out.contains(&format!("+current worker {n}\n")));
                }
            }
        }
        assert_eq!(transitions, 1);
    });
    let total = &home.ledger()["totals"];
    assert_eq!(total["calls"], N + 1);
    assert_eq!(
        total["source"],
        exactfold::count(&report(10))
            + exactfold::count(&report(11))
            + N * (exactfold::count(&x) + exactfold::count(&y))
    );
}

#[test]
fn existing_snapshots_survive_simultaneous_schema_setup() {
    let home = Sandbox::new();
    let data = report(27);
    home.ok(&["--baseline", "deploy"], &data);
    let path = home.0.join("exactfold-v1/views.sqlite");
    assert!(path.is_file());
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        // Simulate an older database without the optional metadata. Unrelated
        // objects must never mask a missing table or a cleanup trigger.
        db.execute_batch(
            "DROP TRIGGER prune_costs;
             DROP TRIGGER prune_language;
             DROP TABLE token_counts;
             DROP TABLE languages;
             CREATE TABLE older_cache(name TEXT);
             CREATE TABLE older_events(name TEXT);
             PRAGMA user_version=47;",
        )
        .unwrap();
    }
    const N: usize = 8;
    let start = Barrier::new(N);
    std::thread::scope(|scope| {
        for _ in 0..N {
            scope.spawn(|| {
                start.wait();
                assert_eq!(home.ok(&["get", "@deploy"], ""), data);
            });
        }
    });
    let db = rusqlite::Connection::open(&path).unwrap();
    let count = |query: &str| db.query_row(query, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("PRAGMA user_version"), 47);
    assert_eq!(
        count(
            "SELECT count(*) FROM sqlite_schema WHERE name IN ('token_counts','languages','prune_costs','prune_language','older_cache','older_events')"
        ),
        6
    );
    db.execute_batch("DROP TRIGGER prune_costs;").unwrap();
    assert_eq!(home.ok(&["get", "@deploy"], ""), data);
    assert_eq!(
        count("SELECT count(*) FROM sqlite_schema WHERE type='trigger' AND name='prune_costs'"),
        1
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_blocked_pipe_holds_no_writer_lock_and_cannot_recreate_purged_receipts() {
    use std::{
        io::Read,
        os::fd::AsRawFd,
        process::{Command, Stdio},
    };
    let home = Sandbox::new();
    let text = (0..4500)
        .map(|n| format!("entry {n} {:09} / {}\n", n * 77, n * 81))
        .collect::<String>();
    let id = digest(&text);
    home.ok(&["save"], &text);
    let (mut reader, writer) = std::io::pipe().unwrap();
    // SAFETY: the live descriptor is a pipe. F_SETPIPE_SZ takes one int.
    let capacity = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
    assert!(capacity > 0);
    let mut child = Command::new(env!("CARGO_BIN_EXE_exactfold"))
        .env_clear()
        .env("CODEX_THREAD_ID", "test")
        .env("XDG_RUNTIME_DIR", &home.0)
        .current_dir(&home.0)
        .args(["get", &id, "-b", "18000"])
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = [0; 9];
    reader.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"[preview ");
    assert!(child.try_wait().unwrap().is_none());
    let receipts = || {
        home.sql()
            .query_row("SELECT count(*) FROM previews", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(receipts(), 0);
    home.ok(&["purge"], "");
    let mut output = Vec::new();
    reader.read_to_end(&mut output).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(output.len() > capacity as usize);
    assert_eq!(receipts(), 0);
    home.bad(&["get", &id], b"");
}
