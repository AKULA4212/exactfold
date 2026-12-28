//! Independently expand the displayed templates without a snapshot.
#[allow(dead_code)]
mod support;
use exactfold::{count, json, storage::digest};
use std::collections::BTreeMap;
use support::Sandbox;

fn templates(s: &str) -> Option<String> {
    let mut found = None;
    json::candidates(s, |kind, v| {
        if kind == "JSONL templates" {
            found = Some(v)
        }
    });
    found
}

// serde_json finds the end of each value. Append the original spelling, not
// a reserialization of the decoded number or string.
fn fill(pattern: &str, mut list: &str) -> String {
    list = list.strip_prefix('[').unwrap();
    let (mut quote, mut escape) = (false, false);
    let mut out = String::new();
    let mut slots = 0;
    for ch in pattern.chars() {
        match ch {
            _ if escape => escape = false,
            '\\' if quote => escape = true,
            '"' => quote = !quote,
            '?' if !quote => {
                if slots != 0 {
                    list = list.strip_prefix(',').unwrap();
                }
                let mut values =
                    serde_json::Deserializer::from_str(list).into_iter::<serde_json::Value>();
                let value = values.next().unwrap().unwrap();
                assert!(!value.is_object() && !value.is_array());
                let n = values.byte_offset();
                out.push_str(&list[..n]);
                list = &list[n..];
                slots += 1;
                continue;
            }
            _ => {}
        }
        out.push(ch);
    }
    assert!((1..=16).contains(&slots));
    assert_eq!(list, "]");
    out
}

fn expand(body: &str) -> String {
    let (legend, body) = body.split_once("\n--\n").unwrap();
    let mut forms = BTreeMap::new();
    let mut lines = legend.lines();
    assert!(lines.next().unwrap().contains("bare ?"));
    for line in lines {
        let (key, pattern) = line.split_once(' ').unwrap();
        assert_eq!(key.len(), 1);
        assert!(forms.insert(key, pattern).is_none());
    }
    assert!((1..=6).contains(&forms.len()));
    let mut restored = String::new();
    for row in body.split_inclusive('\n') {
        let end = if row.ends_with("\r\n") {
            "\r\n"
        } else if row.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let raw = row.strip_suffix(end).unwrap();
        if let Some((key, list)) = raw.split_once(' ')
            && let Some(pattern) = forms.get(key)
        {
            restored.push_str(&fill(pattern, list));
            restored.push_str(end);
        } else {
            restored.push_str(row);
        }
    }
    restored
}

fn events(n: usize) -> String {
    let mut lines = String::new();
    for i in 0..n {
        let tag = if i % 3 == 0 {
            r#""A?\"""#
        } else {
            r#""\u0041?\"""#
        };
        let num = ["-0", "0.1200", "1.20e-3", "4E+10"][i % 4];
        let value = match i % 5 {
            0 => "false",
            1 => "null",
            2 => "true",
            3 => r#""?""#,
            _ => "38",
        };
        let row = if i % 4 == 0 {
            format!(
                r#"{{"type":"partial?","data":{{"chunk":{{"position":{i},"value":{num}}},"label":{tag},"flag":{value}}}}}"#
            )
        } else {
            format!(
                r#"{{"type":"record", "data":{{"origin":{{"text":"λ🦀\n?"}},"payload":[{{"key?":{tag},"n":{i},"v":{num},"ok":{value}}}]}}}}"#
            )
        };
        lines.push_str(&row);
        if i + 1 < n {
            lines.push_str(if i % 2 == 0 { "\r\n" } else { "\n" });
        }
    }
    lines
}

#[test]
fn nested_mixed_layouts_preserve_literal_spelling_and_terminators() {
    let original = events(128);
    for ending in ["", "\n", "\r\n"] {
        let data = original.clone() + ending;
        let view = templates(&data).unwrap();
        assert!(view.contains("\nB "));
        assert_eq!(expand(&view), data);
        assert_eq!(templates(&data).unwrap(), view);
    }
}

