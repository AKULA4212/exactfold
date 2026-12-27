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
