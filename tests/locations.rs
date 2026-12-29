//! Independently expand the emitted rows, without consulting the snapshot.
#[allow(dead_code)]
mod support;
use exactfold::{budget::Options, count, input, locations, render, storage::digest};
use regex::Regex;
use std::fmt::Write as _;
use std::sync::LazyLock;

fn expand(display: &str) -> String {
    static NUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:\x1b\[[\d;:]*m)*[0-9]+(?:\x1b\[[\d;:]*m)*:").unwrap());
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^((?:\x1b\[[\d;:]*m)*(?:HEAD:)?(?:[A-Za-z]:[\\/])?",
            r"[^:\x1b]+(?:\x1b\[[\d;:]*m)*:)(?:\x1b\[[\d;:]*m)*[0-9]+",
            r"(?:\x1b\[[\d;:]*m)*:"
        ))
        .unwrap()
    });
    let mut path = None;
    let mut out = String::new();
    let mut group = 0;
    for line in display.split_inclusive('\n') {
        if NUM.is_match(line) {
            assert!(group < 16);
            out.push_str(path.unwrap());
            group += 1;
        } else {
            path = FILE.captures(line).map(|c| c.get(1).unwrap().as_str());
            group = 1;
        }
        out.push_str(line);
    }
    out
}

fn hits(file: &str) -> String {
    (0..68)
        .map(|i| {
            format!(
                "{file}:{}:{}:  result = {} + {i}\r\n",
                i * 3 + 9,
                i % 32 + 1,
                i * 211
            )
        })
        .collect()
}

#[test]
fn keep_all_hits_in_order_with_bounds_columns_and_line_endings() {
    let source = format!(
        "results\n{}--\n{}{}{}{}",
        hits("src/a folder/файл.rs"),
        hits("C:\\src\\one\\module.ts"),
        hits("HEAD:examples/中文.rs"),
        hits("./test.sh"),
        "tail with no line break",
    );
    let compact = locations::fold(&source).unwrap();
    assert!(compact.contains("12:2:  result = 211 + 1\r\n"));
    assert_eq!(compact.lines().count(), source.lines().count());
    assert_eq!(expand(&compact), source);
    assert_eq!(locations::fold(&source).unwrap(), compact);
    assert!(count(&compact) < count(&source));
}

#[test]
fn avoid_collisions_and_crossing_different_paths_or_non_hits() {
    let block = hits("src/code/another-file.rs");
    for literal in [
        "19: literal",
        "0:only",
        "  19: indented",
        "\x1b[0m \t\x1b[1m 04: mixed",
        "\x1b[0m4\x1b[0m2: decorated digits",
        "\x1b[0m\x1b[32m42\x1b[0m:already numbered",
        "202603160000000:clock",
    ] {
        assert!(locations::fold(&format!("{block}{literal}\n")).is_none());
    }
    let source =
        format!("{block}src/first.rs:2:abc\nsrc/second.rs:3:abc\n--\nsrc/second.rs:4:abc\n{block}");
    let out = locations::fold(&source).unwrap();
    assert!(out.contains("src/first.rs:2:abc\nsrc/second.rs:3:abc\n--\nsrc/second.rs:4:abc"));
    assert_eq!(expand(&out), source);
    for one in [
        "http://host:90:payload",
        "time:01:07",
        "2026/12/14 17:05:29",
        "2026.12.12:05:23",
        "app/log.txt 09:56:30",
        "api/gateway.log 2026-03-16T10:42:21Z message",
        "app.log 2026-03-16t17:05:29",
        "+src/result.rs:2:added",
        "-src/result.rs:4:removed",
        "\x1b[32m+src/result.rs\x1b[m:\x1b[0m2:added",
        "log:34:plain",
        "file.rs:unlabelled",
        "abc.txt:1",
    ] {
        assert!(locations::fold(&(one.to_string() + "\n").repeat(60)).is_none());
    }
}

#[test]
fn launcher_diagnostics_keep_the_path_even_after_a_column_number() {
    let file = "logs/AT10";
    let first = format!("{file}:1:start\n");
    let mut diagnostics = String::new();
    for (n, payload) in [
        "npm ERR! path /tmp/missing",
        "7:not ok 2 - missing owner",
        "process exited with code 7",
        "3:make: *** [build] 2",
        "\x1b[32m8\x1b[0m:\x1b[31mCaused by:\x1b[m no config",
    ]
    .iter()
    .enumerate()
    {
        writeln!(diagnostics, "{file}:{}:{payload}", n + 2).unwrap();
    }
    let source = format!("{first}{diagnostics}{file}:7:tail\n");
    let compact = locations::fold(&source).unwrap();
    assert_eq!(compact, format!("{first}{diagnostics}7:tail\n"));
    assert_eq!(expand(&compact), source);
}