#[test]
fn decisive_messages_and_uncommon_records_stay_literal() {
    let mut s = events(60);
    let unusual = r#"{"type":"warning","message":"error: expected -05, got +07"}"#;
    let unique = r#"{"short":2,"unique":"one-off"}"#;
    let last = r#"{"event":"status","exit":1}"#;
    s += &format!("\n{unusual}\n{unique}\n{last}");
    let out = templates(&s).unwrap();
    for exact in [unusual, unique, last] {
        assert!(out.contains(exact));
    }
    assert_eq!(expand(&out), s);
    let err = r#"{"type":"record", "data":{"origin":{"text":"λ🦀\n?"},"payload":[{"key?":"error: wrong tag","n":15,"v":-0,"ok":false}]}}"#;
    s += "\n";
    s += err;
    let out = templates(&s).unwrap();
    assert!(out.ends_with(err));
    assert_eq!(expand(&out), s);
}

#[test]
fn all_records_must_be_valid_objects() {
    let s = events(64);
    for suffix in [
        r#"{"a":1,"\u0061":2}"#,
        r#"{"a":"\uD800"}"#,
        r#"{"x":1e}"#,
        "[]",
        "--",
        "A [1,2]",
        "null",
        "  ",
        "{",
        "{ } trailing",
    ] {
        assert!(templates(&format!("{s}\n{suffix}")).is_none(), "{suffix}");
    }
    assert!(templates(&format!("\n{s}")).is_none());
}

#[test]
fn wide_and_rare_shapes_remain_intact_and_selection_is_deterministic() {
    use std::fmt::Write as _;
    let mut s = String::new();
    for j in 0..16 {
        for i in 0..11 {
            writeln!(s,r#"{{"event":"build","inner":{{"group_{i:02}":{{"duration":{j},"step":"setup"}}}}}}"#).unwrap();
        }
    }
    let wide = format!("{{\"items\":[{}]}}", vec!["12345"; 80].join(","));
    for _ in 0..15 {
        writeln!(s, "{wide}").unwrap();
    }
    let out = templates(&s).unwrap();
    assert!(out.contains("\nF ") && !out.contains("\nG "));
    assert_eq!(out.matches(&wide).count(), 15);
    assert_eq!(expand(&out), s);
    for _ in 0..8 {
        assert_eq!(templates(&s).unwrap(), out);
    }
}

#[test]
fn cli_charges_headers_and_supports_exact_get() {
    let tmp = Sandbox::new();
    let s = events(280);
    let key = digest(&s);
    let plain = tmp.ok(&["--independent"], &s);
    assert!(plain.starts_with("[JSONL templates · "));
    assert!(plain.contains(&format!("exactfold get {key}]")));
    assert_eq!(expand(plain.split_once('\n').unwrap().1), s);
    assert!(count(&plain) < count(&s));
    assert_eq!(
        tmp.ledger()["totals"]["ordinary_filter_delta"],
        count(&s) - count(&plain)
    );
    for n in [80, 400, count(&plain) - 1, count(&plain)] {
        let shown = tmp.ok(&["--independent", "-b", &n.to_string()], &s);
        assert!(count(&shown) <= n);
        if n == count(&plain) {
            assert_eq!(shown, plain);
        }
        assert_eq!(tmp.ok(&["get", &key], ""), s);
    }
}

#[test]
fn punctuation_in_scalars_and_mixed_shapes_round_trip() {
    use std::fmt::Write as _;
    let scalars = [
        r#""literal?""#,
        r#""?\\\"?""#,
        r#""[:?],\n--\nA [?""#,
        r#""\uD83C\uDF0D""#,
        r#""\\?""#,
        r#""\u0000""#,
        r#""A [null,?]""#,
        "true",
        "false",
        "null",
        "-0",
        "0.1200",
        "1E+3",
        "-3.20e-107",
        r#""☃𐀀?""#,
        r#""\u003f""#,
    ];
    let mut state = 38_u32;
    let mut random = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize
    };
    for trial in 0..96 {
        let n = 1 + trial % 9;
        let mut raw = String::new();
        for row in 0..84 {
            if row != 0 {
                raw.push_str(if random() % 2 == 0 { "\r\n" } else { "\n" });
            }
            let k = (row * 5) % n;
            let gap = ["", " ", "  ", "\t"][k % 4];
            write!(
                raw,
                r#"{{"shape{k}?":"\u003f","meta":{{"n":{row},"?\"\\":"keep?"}},"items":["#
            )
            .unwrap();
            for i in 0..k + 2 {
                if i != 0 {
                    raw.push(',');
                    raw.push_str(gap);
                }
                raw.push_str(scalars[random() % scalars.len()]);
            }
            raw.push_str("]}");
        }
        raw.push_str(["", "\n", "\r\n"][trial % 3]);
        let out = templates(&raw).unwrap();
        assert_eq!(expand(&out), raw);
    }
}

