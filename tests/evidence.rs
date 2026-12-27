//! Failure evidence stays verbatim and query scopes still take precedence.
use exactfold::{
    budget::{self, Options},
    count,
    storage::digest,
};

fn preview(text: &str, budget: usize) -> String {
    let out = budget::preview(text, &digest(text), budget, Options::default()).unwrap();
    assert!(count(&out) <= budget);
    for line in out.lines().skip(1) {
        let (id, body) = line.split_once('|').unwrap();
        let actual = text.lines().nth(id.parse::<usize>().unwrap() - 1).unwrap();
        if !body.contains('…') {
            assert_eq!(body, actual);
        }
    }
    out
}

#[test]
fn empty_counters_are_not_failures() {
    let mut rows = (1..=700)
        .map(|i| {
            format!(
                "worker {i} status: 0 errors, 0 failures, total {}\n",
                i + 77
            )
        })
        .collect::<Vec<_>>();
    for failure in [
        "cp: cannot create 'new': No space left on device\n",
        "Не удалось записать лог\n",
        "sh: line 12: compute: command not found\n",
        "no errors, but FATAL: database unreachable\n",
        "service: errors=0 failures=0, 1 timeout\n",
    ] {
        rows[303] = failure.to_string();
        let body = preview(&rows.concat(), 100);
        assert!(
            body.contains(failure) && body.contains("alerts 1/1"),
            "{body}"
        );
    }
}

#[test]
fn rust_panic_and_both_operands_survive_test_chatter() {
    let mut s = (0..180)
        .map(|i| format!("test part_{i} ... ok\n"))
        .collect::<String>();
    s.push_str("failures:\n---- queue stdout ----\nthread 'queue' panicked at src/jobs.rs:87:5:\nassertion failed: size changed\n  left: 6291\n right: 8377\nnote: run again for a trace\n\nfailures:\n    queue\n\ntest result: FAILED. 180 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n");
    let out = preview(&s, 130);
    for needle in [
        "src/jobs.rs:87:5",
        "size changed",
        "6291",
        "8377",
        "180 passed",
    ] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
}

#[test]
fn traceback_keeps_location_and_terminal_exception() {
    let s = format!(
        "{}Traceback (most recent call last):\n  File \"top.py\", line 88, in main\n    open_db()\n  File \"store.py\", line 7, in open_db\n    raise LookupError('map absent')\nLookupError: map absent\n{}",
        "test_other ... ok\n".repeat(90),
        "skipping\n".repeat(250)
    );
    let out = preview(&s, 110);
    for needle in ["top.py", "store.py", "LookupError: map absent"] {
        assert!(out.contains(needle), "{out}");
    }
}

#[test]
fn tap_keeps_context_and_is_not_injected_into_search() {
    let s = format!(
        "{}\nnot ok 123 - cart signing\n  ---\n  duration_ms: 0.550\n  location: 'cart.ts:59'\n  failureType: 'testCodeFailure'\n  error: bad total\n  code: 'ERR_ASSERTION'\n  actual: 501\n  expected: 509\n  ...\n{}# tests 200\n# pass 199\n# fail 1\n",
        "ok 122 - previous\n".repeat(122),
        "ok 124 - next\n".repeat(78)
    );
    let out = preview(&s, 120);
    for needle in [
        "cart signing",
        "ERR_ASSERTION",
        "cart.ts:59",
        "501",
        "509",
        "# fail 1",
    ] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
    let scoped = budget::preview(
        &s,
        &digest(&s),
        100,
        Options {
            terms: &["previous".into()],
            context: 0,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!scoped.contains("cart") && scoped.contains("previous"));
}

#[test]
fn separate_panics_get_a_fair_chance() {
    let mut s = "preparing\n".repeat(30);
    for module in ["first", "second", "third"] {
        s.push_str(&format!("thread '{module}' panicked at {module}.rs:12:8:\n{module} mismatch\nleft: 2\nright: 3\n"));
        s.push_str(&"stack trace here\n".repeat(30));
    }
    let out = preview(&s, 120);
    for needle in ["first.rs", "second.rs", "third.rs"] {
        assert!(out.contains(needle), "{out}");
    }
}