#[test]
fn colors_only_move_as_a_complete_path_and_repeated_diagnostics_stay_literal() {
    let mut source = String::new();
    let colored = "\x1b[0m\x1b[38:2:100:100:255mexamples/location/彩色.rs\x1b[0m:";
    for n in 1..=44 {
        writeln!(
            source,
            "{colored}\x1b[0m\x1b[32m{n}\x1b[0m: {n} \x1b[31mred\x1b[m"
        )
        .unwrap();
    }
    let git = "\x1b[35mHEAD:src/cmd.rs\x1b[m\x1b[36m:\x1b[m\x1b[32m";
    for n in 1..=4 {
        writeln!(source, "{git}{n}\x1b[m\x1b[36m:\x1b[m result {n}").unwrap();
    }
    let diag = format!("{colored}\x1b[0m\x1b[32m45\x1b[0m: ER\x1b[33mROR\x1b[0m at line 45\n");
    source.push_str(&diag);
    let warning = "src/file.rs:9:warning: conversion\n";
    source.push_str(warning);
    source.push_str(warning);
    input::validate(&source).unwrap();
    let out = locations::fold(&source).unwrap();
    assert!(out.contains("\n\x1b[0m\x1b[32m2\x1b[0m: 2 \x1b[31mred\x1b[m"));
    assert!(out.contains("\n\x1b[m\x1b[32m4\x1b[m\x1b[36m:\x1b[m result 4\n"));
    assert!(out.contains(&diag));
    assert_eq!(out.matches(warning).count(), 2);
    assert_eq!(expand(&out), source);
    input::validate(&out).unwrap();
    // Unbalanced attributes could change the appearance of later matches.
    assert!(locations::fold(&hits("\x1b[31mfile.rs")).is_none());
}

#[test]
fn long_payloads_force_another_visible_anchor() {
    let file = "src/abc/search/output.js";
    let origin = format!(
        "{}{}:91:{}\n{}:92:last",
        hits(file),
        file,
        "item ".repeat(1200),
        file
    );
    let out = locations::fold(&origin).unwrap();
    assert!(out.ends_with("\nsrc/abc/search/output.js:92:last"));
    assert_eq!(expand(&out), origin);
}

