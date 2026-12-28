use exactfold::{
    budget::{self, Options},
    count, diff, input, json, python, render, repeat,
    storage::digest,
    text,
};

#[test]
fn ordinary_text_reference_counts() {
    // OpenAI tiktoken 0.14.0, o200k_base, encode_ordinary, no special tokens.
    for (s, n) in [
        ("", 0),
        ("\r\n\t", 2),
        ("<|endoftext|>", 7),
        ("Привет, мир!", 5),
        ("🚲猫👩‍💻", 8),
        ("I'm WE'VE let's", 5),
        (r#"{"id":123,"value":-0.00e+3}"#, 15),
        ("не удалось прочитать файл", 5),
        ("\u{200d}\u{301}\u{85}\u{2028}", 5),
        ("hello\nworld\n", 4),
        ("   A\r\n   b", 5),
    ] {
        assert_eq!(count(s), n, "{s:?}");
    }
    for (s, repeats, n) in [
        ("a", 8192, 1024),
        (" ", 4095, 33),
        ("ok", 2048, 2048),
        ("🦊", 300, 900),
        ("\r\n", 123, 31),
    ] {
        assert_eq!(count(&s.repeat(repeats)), n);
    }
}

#[test]
fn secret_markers_including_json_escapes() {
    for s in [
        "Bearer 0123456789abcdef",
        "-----BEGIN RSA PRIVATE KEY-----",
        "client-secret: test",
        "coOkie=abc",
        "paſſword=example",
        "apİ_Key=example",
        r#"{"\u0061piKey":"example"}"#,
        "access-token=test",
        "RefreshToken=example",
        "redis://user:example@local",
        "postgresql://user:example@local",
        "mongodb+srv://user:example@local",
        "Authorization: none",
        "secret: example",
    ] {
        assert!(input::validate(s).is_err());
    }
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "sk-"] {
        assert!(input::validate(&format!("{prefix}{}", "x".repeat(20))).is_err());
    }
    assert!(input::validate("https://example.invalid:8000/").is_ok());
}

#[test]
fn diagnostic_boundaries_and_offsets() {
    let prefix = "🙂 подсказка / ";
    for word in [
        "error",
        "ошибка",
        "предупреждение",
        "timeout",
        "HTTPError",
        "ModuleNotFoundError",
        "не удалось открыть",
        "TiMeD OuT",
        "FORBIDDEN",
        "AssertEqual",
        "failures",
        "устал: отказ",
    ] {
        let text = format!("{prefix}{word}");
        let at = text::critical(&text).unwrap();
        assert_eq!(
            at,
            if word.contains(':') {
                text.find("отказ").unwrap()
            } else {
                prefix.len()
            }
        );
    }
    for s in [
        "notimed out",
        "timed outside",
        "оши",
        "не удалосьнет",
        "no_panic_please",
        "except",
        "pass",
        "не  удалось",
    ] {
        assert_eq!(text::critical(s), None, "{s}");
    }
    assert_eq!(
        text::query_offset("ßфайл", &["файл".into()]),
        Some("ß".len())
    );
}

#[test]
fn ordinary_is_never_costlier() {
    let opts = Options::default();
    for n in 0..80 {
        let raw = (0..n)
            .map(|i| format!("worker at sample {} ready\n", i % 13))
            .collect::<String>();
        let view = render::render(&raw, &digest(&raw), &[], b"", &opts);
        assert!(view.shown <= view.source);
        assert_eq!(view.shown, count(&view.text));
        if view.mode != "raw" {
            assert!(
                view.source - view.shown >= 36 && (view.source - view.shown) * 10 >= view.source
            );
            assert!(view.text.contains(&digest(&raw)));
        }
    }
}

#[test]
fn recent_lines_need_visible_antecedents() {
    let rows = (0..50)
        .map(|i| format!("source file {i} /config/item {i}\n"))
        .collect::<String>();
    let prior = repeat::visible(&rows, "raw", &rows, b"session");
    let changed = rows.replace("file 15 ", "file 15 ERROR UNIQUE ");
    let view = repeat::fold(&changed, std::slice::from_ref(&prior), b"session").unwrap();
    assert!(view.contains("identical to recent") && view.contains("ERROR UNIQUE"));
    assert!(repeat::fold(&changed, &[prior], b"different").is_none());
    assert!(repeat::visible(&rows, "prefix", "[header]\n", b"").is_empty());
}

#[test]
fn lexical_json_and_pointers() {
    let rows = r#"{"m":0,"p/q":[{"x":1},{"x":1.0},{"x":1e0}]}"#;
    let mut found = Vec::new();
    assert!(json::candidates(rows, |_, s| found.push(s)));
    assert!(found.iter().any(|r| r.contains("[1]\n[1.0]\n[1e0]\n")));
    assert_eq!(json::pointer(rows, "/p~1q/1/x").unwrap(), "1.0\n");
    for row in json::rows(rows).unwrap() {
        assert_eq!(
            json::pointer(rows, &row.label).unwrap(),
            row.text.to_string() + "\n"
        );
    }
    for invalid in [
        "/p~1q/01", "/p~1q/-1", "/p~1q/+1", "/p~1q/3", "/p~2q/1", "p/q", "/p~1q/~",
    ] {
        assert!(json::pointer(rows, invalid).is_err());
    }
}

#[test]
fn long_unicode_replacement_and_budget() {
    let a = "🚲".repeat(400) + "OLD" + &"😀".repeat(400) + "\r\n";
    let b = a.replace("OLD", "NEW");
    let base = digest(&a);
    let id = digest(&b);
    let d = diff::inline(&a, &b, &base).unwrap();
    assert!(d.contains("L1 C369\n"));
    let parts = d.split('\n').collect::<Vec<_>>();
    let old: String = serde_json::from_str(&parts[4][2..]).unwrap();
    let new: String = serde_json::from_str(&parts[5][2..]).unwrap();
    let byte = a.char_indices().nth(368).unwrap().0;
    assert!(a[byte..].starts_with(&old));
    assert_eq!(format!("{}{new}{}", &a[..byte], &a[byte + old.len()..]), b);
    for cap in [80, 90, 120, 200, 400] {
        let opts = Options {
            old: Some((&base, &a)),
            ..Default::default()
        };
        let v = budget::preview(&b, &id, cap, opts).unwrap();
        assert!(count(&v) <= cap && v.contains("OLD") && v.contains("NEW") && v.contains(&id));
    }
}

#[test]
fn source_selection_preserves_crlf_and_nested_definitions() {
    let s = "def outer(x):\r\n    def inner():\r\n        return x\r\n    return inner()\r\n";
    let view = python::source(s, &["inner".into(), "outer".into()], false).unwrap();
    assert_eq!(view.body.matches("def inner").count(), 1);
    assert!(view.body.contains(s));
    assert_eq!(view.spans, [(1, 4)]);
    assert!(python::source("def f():\r    return 42\r", &[], false).is_err());
}

#[test]
fn repeated_lines_must_pay_for_their_reference() {
    let cheap = " ".repeat(128) + "\n";
    // A long run of spaces is almost free in the vocabulary.
    assert!(repeat::fold(&format!("{cheap}x\n{cheap}"), &[], b"").is_none());
    let row = "手動で検査。履歴と写真を保存して完了します。\n";
    let view = repeat::fold(&format!("{row}new\n{row}"), &[], b"").unwrap();
    assert_eq!(view, format!("{row}new\n[L3 = L1]\n"));
}
