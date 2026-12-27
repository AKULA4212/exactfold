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