#[test]
fn escaped_or_anchored_diagnostics_stay_with_their_jsonl_record() {
    let dir = Sandbox::new();
    for message in [
        r"task output\nFATAL: no config",
        r"\u001b[33mwarning\u001b[0m: check results",
        r"\u041e\u0428\u0418\u0411\u041a\u0410: no config",
        r"process exited with code 7",
        r"not ok 2 - missing owner",
        r"work\rnpm ERR! path /tmp/missing",
    ] {
        let row = |msg: &str, n: usize| {
            format!(r#"{{"event":"compiler-message","message":{{"detail":"{msg}","index":{n}}}}}"#)
        };
        let mut source = String::new();
        let mut exact = Vec::new();
        for n in 0..72 {
            let item = if n % 5 == 1 {
                let v = row(message, n);
                exact.push(v.clone());
                v
            } else {
                row("normal activity in the current group", n)
            };
            source.push_str(&item);
            source.push('\n');
        }
        let template = templates(&source).unwrap();
        assert_eq!(expand(&template), source);
        let mut tables = 0;
        json::candidates(&source, |_, body| {
            tables += 1;
            for expected in &exact {
                assert!(body.lines().any(|line| line == expected), "{expected}");
            }
        });
        assert!(tables >= 2);
        let out = dir.ok(&["--independent"], &source);
        assert!(count(&out) < count(&source));
        for expected in &exact {
            assert!(out.lines().any(|line| line == expected), "{expected}");
        }
        assert_eq!(dir.ok(&["get", &digest(&source)], ""), source);
        let only = exact.join("\n");
        assert!(templates(&only).is_none());
        assert_eq!(dir.ok(&["--independent"], &only), only);
    }
}

#[test]
fn repeated_diagnostics_are_not_fixed_columns_in_arrays() {
    let rows = (0..20)
        .map(|n| format!(r#"{{"id":{n},"body":{{"message":"job\nFATAL: no config"}},"group":"long common envelope"}}"#))
        .collect::<Vec<_>>();
    let src = format!("[{}]", rows.join(","));
    let mut fixed = false;
    json::candidates(&src, |_, body| {
        assert_eq!(body.matches("FATAL: no config").count(), rows.len());
        fixed |= body.contains("fixed per row");
    });
    assert!(fixed);
}

#[test]
fn fixed_columns_cannot_hide_the_original_member_order() {
    fn view(rows: &[String], lines: bool) -> String {
        let src = if lines {
            rows.join("\n")
        } else {
            format!("[{}]", rows.join(","))
        };
        let mut fixed = String::new();
        json::candidates(&src, |_, body| {
            if body.starts_with("fixed per row ") {
                fixed = body;
            }
        });
        assert!(!fixed.is_empty());
        fixed
    }
    let a = r#""a":"long repeated a""#;
    let b = r#""b":"long repeated b""#;
    let mut unique = std::collections::BTreeSet::new();
    for positions in [[1, 2], [1, 3], [1, 4], [2, 3], [2, 4], [3, 4]] {
        let rows = (0..12)
            .map(|n| {
                let mut fields = vec![format!("\"number\":{n}"), format!("\"more\":{}", n * 2)];
                for (p, value) in positions.into_iter().zip([a, b]) {
                    fields.insert(p - 1, value.to_owned());
                }
                format!("{{{}}}", fields.join(","))
            })
            .collect::<Vec<_>>();
        let got = view(&rows, false);
        assert_eq!(got, view(&rows, true));
        let order = if positions == [1, 2] {
            String::new()
        } else {
            format!("fixed positions (1-based) {positions:?}\n")
        };
        let expected = format!("fixed per row {{{a},{b}}}\n{order}columns [\"number\",\"more\"]\n");
        assert!(got.starts_with(&expected));
        assert!(unique.insert(got));
    }
}
