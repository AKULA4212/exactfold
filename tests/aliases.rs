//! Decode the display itself without consulting the snapshot database.
use exactfold::{aliases::phrases, budget::Options, count, render, storage::digest};

fn decode(body: &str, source: &str) -> String {
    let (legend, text) = body.split_once("--\n").unwrap();
    let mut keys = Vec::new();
    let mut decoded = text.to_owned();
    for row in legend.lines() {
        let (key, quoted) = row.split_once(" = ").unwrap();
        assert_eq!(key.chars().count(), 1);
        assert!("◆●▲■★※◎△□◇".contains(key) && !source.contains(key));
        assert!(!keys.contains(&key) && text.matches(key).count() >= 2);
        let value: String = serde_json::from_str(quoted).unwrap();
        assert!(!value.contains('\n') && source.contains(&value));
        decoded = decoded.replace(key, &value);
        keys.push(key);
    }
    assert!((1..=6).contains(&keys.len()));
    decoded
}

#[test]
fn keep_diagnostics_and_real_bracketed_text_untouched() {
    let phrase = "jobs will finish in the background after the specified interval";
    let mut s = format!("already present [A][B]◆●\r\n--\nERROR {phrase} at the first worker\n");
    for i in 0..52 {
        let name = if i % 3 == 0 { "agent" } else { "service" };
        s.push_str(&format!("{name}{i} {phrase} for user group {i}.\r\n"));
    }
    let failure = format!("sh: {phrase}: command not found\n");
    s.push_str(&failure);
    s.push_str(&format!("without final LF {phrase}"));
    let body = phrases(&s).unwrap();
    assert!(body.starts_with("▲ ="));
    assert!(body.contains(&format!("ERROR {phrase} at the first worker\n")));
    assert!(body.contains(&failure));
    assert_eq!(decode(&body, &s), s);
    let view = render::render(&s, &digest(&s), &[], b"", &Options::default());
    assert_eq!(view.mode, "aliases");
    assert_eq!(view.shown, count(&view.text));
    assert!(view.shown * 10 < view.source * 9 && view.source - view.shown >= 36);
}

#[test]
fn no_free_names_or_ansi_disables_the_view() {
    let source = "a repeated sentence with several words and enough bytes to be used\n".repeat(90);
    assert!(phrases(&source).is_some());
    for first in ["◆●▲■★※◎△□◇", "\x1b[34mblue\x1b[m"] {
        assert!(phrases(&(first.to_owned() + "\n" + &source)).is_none());
    }
}

#[test]
fn unicode_boundaries_and_escaped_legend_round_trip() {
    let mut s = String::new();
    for i in 0..96 {
        let mode = if i % 2 == 0 { "☑" } else { "☂" };
        s.push_str(&format!("row{i} слово «индекс» 機械\u{2028} \"unit-test\" 0123456789-abcdefgh{mode} release {i} end \\text \n"));
    }
    let body = phrases(&s).unwrap();
    assert_eq!(decode(&body, &s), s);
    assert_eq!(phrases(&s), Some(body));
}

#[test]
fn mixed_phrases_are_unambiguous_and_deterministic() {
    let choices = [
        "🌏 🌞 👩‍💻 👍 🐧 coding in Rust for the first time",
        "the given file path was found in the filesystem",
        "задача выполнена, всё готово к запуску",
        "the given file path was found in the web cache",
        "src/components/telemetry/utils/update.rs",
        "Ǣ∮漢字/🐴:многоязычный текст «пример»",
        "[B] = \"existing quoted row\"",
        "▲ ◆ already used ※ ◎",
        "0123456789abcdefZ123456789",
        "0123456789abcdefŻ123456789",
        "abcdef漢字🙂🙂…utf8…",
        " \tindented log message : \t [D]",
    ];
    let mut seed = 0x9a36_e7d5_u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed as usize
    };
    let mut compact = 0;
    for _ in 0..125 {
        let mut s = String::new();
        for i in 0..25 + rand() % 80 {
            let item = choices[rand() % choices.len()];
            let suffix = choices[rand() % choices.len()];
            let sep = ["\n", "\r\n", "   ", "\t", "--\n", "\n\n"][rand() % 6];
            s.push_str(&format!("worker {i} {item} {} {suffix}{sep}", rand() % 17));
        }
        if let Some(v) = phrases(&s) {
            assert_eq!(decode(&v, &s), s);
            assert_eq!(phrases(&s), Some(v));
            compact += 1;
        }
    }
    assert!(compact > 100);
}

