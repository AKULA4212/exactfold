//! Independently replay complete multi-edit views from old UTF-8 bytes.
#[allow(dead_code)]
mod support;
use exactfold::{budget::Options, count, render, storage::digest};
use support::Sandbox;

fn apply(old: &str, view: &str) -> (String, usize) {
    let source = old.split_inclusive('\n').collect::<Vec<_>>();
    let mut result: Vec<String> = source.iter().map(|s| s.to_string()).collect();
    let mut rows = view.split_terminator('\n');
    assert!(
        rows.next()
            .unwrap()
            .starts_with("[inline edits · exactfold get ")
    );
    assert_eq!(rows.next().unwrap(), format!("--- {}", digest(old)));
    assert_eq!(rows.next().unwrap(), "+++ current");
    assert!(rows.next().unwrap().contains("right to left"));
    let mut edits = Vec::new();
    let mut last = (0, 0);
    while let Some(line) = rows.next() {
        let (l, c) = line.strip_prefix('L').unwrap().split_once(" C").unwrap();
        let line = l.parse::<usize>().unwrap() - 1;
        let column = c.parse::<usize>().unwrap() - 1;
        let raw = source[line];
        let a = raw
            .char_indices()
            .map(|(i, _)| i)
            .chain([raw.len()])
            .nth(column)
            .unwrap();
        let before: String =
            serde_json::from_str(rows.next().unwrap().strip_prefix("- ").unwrap()).unwrap();
        let after: String =
            serde_json::from_str(rows.next().unwrap().strip_prefix("+ ").unwrap()).unwrap();
        let b = a + before.len();
        assert_eq!(&raw[a..b], before);
        assert!(last <= (line, a));
        last = (line, b);
        edits.push((line, a..b, after));
    }
    let n = edits.len();
    assert!(n > 1 && n <= 64);
    for (line, range, text) in edits.into_iter().rev() {
        result[line].replace_range(range, &text);
    }
    (result.concat(), n)
}

fn direct(before: &str, after: &str, cap: Option<usize>) -> (String, String) {
    let old = digest(before);
    let id = digest(after);
    let v = render::bounded(
        after,
        &id,
        &[],
        b"",
        Options {
            old: Some((&old, before)),
            view_budget: cap,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(v.shown, count(&v.text));
    assert!(cap.is_none_or(|n| v.shown <= n));
    (v.mode.into(), v.text.into_owned())
}

#[test]
fn distant_splices_keep_crlf_json_quotes_and_unicode_columns() {
    let block = "αβγ👨‍👧éē̆ab'\\,🧭".repeat(90);
    let a = format!("plain\r\n\"雪\"-{block}-1-{block}-last\r\nA\n{block}b{block}c\n");
    let b = format!("plain\r\n\"茶\"-{block}-🦀-{block}-end\r\nB\n{block}{block}Y");
    let (mode, out) = direct(&a, &b, None);
    assert_eq!(mode, "inline edits");
    let (restored, changes) = apply(&a, &out);
    assert_eq!(restored, b);
    assert!(changes >= 5);
    assert!(count(&out) < count(&b) / 3);
    let (mode, out) = direct(&a, &b, Some(90));
    assert_eq!(mode, "preview");
    assert!(out.contains("changes -") && out.contains(&digest(&b)));
}

#[test]
fn cli_uses_verified_edit_format_when_it_fits() {
    let h = Sandbox::new();
    let left = "abc123,🎯-qqqq".repeat(150);
    let marker = format!("-{left}___");
    let (old, new) = (
        format!("a{marker}a\r\n"),
        format!("updated{marker}updated\r\n"),
    );
    h.ok(&["--baseline", "rev"], &old);
    let answer = h.ok(&["-b", "180", "-k", "rev"], &new);
    assert_eq!(apply(&old, &answer), (new.clone(), 2));
    assert!(count(&answer) <= 180);
    assert_eq!(h.ok(&["get", "@rev"], ""), new);
    assert_eq!(h.ok(&["get", &digest(&old)], ""), old);
    assert!(h.ledger()["modes"].get("watch/inline edits").is_some());
}

#[test]
fn many_ambiguous_or_moved_replacements_must_roundtrip() {
    let mut state = 0x9e3779b9_u64;
    let mut next = |n: usize| -> usize {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as usize % n
    };
    let stretch = "z".repeat(93);
    let words = [
        "",
        "1",
        "\\",
        "\"q\"",
        "\u{2028}",
        "б",
        "é",
        "♻️",
        stretch.as_str(),
    ];
    let mut selected = 0;
    for _ in 0..180 {
        let n = 2 + next(9);
        let mut a = String::new();
        let mut b = String::new();
        for i in 0..n {
            let first = next(words.len());
            let second = (first + 1 + next(words.len() - 1)) % words.len();
            a.push_str(words[first]);
            b.push_str(words[second]);
            if i + 1 < n {
                let piece = ["foo-", "❄ x", "ΑΒΓД中", "01234,", "{}", " 7 ", "section-"][next(7)];
                let gap = piece.repeat(40 + next(110));
                a.push_str(&gap);
                b.push_str(&gap);
            }
        }
        let (mode, out) = direct(&a, &b, None);
        if mode == "inline edits" {
            assert_eq!(apply(&a, &out).0, b);
            assert!(count(&out) < count(&b));
            selected += 1;
        }
    }
    assert!(selected > 133, "only {selected} multi-edit cases");
}
