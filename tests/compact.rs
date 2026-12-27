use exactfold::{
    budget::Options,
    compact::{paths, series},
    count, render,
    storage::digest,
};
use std::collections::BTreeMap;

fn expand_paths(text: &str) -> String {
    let (legend, body) = text.split_once("\n--\n").expect("legend separator");
    let mut expanded = body.to_owned();
    for row in legend.lines() {
        let (key, encoded) = row.split_once(" = ").unwrap();
        let value: String = serde_json::from_str(encoded).unwrap();
        assert_eq!(key.len(), 3);
        assert!(expanded.contains(key));
        expanded = expanded.replace(key, &value);
    }
    expanded
}

fn expand_series(text: &str) -> String {
    let mut result = String::new();
    let mut lines = text.split_inclusive('\n');
    while let Some(header) = lines.next() {
        if !header.starts_with('[') || !header.contains(" lines · #") || !header.ends_with("]\n") {
            result.push_str(header);
            continue;
        }
        let mut fields = header[1..header.len() - 2].split(" · ");
        let n = fields
            .next()
            .unwrap()
            .strip_suffix(" lines")
            .unwrap()
            .parse::<i64>()
            .unwrap();
        let mut rule = BTreeMap::new();
        for f in fields {
            let (placeholder, desc) = f.split_once('=').unwrap();
            let (range, step) = desc.split_once(" step ").unwrap();
            let step = step.parse::<i64>().unwrap();
            assert_ne!(step, 0);
            let (a, b) = range.split_once("..").unwrap();
            let x = a.parse::<i64>().unwrap();
            assert_eq!(x + (n - 1) * step, b.parse::<i64>().unwrap());
            let width = if a.trim_start_matches('-').starts_with('0') && a.len() > 1 {
                a.len()
            } else {
                0
            };
            rule.insert(placeholder, (x, step, width));
        }
        let line = lines.next().unwrap();
        for i in 0..n {
            let mut part = line.to_owned();
            // Substitute longer placeholder names first (e.g. #10 before #1).
            let mut sorted = rule.iter().collect::<Vec<_>>();
            sorted.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
            for (p, &(x, step, width)) in sorted {
                assert!(part.contains(p));
                part = part.replace(p, &format!("{:0width$}", x + i * step));
            }
            result.push_str(&part);
        }
    }
    result
}

#[test]
fn nested_paths_round_trip_and_keep_diagnostics() {
    let p = "/opt/example/sample-repository/rendering/client/branches/src/";
    let q = "https://example.org/products/search/страницы/документы/";
    let mut s = format!("do not replace @A/ marker\nWARN {p}file missing\n");
    for i in 0..90 {
        s.push_str(&format!(
            "{i}: {p}session{i}.log contains {q}item{i}.txt\r\n"
        ));
    }
    s.push_str("last line · without LF");
    let body = paths(&s).unwrap();
    assert!(body.contains(&format!("WARN {p}file missing")));
    assert!(!body.starts_with("@A/"));
    assert_eq!(expand_paths(&body), s);
    assert_eq!(paths(&s).as_ref(), Some(&body));
    let view = render::render(&s, &digest(&s), &[], b"", &Options::default());
    assert!(view.shown < view.source / 2);
    assert_eq!(view.shown, count(&view.text));
}

#[test]
fn avoid_reserved_aliases_and_tiny_paths() {
    assert!(paths(&"/bin/sh\n".repeat(150)).is_none());
    let p = "/long-enough/for/a/common/directory/to-be-worth-hiding/";
    let s = format!("@A/ @B/ @C/ @D/ @E/ @F/ @G/ @H/\n{}", p.repeat(30));
    assert!(paths(&s).is_none());
    assert!(paths(&format!("ERROR with path {p}more\n").repeat(50)).is_none());
    assert!(paths(&"🗺️/⌛/x/".repeat(300)).is_none());
}

#[test]
fn sequences_preserve_spelling_breaks_and_last_line() {
    let mut s = String::from("header\nnot a template #1\n");
    for i in 0..260_i64 {
        if i == 42 {
            s.push_str("Ошибка: 42 on worker 9\n");
        }
        let seq = if i == 154 { 99999 } else { i * 7 };
        s.push_str(&format!(
            "batch={i:05} constant=07 Δ={} offset={seq} region=0xFF\r\n",
            300 - i * 5
        ));
    }
    s.push_str("batch=00260 constant=07 Δ=-1000 offset=1820 region=0xFF");
    let v = series(&s).unwrap();
    assert!(v.contains("Ошибка: 42 on worker 9") && v.contains("offset=99999"));
    assert!(v.contains("step -5") && v.contains("step +7"));
    assert_eq!(expand_series(&v), s);
    assert!(count(&v) * 8 < count(&s));
}

#[test]
fn no_rounding_or_false_constant_runs() {
    for s in [
        (0..100)
            .map(|i| format!("this row contains a floating point measurement {i}.00 m/s\n"))
            .collect::<String>(),
        (0..50)
            .map(|i| {
                format!("ids are bigger than arbitrary precision 88888888888888888888888{i}\n")
            })
            .collect(),
        (0..50).map(|i| format!("failed job {i}\n")).collect(),
        (0..50)
            .map(|i| format!("abbreviated # item {i}\n"))
            .collect(),
        (0..50).map(|i| format!("explicit sign +{i}\n")).collect(),
        (0..50)
            .map(|i| format!("constant {} value\n", i % 2))
            .collect(),
    ] {
        assert!(series(&s).is_none(), "{s}");
    }
}

#[test]
fn arithmetic_runs_are_exact_at_width_and_sign_transitions() {
    for (start, step) in [
        (-94, 1),
        (-1, 1),
        (90, 13),
        (99, -6),
        (0, 17),
        (-50001, 811),
        (201, -77),
    ] {
        for width in [0, 2, 4, 8] {
            let s = (0..180_i64)
                .map(|i| {
                    format!(
                        "🎯 value={:0width$} stage:{i} type=compiled part=03.00\n",
                        start + i * step
                    )
                })
                .collect::<String>();
            let v = series(&s).unwrap();
            assert_eq!(expand_series(&v), s);
        }
    }
}