#[test]
fn no_substitutions_inside_snake_case_or_separated_diagnostics() {
    let repeated = "request_timeout_ms";
    let tail = "a repeatedly returned sentence about the connection pool";
    let mut source = String::new();
    for i in 0..50 {
        source.push_str(&format!("worker_{repeated}_{i:02} {tail} {i}\n"));
    }
    source.push_str(&format!("FAILED: {tail} (5)\n"));
    let view = phrases(&source).unwrap();
    let payload = view.split_once("--\n").unwrap().1;
    for i in 0..50 {
        assert!(payload.contains(&format!("worker_{repeated}_{i:02}")));
    }
    assert!(payload.contains(&format!("FAILED: {tail} (5)\n")));
    assert_eq!(decode(&view, &source), source);
}

#[test]
fn keep_different_decimals_and_dotted_versions_intact() {
    let mut source = String::new();
    for i in 100..172 {
        source.push_str(&format!(
            "worker_{i} measured conversion at daily close 1287654.{i} / 4819372,{i} via 6.10.24.{i}\n"
        ));
    }
    let display = phrases(&source).unwrap();
    let (_, body) = display.split_once("--\n").unwrap();
    for i in 100..172 {
        for value in [
            format!("1287654.{i}"),
            format!("4819372,{i}"),
            format!("6.10.24.{i}"),
        ] {
            assert!(body.contains(&value), "{value}");
        }
    }
    assert_eq!(decode(&display, &source), source);
}

#[test]
fn a_repeated_numeric_date_can_have_a_legend_but_failures_stay_literal() {
    let mut source = "2026-03-16 12:45:00 warning: check inputs\n".to_owned();
    for i in 100..190 {
        source.push_str(&format!("{i} 2026-03-16 12:45:00 {}\n", i * 191));
    }
    let display = phrases(&source).unwrap();
    assert!(display.contains("2026-03-16 12:45:00 warning: check inputs\n"));
    assert_eq!(decode(&display, &source), source);
}

#[test]
fn compact_json_strings_have_a_self_contained_reversible_view() {
    let data: Vec<_> = (0..100)
        .map(|i| {
            format!(
                "item {i} from the original catalogue of uploaded documents, batch {}",
                i * 91
            )
        })
        .collect();
    let s = serde_json::to_string(&data).unwrap();
    let v = render::render(&s, &digest(&s), &[], b"", &Options::default());
    assert_eq!(v.mode, "aliases");
    let display = v.text.split_once('\n').unwrap().1;
    assert_eq!(decode(display, &s), s);
    assert_eq!(count(&v.text), v.shown);
    assert!(v.shown * 10 <= v.source * 9);
}

#[test]
fn keep_column_separators_next_to_a_word_or_number() {
    let source = (0..60)
        .map(|i| {
            format!(
                "{} row {i}: station {}, scheduled item {}\n",
                char::from(b'A' + (i % 26) as u8),
                i * 13,
                i * 7
            )
        })
        .collect::<String>();
    if let Some(value) = phrases(&source) {
        assert_eq!(decode(&value, &source), source);
        for (i, line) in value.split_once("--\n").unwrap().1.lines().enumerate() {
            assert!(
                line.contains(&format!("{i}: ")) && line.contains(&format!("{}, ", i * 13)),
                "{line}"
            );
        }
    }
    let id = digest(&source);
    let view = render::render(&source, &id, &[], b"", &Options::default());
    // Saving a handful of tokens by hiding column labels isn't enough.
    assert_eq!(view.mode, "raw");
}

#[test]
fn signed_values_keep_their_signs_and_exponents_in_the_body() {
    let source = (100..175)
        .map(|n| {
            format!(
                "batch {n} calibrated measurement with baseline adjustment = -{n}.{n}e-{n} second reading +{n}E+{n} offset -.{n}ms\n"
            )
        })
        .collect::<String>();
    let view = phrases(&source).unwrap();
    let body = view.split_once("--\n").unwrap().1;
    for n in 100..175 {
        for literal in [
            format!("-{n}.{n}e-{n}"),
            format!("+{n}E+{n}"),
            format!("-.{n}ms"),
        ] {
            assert!(body.contains(&literal), "{literal}");
        }
    }
    assert_eq!(decode(&view, &source), source);
}