#[test]
fn every_selected_view_fits_with_its_legend_and_recovery_id() {
    let source = (0..60)
        .map(|i| {
            format!(
                "library/tools/analysis/étudier-{}.rs:{}:{}\n",
                i / 3,
                i + 8,
                digest(format!("example {i}").as_bytes())
            )
        })
        .collect::<String>();
    let id = digest(&source);
    let v = render::bounded(&source, &id, &[], b"", Options::default()).unwrap();
    assert_eq!(v.mode, "locations");
    let tmp = support::Sandbox::new();
    assert_eq!(tmp.ok(&["--independent"], &source), v.text);
    assert_eq!(
        tmp.ledger()["totals"]["ordinary_filter_delta"],
        count(&source) - v.shown
    );
    assert_eq!(v.shown, count(&v.text));
    assert_eq!(expand(v.text.split_once('\n').unwrap().1), source);
    assert!(v.text.contains(&format!("exactfold get {id}]")));
    for cap in [v.shown, v.shown - 1, 240, 100] {
        let small = render::bounded(
            &source,
            &id,
            &[],
            b"",
            Options {
                view_budget: Some(cap),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(small.shown, count(&small.text));
        assert!(small.shown <= cap);
        if small.mode == "locations" {
            assert_eq!(expand(small.text.split_once('\n').unwrap().1), source);
        }
    }
}

#[test]
fn the_generic_prefix_never_splits_a_color_parameter() {
    use exactfold::text;
    let s = (0..20)
        .map(|n| format!("repeated label \x1b[38:2:1:{n}:60mvalue {n}\x1b[m\n"))
        .collect::<String>();
    input::validate(&s).unwrap();
    assert!(text::prefixes(&s).is_none());
}

#[test]
fn colored_prefix_needs_a_complete_reset_on_every_tail() {
    use exactfold::text;
    let good = (0..60)
        .map(|n| format!("\x1b[35msrc/view/context.rs\x1b[m:\x1b[0m\x1b[32m{n}\x1b[m:unique-{n}\n"))
        .collect::<String>();
    let v = text::prefixes(&good).unwrap();
    input::validate(&v).unwrap();
    assert!(v.contains("next 60 lines") && v.contains("\n\x1b[0m\x1b[32m59\x1b[m:unique-59\n"));
    let unsafe_tail = good.replace("\x1b[0m", "");
    assert!(text::prefixes(&unsafe_tail).is_none());
}

#[test]
fn short_history_hints_are_plain_even_when_the_cut_would_split_a_color_code() {
    use exactfold::repeat;
    for n in 0..=23 {
        let start = "界".repeat(n);
        let source = format!(
            "leading line\n{start}\x1b[38:2:100:100:255m{}\x1b[0m\nlast line\n",
            "abcdefghijklmnopqrstuvwxyz 0123456789 ".repeat(20)
        );
        input::validate(&source).unwrap();
        let past = repeat::visible(&source, "raw", &source, b"example");
        let body = repeat::fold(&source, &[past], b"example").unwrap();
        assert!(!body.contains('\x1b'));
        input::validate(&body).unwrap();
        let expected = format!("{start}abcdefghijklmnopqrstuvwxyz");
        let hint: String = expected.chars().take(22).collect();
        assert!(body.contains(&format!("identical to recent output · {hint}…]")));
    }
}

fn repeated_hits() -> String {
    let files = [
        "src/a folder/файл.rs",
        r"C:\src\nested\view.ts",
        "HEAD:src/command/parse.js",
    ];
    let mut s = String::new();
    for i in 0..90 {
        let file = files[i / 10 % files.len()];
        let value = match i % 23 {
            1 => "npm ERR! request aborted",
            2 => "error: request failed",
            3 => "not ok 2 - missing owner",
            4 => "@B",
            _ if i % 2 == 0 => "\treturn format!(\"λ-終:{}:{}\", x, y); // trailing  ",
            _ => "existing @A -- marker and a rounded value -.025E+04",
        };
        let ending = if i == 89 {
            ""
        } else if i % 2 == 0 {
            "\n"
        } else {
            "\r\n"
        };
        write!(s, "{file}:{}:{}:{value}{ending}", i + 1, i % 12 + 1).unwrap();
    }
    s
}

fn directory_list() -> String {
    (0..90)
        .map(|i| {
            let ending = if i == 89 {
                ""
            } else if i % 2 == 0 {
                "\n"
            } else {
                "\r\n"
            };
            format!(
                "project/lib/dir-{}/handlers/{}_{i:02}.rs{ending}",
                i / 3,
                char::from(b'a' + (i % 26) as u8)
            )
        })
        .collect()
}

#[test]
fn hit_legend_reconstructs_each_address_and_excludes_literal_labels() {
    let source = repeated_hits();
    let id = digest(&source);
    let view = render::render(&source, &id, &[], b"", &Options::default());
    assert_eq!(view.mode, "hits");
    let (legend, body) = view
        .text
        .split_once('\n')
        .unwrap()
        .1
        .split_once("\n--\n")
        .unwrap();
    assert!(legend.starts_with("@C = "));
    let mut restored = body.to_owned();
    for row in legend.lines() {
        let (key, quoted) = row.split_once(" = ").unwrap();
        assert_eq!(key.len(), 2);
        assert!(key.starts_with('@') && !source.contains(key));
        assert!(body.matches(key).count() >= 2);
        let value: String = serde_json::from_str(quoted).unwrap();
        restored = restored.replace(key, &value);
    }
    assert_eq!(expand(&restored), source);
    for line in source.split_inclusive('\n').filter(|line| {
        line.contains("npm ERR!") || line.contains("error:") || line.contains("not ok ")
    }) {
        assert!(body.contains(line));
    }
    assert_eq!(
        view.text,
        render::render(&source, &id, &[], b"", &Options::default()).text
    );
}

#[test]
fn file_list_reuses_only_the_previous_directory() {
    let source = directory_list();
    let view = render::render(&source, &digest(&source), &[], b"", &Options::default());
    assert_eq!(view.mode, "directories");
    let mut last = "";
    let mut depth = 0;
    let mut restored = String::new();
    for row in view.text.split_once('\n').unwrap().1.split_inclusive('\n') {
        if let Some(name) = row.strip_prefix("=/") {
            assert!(!last.is_empty() && depth < 16 && !name.contains('/'));
            restored.push_str(last);
            restored.push_str(name);
            depth += 1;
        } else {
            last = &row[..row.rfind('/').map_or(0, |i| i + 1)];
            depth = 1;
            restored.push_str(row);
        }
    }
    assert_eq!(restored, source);
}

#[test]
fn full_search_views_charge_the_legend_and_never_issue_a_preview_receipt() {
    for s in [repeated_hits(), directory_list()] {
        let tmp = support::Sandbox::new();
        let id = digest(&s);
        let out = tmp.ok(&["--independent"], &s);
        assert!(out.starts_with("[hits ") || out.starts_with("[directories "));
        assert_eq!(
            tmp.ledger()["totals"]["ordinary_filter_delta"],
            count(&s) - count(&out)
        );
        assert_eq!(tmp.ok(&["get", &id], ""), s);
        let cap = count(&s).to_string();
        assert_eq!(tmp.ok(&["--independent", "-b", &cap], &s), out);
        tmp.bad(&["get", &id, "--after-preview", &cap], b"");
        let preview = tmp.ok(&["--independent", "-b", "180"], &s);
        assert!(preview.starts_with("[preview ") && count(&preview) <= 180);
        let rest = tmp.ok(&["get", &id, "--after-preview", "180"], "");
        assert!(rest.starts_with("[rest ") || rest.starts_with("[full]"));
        assert_eq!(tmp.ok(&["get", &id], ""), s);
    }
}