#[test]
fn keep_leading_decimal_marks_and_spaced_signs_in_the_body() {
    for mark in [
        ".",
        " ,",
        " -.",
        "+,",
        " -,",
        "−.",
        " −,",
        "− ",
        "- .",
        "+\u{a0}",
        "−\u{202f},",
    ] {
        let source = (100..145)
            .map(|n| format!(
                "device_{n} calibrated offset for analogue voltage during operation ={mark}{n}mV\n"
            ))
            .collect::<String>();
        let view = phrases(&source).unwrap();
        let body = view.split_once("--\n").unwrap().1;
        for n in 100..145 {
            let literal = format!("{mark}{n}mV");
            assert!(body.contains(&literal), "{literal}");
        }
        assert_eq!(decode(&view, &source), source);
    }
}

#[test]
fn periodic_text_uses_long_disjoint_phrases_and_reproduces_the_tail() {
    for chunk in ["a/b/", "a ", "component/index/src/main/"] {
        let s = format!("{}extra", chunk.repeat(64 * 1024 / chunk.len()));
        let body = phrases(&s).unwrap();
        assert_eq!(decode(&body, &s), s);
        assert!(count(&body) * 4 < count(&s));
        assert_eq!(phrases(&s).as_ref(), Some(&body));
    }
}

#[test]
fn interleaved_templates_keep_rare_results_and_summary_intact() {
    let mut source = String::new();
    for i in 1..160 {
        let kind = match (7 * i) % 4 {
            0 => "dispatch to export destination",
            1 => "dispatch to import staging",
            2 => "dispatch to export staging",
            _ => "apply post-processing",
        };
        source.push_str(&format!(
            "worker{i} batch handler started operation {kind} for input {i}\n"
        ));
    }
    let failure =
        "FAILED: batch handler started operation dispatch to export staging for input 247\n";
    source.push_str(failure);
    source.push_str("159 passed, 1 failed in 0.12s\n");
    let body = phrases(&source).unwrap();
    assert!(body.contains(failure));
    assert!(body.ends_with("159 passed, 1 failed in 0.12s\n"));
    assert_eq!(decode(&body, &source), source);
    assert!(count(&body) * 2 < count(&source));
}

fn repeated_rows() -> (String, String) {
    let part = |verb: &str, n: usize, k: usize, m: usize| {
        (0..n).map(|i|{
        let first = char::from(b'A'+(i%26) as u8);
        format!("{first}{verb} {} from the complete request object before merging the returned results with earlier values\n",i*i*k%m)
    }).collect::<String>()
    };
    (part("parse", 25, 337, 1009), part("read", 30, 317, 827))
}

#[test]
fn literal_dictionary_reconstructs_complete_block_addresses_and_diagnostics() {
    let (a, b) = repeated_rows();
    let failure = "ERROR: keep the complete request object before merging the returned results with earlier values";
    for eol in ["\n", "\r\n"] {
        let source = format!("{a}{b}{a}{failure}").replace('\n', eol);
        let id = digest(&source);
        let folded = exactfold::repeat::fold(&source, &[], b"test").unwrap();
        let view = render::render(&source, &id, &[], b"test", &Options::default());
        assert_eq!(view.mode, "repeat+aliases");
        assert!(view.text.ends_with(failure));
        assert!(view.text.contains("[L56:80 = L1:25]\n"));
        assert_eq!(
            decode(view.text.split_once('\n').unwrap().1, &source),
            folded
        );
        assert!(view.shown < count(&folded) && view.shown < count(&phrases(&source).unwrap()));
        let fits = render::bounded(
            &source,
            &id,
            &[],
            b"test",
            Options {
                view_budget: Some(view.shown),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(fits.text, view.text);
        let small = render::bounded(
            &source,
            &id,
            &[],
            b"test",
            Options {
                view_budget: Some(view.shown - 1),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(small.shown < view.shown && small.text.contains(failure));
    }
}

#[test]
fn dictionary_cannot_rename_a_recent_hint_or_hide_a_literal_control_line() {
    for insertion in ["", "◆", "[L4 = L2]", "\x1b[34mtest\x1b[0m"] {
        let (a, b) = repeated_rows();
        let a = a.replace("Dparse", &format!("{insertion}Dparse"));
        let source = format!("{a}{b}");
        let prior = vec![exactfold::repeat::visible(&a, "raw", &a, b"test")];
        let id = digest(&source);
        let view = render::render(&source, &id, &prior, b"test", &Options::default());
        if insertion.is_empty() {
            assert_eq!(view.mode, "repeat+aliases");
            assert!(view.text.contains("[L2:24 identical to recent output]"));
            let folded = exactfold::repeat::fold(&source, &prior, b"test").unwrap();
            assert_eq!(
                decode(view.text.split_once('\n').unwrap().1, &source),
                folded
            );
        } else {
            assert_ne!(view.mode, "repeat+aliases");
        }
    }
}
