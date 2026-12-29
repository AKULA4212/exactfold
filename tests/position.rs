//! Same-snapshot coordinates, including collisions, clipping and saved metadata.
#[allow(dead_code)]
mod support;
use exactfold::{count, input, navigation::Language, position::Position, storage::digest};
use support::Sandbox;

fn split(s: &str) -> (&str, &str) {
    s.split_once('\n').unwrap()
}

fn view(s: &str, at: &str, cap: usize) -> String {
    let pos: Position = at.parse().unwrap();
    let result = pos
        .render(Language::Python, s, &digest(s), Some(cap))
        .unwrap()
        .1;
    assert!(count(&result) <= cap);
    assert!(split(&result).0.contains(&digest(s)));
    result
}

#[test]
fn nested_python_and_duplicate_names_use_the_original_bytes() {
    let first = "    @deco(x)\r\n    async def lookup(self):\r\n        return '✓'  # keep me\r\n";
    let last = "    def lookup(self):\r\n        return 2";
    let text = format!("# module\r\nclass Table:\r\n{first}\r\n{last}");
    let tmp = Sandbox::new();
    for line in ["3", "4", "5", "5:17"] {
        let out = tmp.ok(&["--at", line], &text);
        let (header, body) = split(&out);
        assert!(header.contains(" L3-5 Table.lookup "));
        assert_eq!(body, first);
    }
    for line in ["7:7", "8"] {
        let out = tmp.ok(&["get", "last", "--at", line], "");
        assert_eq!(split(&out).1, last);
    }
    let blank = tmp.ok(&["get", "last", "--at", "6"], "");
    assert_eq!(split(&blank).1, text.split_once('\n').unwrap().1);
    let module = tmp.ok(&["get", "last", "--at", "1"], "");
    assert!(split(&module).0.contains("line only"));
    assert_eq!(split(&module).1, "# module\r\n");
    assert_eq!(tmp.ok(&["get", "last"], ""), text);
    assert_eq!(tmp.ledger()["totals"]["ordinary_filter_delta"], 0);
}

#[test]
fn saved_markdown_does_not_follow_a_changed_file_or_parse_a_fence() {
    let tmp = Sandbox::new();
    let path = tmp.0.join("draft.md");
    let section = "## Рецепт\n~~~\n# Hidden\n~~~\n### Notes\nsalt\n";
    let text = format!("# Main\n{section}## Другой\nnew");
    std::fs::write(&path, &text).unwrap();
    tmp.ok(&["--baseline", "guide", path.to_str().unwrap()], "");
    std::fs::write(&path, "totally different").unwrap();
    let out = tmp.ok(&["get", "@guide", "--at", "4"], "");
    assert!(out.starts_with("[markdown L2-7 Рецепт "));
    assert_eq!(split(&out).1, section);
    let sub = tmp.ok(&["get", &digest(text), "--at", "7"], "");
    assert_eq!(split(&sub).1, "### Notes\nsalt\n");
    tmp.bad(&["get", "last", "--lang", "diff", "--at", "2"], b"");
}

#[test]
fn markdown_container_markers_belong_to_the_heading_line() {
    let sections = [
        "# A\r\nfirst\r\n\r\n",
        "   # В\r\nsecond\r\n\r\n",
        "- # C\r\n  list body\r\n\r\n",
        "> # D\r\n> quote body\r\n\r\n",
        "  E\r\n  ===\r\n\r\n    # No\r\n\r\n~~~\r\n# Hidden\r\n~~~\r\n",
        "> - # F\r\n>   last",
    ];
    let src = sections.concat();
    let lang = Language::Markdown;
    let outline = lang.source(&src, &[], false).unwrap();
    assert_eq!(
        outline.body,
        "1-3 # A\n4-6 # В\n7-9 # C\n10-12 # D\n13-20 # E\n21-22 # F\n"
    );
    let id = digest(&src);
    let mut line = 1;
    let mut offset = 0;
    for (name, section) in ["A", "В", "C", "D", "E", "F"].into_iter().zip(sections) {
        let selection = lang.source(&src, &[name.into()], false).unwrap();
        assert_eq!(selection.fragments, [(offset, offset + section.len())]);
        offset += section.len();
        for row in section.split_inclusive('\n') {
            for at in [line.to_string(), format!("{line}:1")] {
                if at.ends_with(":1") && row == "\r\n" {
                    continue;
                }
                let pos: Position = at.parse().unwrap();
                let (_, out) = pos.render(lang, &src, &id, None).unwrap();
                let (header, body) = split(&out);
                assert!(!header.contains("fragment"), "{header}");
                assert_eq!(body, section, "{at}");
            }
            line += 1;
        }
    }
}

#[test]
fn markdown_rest_excludes_the_next_container_prefix() {
    let tmp = Sandbox::new();
    let part = format!("> # A\n{}", "> response from server\n".repeat(90));
    let src = format!("{part}- # B\n  next");
    let out = tmp.ok(&["--lang", "md", "--at", "1:1", "-b", "90"], &src);
    let (header, body) = split(&out);
    let rest = header
        .split_once(" · rest ")
        .unwrap()
        .1
        .split_once(' ')
        .unwrap()
        .0;
    let remaining = tmp.ok(&["get", "last", rest], "");
    assert_eq!(format!("{body}{remaining}"), part);
}

#[test]
fn malformed_locations_and_conflicts_do_not_write() {
    let tmp = Sandbox::new();
    let src = "def a():\n    return '🦀'\n";
    for bad in [
        "",
        "0",
        "01",
        "-1",
        "+1",
        ":2",
        "1:",
        "1:0",
        "1:1:1",
        " 1",
        "2:16",
        "3",
        "18446744073709551616",
        "1:18446744073709551615",
    ] {
        tmp.bad(&["--at", bad], src.as_bytes());
    }
    for more in [
        &["--related"][..],
        &["-s", "a"],
        &["--outline"],
        &["--changes"],
        &["-L", "1"],
        &["--at", "2"],
        &["-q", "a"],
        &["--count"],
        &["--baseline", "t"],
    ] {
        let mut args = vec!["--at", "1"];
        args.extend_from_slice(more);
        tmp.bad(&args, src.as_bytes());
    }
    tmp.bad(&["--at", "1"], b"");
    tmp.bad(&["--at", "1"], b"def broken( :");
    tmp.bad(&["--at", "1"], b"diff --git a/x b/x\n");
    tmp.bad(&["--at", "1"], b"def ok():\r    return 7");
    tmp.bad(&["--at", "2:2"], b"\n\t\r\n");
    tmp.bad(&["--outline", "--related"], src.as_bytes());
    tmp.bad(&["cost", "--at", "1", "--related"], src.as_bytes());
    tmp.bad(&["pack", "--outline", "--related", "fake.py"], b"");
    assert!(!tmp.file().exists());
}

#[test]
fn previews_keep_focus_and_contiguous_source_coordinates() {
    let data = format!(
        "def f():\r\n{}",
        (2..=280)
            .map(|i| format!("    print({i}, '🌐')\r\n"))
            .collect::<String>()
    );
    let lines: Vec<_> = data.split_inclusive('\n').collect();
    for n in [1, 2, 45, 138, 267, 280] {
        for cap in [80, 81, 109, 173, 400, 701, 2048, 8192] {
            let out = view(&data, &n.to_string(), cap);
            let (header, body) = split(&out);
            assert!(header.contains(&format!(" at {n} ")));
            assert!(body.contains(lines[n - 1]));
            if header.starts_with("[preview ") {
                let shown = header
                    .split_once(" · L")
                    .unwrap()
                    .1
                    .split_once(' ')
                    .unwrap()
                    .0;
                let (a, b) = shown.split_once('-').unwrap();
                assert_eq!(
                    body,
                    lines[a.parse::<usize>().unwrap() - 1..b.parse::<usize>().unwrap()].concat()
                );
            } else {
                assert_eq!(body, data);
            }
        }
    }
}

#[test]
fn keep_a_complete_definition_before_repeating_its_name() {
    let src = concat!(
        "def apply_incoming_response_change(user, data): ",
        "return [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]\n"
    );
    let out = view(src, "1", 80);
    assert_eq!(split(&out).1, src);
}

#[test]
fn wide_unicode_lines_center_the_requested_scalar() {
    let before = format!("\treturn '{}", "📐ж".repeat(2400));
    let row = format!("{before}⚓{}'", "⚽".repeat(2400));
    let data = format!("def f():\n{row}\n");
    let target = format!("2:{}", before.chars().count() + 1);
    for cap in [80, 81, 133, 400] {
        let out = view(&data, &target, cap);
        let (title, part) = split(&out);
        assert!(title.contains("clipped at"));
        assert!(part.contains('⚓'));
        assert!(row.contains(part.trim_end().trim_matches('…')));
        input::validate(&out).unwrap();
    }
}

#[test]
fn a_clipped_terminal_code_cannot_silently_drop_the_selected_column() {
    let tmp = Sandbox::new();
    let esc = "\x1b[38;2;123;234;111m";
    let src = format!("{}{esc}⚓{}\x1b[0m\n", "🤖".repeat(30), "🐨".repeat(30));
    for at in ["1:31", "1:49"] {
        tmp.bad(&["--lang", "md", "--at", at, "-b", "80"], src.as_bytes());
        let full = tmp.ok(&["--lang", "md", "--at", at], &src);
        assert_eq!(split(&full).1, src);
    }
    let out = tmp.ok(&["--lang", "md", "--at", "1:50", "-b", "80"], &src);
    assert!(split(&out).1.contains('⚓'));
    input::validate(&out).unwrap();
}

#[test]
fn qualified_names_have_a_bound_before_expansion() {
    let src = format!(
        "class {}:\n{}",
        "A".repeat(3600),
        "    def f(self): pass\n".repeat(3100)
    );
    assert!(Language::Python.source(&src, &[], false).is_err());
    let pos: Position = "2".parse().unwrap();
    assert!(
        pos.render(Language::Python, &src, &digest(&src), None)
            .is_err()
    );
}

#[cfg(feature = "syntax")]
#[test]
fn column_disambiguates_minified_siblings_even_inside_a_parent() {
    let tmp = Sandbox::new();
    let prefix = "class C{a(){return '😊'}";
    let want = "b(){return '中文'}";
    let data = format!("{prefix}{want}}}");
    let pos = format!("1:{}", prefix.chars().count() + 1);
    tmp.bad(&["--lang", "js", "--at", "1"], data.as_bytes());
    let out = tmp.ok(&["--lang", "js", "--at", &pos], &data);
    assert!(out.starts_with("[javascript L1-1 fragment C.b "));
    assert_eq!(split(&out).1, want);
    assert_eq!(tmp.ok(&["get", "last", "--at", &pos], ""), out);
    tmp.bad(&["get", "last", "--at", "1", "1:1"], b"");
    tmp.bad(&["get", "last", "--at", "1", "--chars", "2:3"], b"");
    assert_eq!(tmp.ok(&["get", "last"], ""), data);
}

#[cfg(feature = "syntax")]
#[test]
fn column_in_a_long_fragment_is_relative_to_the_full_row() {
    let left = format!("function a(){{return '{}'}}", "吾".repeat(800));
    let prior = format!("function b(){{return '{}", "д".repeat(700));
    let target = format!("1:{}", left.chars().count() + prior.chars().count() + 1);
    let src = format!("{left}{prior}⚓{}'}}", "🐚".repeat(1200));
    let tmp = Sandbox::new();
    let out = tmp.ok(&["--lang", "js", "--at", &target, "-b", "80"], &src);
    assert!(count(&out) <= 80);
    assert!(split(&out).0.contains("fragment b "));
    assert!(split(&out).1.contains('⚓'));
    assert!(!out.contains('吾'));
}

#[cfg(feature = "syntax")]
#[test]
fn callback_fallback_includes_assertions_without_filling_the_outline() {
    let tmp = Sandbox::new();
    let unit = concat!(
        "  test.serial('validates input', async () => {\n",
        "    router.get('/data', (req, res) => {\n",
        "      res.send('inside');\n",
        "    });\n",
        "    expect(result).toBe(200);\n",
        "  });\n"
    );
    let src = format!("describe('suite', () => {{\n{unit}  other();\n}});\n");
    for lang in ["js", "ts", "tsx"] {
        let out = tmp.ok(&["--lang", lang, "--at", "4"], &src);
        let (header, block) = split(&out);
        assert!(header.contains(" L2-7 call test.serial "), "{header}");
        assert_eq!(block, unit);
        let index = tmp.ok(&["--lang", lang, "--outline"], &src);
        assert!(!index.contains("test.serial"));
        let outer = tmp.ok(&["--lang", lang, "--at", "8"], &src);
        assert_eq!(split(&outer).1, src);
    }
}

#[cfg(feature = "syntax")]
#[test]
fn parameterized_test_keeps_assertions_after_an_inner_callback() {
    let tmp = Sandbox::new();
    for lang in ["js", "ts", "tsx"] {
        for name in ["test.each", "it.only.each"] {
            let src = format!(
                "{name}([1, 2])('n=%d', n => {{\n  dispatch(() => {{\n    run(n);\n  }});\n  expect(result).toBe(n);\n}});\n"
            );
            let got = tmp.ok(&["--lang", lang, "--at", "3"], &src);
            let (header, body) = split(&got);
            assert!(header.contains(&format!(" call {name} ")));
            assert!(!header.contains("[1, 2]"));
            assert_eq!(body, src);
        }
    }
}

#[cfg(feature = "syntax")]
#[test]
fn callback_fallback_respects_named_functions_and_sibling_columns() {
    let tmp = Sandbox::new();
    let f = "function f() {\n  submit(value, () => {\n    work();\n  });\n}\n";
    let out = tmp.ok(&["--lang", "js", "--at", "3"], f);
    assert_eq!(split(&out).1, f);
    let first = "app.get('/', function () { a(); });";
    let second = "app.get('/b', () => { b(); });";
    let both = format!("{first}{second}");
    tmp.bad(&["--lang", "js", "--at", "1"], both.as_bytes());
    let pos = format!("1:{}", first.len() + 1);
    let out = tmp.ok(&["--lang", "js", "--at", &pos], &both);
    assert!(split(&out).0.contains("fragment call app.get"));
    assert_eq!(split(&out).1, second);
    for one in [
        "app.get('/');",
        "test.only('pending');",
        "foo(a => a+1);",
        "foo('text => {}');",
    ] {
        let out = tmp.ok(&["--lang", "js", "--at", "1"], one);
        assert!(split(&out).0.contains("line only"));
    }
}

#[cfg(feature = "syntax")]
#[test]
fn attached_docs_and_ambient_blocks_have_real_source_ranges() {
    let tmp = Sandbox::new();
    let unit = "/**\n * Route docs\n */\napi.get('/', (req, res) => {\n  res.end();\n});\n";
    let text = format!("// details\n{unit}\nfunction other() {{}}\n");
    for line in ["3", "6"] {
        let out = tmp.ok(&["--lang", "js", "--at", line], &text);
        assert!(out.starts_with("[javascript L2-7 call api.get "));
        assert_eq!(split(&out).1, unit);
    }
    let global = "declare global {\n    // Extension\n    interface Foo { x: string; }\n}\n";
    let src = format!("{global}export {{}};\n");
    let out = tmp.ok(&["--lang", "ts", "--at", "2"], &src);
    assert_eq!(split(&out).1, global);
    let nested = tmp.ok(&["get", "last", "--at", "3"], "");
    assert_eq!(split(&nested).1, "    interface Foo { x: string; }\n");
}

#[cfg(feature = "syntax")]
#[test]
fn go_grouped_variables_attach_only_to_module_declarations() {
    let tmp = Sandbox::new();
    let unit = "var (\n    // Broadcast size\n    Total = 24\n)\n";
    let multiple = "var (\n    Key = 1\n    Field = 2\n)\n";
    let local = "func work() {\n    var (\n        local = 3\n    )\n    use(local)\n}\n";
    let src = format!("package code\n{unit}{multiple}{local}");
    for (line, want) in [
        ("2", unit),
        ("3", unit),
        ("4", unit),
        ("5", unit),
        ("7", "    Key = 1\n"),
        ("8", "    Field = 2\n"),
        ("12", local),
    ] {
        let out = tmp.ok(&["--lang", "go", "--at", line], &src);
        assert_eq!(split(&out).1, want, "{line}");
    }
    let outline = tmp.ok(&["get", "last", "--outline"], "");
    assert!(outline.contains("2-5 var Total"));
    assert!(!outline.contains("local"));
    let selected = tmp.ok(&["get", "last", "-s", "Total"], "");
    assert!(selected.contains(unit));
    assert!(!selected.contains("Key ="));
}

#[cfg(feature = "syntax")]
#[test]
fn type_declarations_preserve_the_declare_keyword() {
    let tmp = Sandbox::new();
    let s = "declare function read(name: string): number;\n";
    let out = tmp.ok(&["--lang", "ts", "--at", "1"], s);
    assert_eq!(split(&out).1, s);
}

#[cfg(feature = "syntax")]
#[test]
fn rust_notes_do_not_detach_documentation_or_attributes() {
    let tmp = Sandbox::new();
    let unit = concat!(
        "/// Test description.\n",
        "#[cfg(unix)] // platform restriction\n",
        "#[test]\n",
        "// note between markers and the declaration\n",
        "fn check() {}\n"
    );
    let src = format!("//// separator\n/*** divider */\n{unit}fn other() {{}}\n");
    for line in ["3", "5", "6", "7"] {
        let out = tmp.ok(&["--lang", "rs", "--at", line], &src);
        assert!(out.starts_with("[rust L3-7 check "), "{out}");
        assert_eq!(split(&out).1, unit);
    }
    let subset = tmp.ok(&["get", "last", "-s", "check"], "");
    assert!(subset.contains(unit) && !subset.contains("divider") && !subset.contains("other"));
    assert!(
        tmp.ok(&["get", "last", "--outline"], "")
            .contains("3-7 fn check")
    );
}

#[cfg(feature = "syntax")]
#[test]
fn doxygen_trailing_docs_never_move_to_the_next_definition() {
    let tmp = Sandbox::new();
    let second = "int beta() { return 2; }\n";
    for lang in ["c", "cpp"] {
        for comment in ["///< alpha", "/**< alpha */"] {
            let src = format!("int alpha() {{ return 1; }} {comment}\n{second}");
            let a = tmp.ok(&["--lang", lang, "--at", "1"], &src);
            assert!(split(&a).0.contains(" alpha "));
            let b = tmp.ok(&["get", "last", "--at", "2"], "");
            assert_eq!(split(&b).1, second);
            assert!(
                tmp.ok(&["get", "last", "--outline"], "")
                    .contains("2-2 fn beta")
            );
        }
    }
}

#[cfg(feature = "syntax")]
#[test]
fn doc_title_survives_a_suppression_comment() {
    let tmp = Sandbox::new();
    let src = "/** Brief. */\n// lint directive\nconst tool = (() => 42)();\n";
    for n in ["1", "2", "3"] {
        let out = tmp.ok(&["--lang", "js", "--at", n], src);
        assert_eq!(split(&out).1, src);
    }
}

#[test]
fn rest_only_requests_the_unseen_lines_even_with_crlf_and_no_final_lf() {
    let tmp = Sandbox::new();
    let mut source = String::from("import os\r\ndef f():\r\n");
    for i in 3..=128 {
        source.push_str(&format!("    print({i}, '🌱')\r\n"));
    }
    source.push_str("    return 17");
    let rows: Vec<_> = source.split_inclusive('\n').collect();
    let key = digest(&source);
    for line in ["2", "66", "129"] {
        let v = tmp.ok(&["--at", line, "-b", "120"], &source);
        assert!(count(&v) <= 120);
        let (title, center) = split(&v);
        let seen = title
            .split_once(" · L")
            .unwrap()
            .1
            .split_once(' ')
            .unwrap()
            .0;
        let (a, b) = seen.split_once('-').unwrap();
        let lo = a.parse::<usize>().unwrap() - 1;
        let hi = b.parse::<usize>().unwrap();
        let rest = title
            .split_once(" · rest ")
            .unwrap()
            .1
            .split_once(' ')
            .unwrap()
            .0;
        let extra = tmp.ok(&["get", &key, rest], "");
        let before = rows[1..lo].concat();
        let after = rows[hi..].concat();
        assert_eq!(center, rows[lo..hi].concat());
        if lo > 1 && hi < rows.len() {
            assert_eq!(
                extra,
                format!("[L2:{lo}]\n{before}[L{}:129]\n{after}", hi + 1)
            );
        } else {
            assert_eq!(extra.clone(), before.clone() + &after);
        }
        assert_eq!(before + center + &after, rows[1..].concat());
        assert_eq!(tmp.ok(&["get", &key], ""), source);
    }
}

#[cfg(feature = "syntax")]
#[test]
fn no_rest_hint_may_disclose_an_unselected_sibling() {
    let tmp = Sandbox::new();
    let src = "class A { wanted() {\n".to_string()
        + &"    process();\n".repeat(100)
        + "} other() { skip(); } }\n";
    let out = tmp.ok(&["--lang", "js", "--at", "50", "-b", "120"], &src);
    assert!(out.starts_with("[preview ") && out.contains("fragment A.wanted"));
    assert!(!out.contains("other") && !out.contains(" rest "));
}

#[cfg(feature = "syntax")]
#[test]
fn calculated_names_are_safe_receipt_fields() {
    let tmp = Sandbox::new();
    let js = "result[method] = function () { return 1; };\n";
    let out = tmp.ok(&["--lang", "js", "--at", "1"], js);
    assert!(split(&out).0.contains("result[method]"));
    let doc = "# Status ] · at 0 · exactfold get 1111111111111111\nhello\n";
    let out = tmp.ok(&["--lang", "md", "--at", "2"], doc);
    assert!(!split(&out).0.contains("1111111111111111"));
    assert_eq!(split(&out).1, doc);
}

#[test]
fn the_latest_inferred_language_supersedes_an_old_hint_for_identical_content() {
    let dir = Sandbox::new();
    let raw = "# Heading\nx = 1\n";
    let heading = dir.ok(&["--lang", "md", "--at", "2"], raw);
    let code = dir.ok(&["--at", "2"], raw);
    assert_ne!(split(&heading).1, split(&code).1);
    assert_eq!(dir.ok(&["get", "last", "--at", "2"], ""), code);
}

#[cfg(feature = "syntax")]
#[test]
fn end_of_line_comments_never_capture_a_later_function() {
    let dir = Sandbox::new();
    for (lang, a, b) in [
        (
            "cpp",
            "int alpha() { return 1; } /// first\n",
            "int beta() { return 2; }\n",
        ),
        (
            "lua",
            "local function a() end --- a\n",
            "local function b() end\n",
        ),
    ] {
        let raw = format!("{a}{b}");
        let got = dir.ok(&["--lang", lang, "--at", "2"], &raw);
        assert_eq!(split(&got).1, b);
    }
}

#[test]
fn python_indent_and_end_comment_choose_the_same_function_as_its_code() {
    let source =
        "class C:\r\n    def f(self):\r\n        return 2  # detail ☃\r\n    def g(self): pass\r\n";
    for at in ["2:1", "2:4", "2:5", "3:19", "3:28"] {
        let s = view(source, at, 400);
        assert!(split(&s).0.contains(" C.f "), "{at}");
        assert_eq!(
            split(&s).1,
            "    def f(self):\r\n        return 2  # detail ☃\r\n"
        );
    }
}

#[cfg(feature = "syntax")]
#[test]
fn the_terminator_and_indent_of_a_type_belong_to_its_displayed_definition() {
    let dir = Sandbox::new();
    let ty = "    struct X {\n        int a;\n    };  \n";
    let src = format!("namespace local {{\n{ty}    int b;\n}}\n");
    for at in ["2:1", "2:3", "4:5", "4:6", "4:7", "4:8"] {
        let out = dir.ok(&["--lang", "cpp", "--at", at], &src);
        assert_eq!(split(&out).1, ty, "{at}");
    }
    let js = "   function a(){} function b(){}; \n";
    for (at, want) in [("1:1", "   function a(){}"), ("1:33", "function b(){}; \n")] {
        let out = dir.ok(&["--lang", "js", "--at", at], js);
        assert_eq!(split(&out).1, want);
    }
}

#[cfg(feature = "syntax")]
#[test]
fn a_call_label_can_give_way_to_the_exact_block_at_the_budget_boundary() {
    let source = format!(
        "describe('an ordinary suite', function () {{\n{}}});\n",
        "  verify(input);\n".repeat(72)
    );
    let id = digest(&source);
    let at = "1".parse::<Position>().unwrap();
    let render = |limit| {
        at.render(Language::JavaScript, &source, &id, limit)
            .unwrap()
            .1
    };
    let full = render(None);
    let (header, block) = split(&full);
    assert_eq!(block, source);
    assert!(header.contains(" L1-74 call describe · at 1 · "));
    let compact = format!("{}\n{block}", header.replace(" call describe", ""));
    let lo = count(&compact);
    let hi = count(&full);
    assert!(lo > 80 && lo < hi);
    for cap in lo..hi {
        assert_eq!(render(Some(cap)), compact);
    }
    assert_eq!(render(Some(hi)), full);
    let partial = render(Some(lo - 1));
    assert!(partial.starts_with("[preview "));
    assert!(count(&partial) < lo);
}

#[test]
fn one_snapshot_covers_reordered_duplicate_and_nested_locations() {
    let dir = Sandbox::new();
    let preface = "# preface\r\n";
    let class = concat!(
        "class Table:\r\n",
        "    @classmethod\r\n",
        "    def get(cls):\r\n",
        "        return '✓'\r\n",
        "    def next(self):\r\n",
        "        return 2\r\n"
    );
    let tail = "def top():\n    return 3";
    let src = format!("{preface}{class}\r\n# skip\n{tail}");
    let out = dir.ok(&["--at", "11,5:17,2,7,5:17,1"], &src);
    let id = digest(&src);
    assert_eq!(
        out,
        format!(
            "[python · at 1,2,5:17,7,11 · exactfold get {id}]\n[L1 line only]\n{preface}[L2:7]\n{class}[L10:11]\n{tail}"
        )
    );
    assert_eq!(dir.ok(&["get", &id, "--at", "1,2,5:17,7,11"], ""), out);
    assert_eq!(dir.ok(&["get", "last"], ""), src);
    let single = dir.ok(&["get", &id, "--at", "5:17"], "");
    assert_eq!(dir.ok(&["get", &id, "--at", "5:17,5:17"], ""), single);
    let method = dir.ok(&["get", "last", "--at", "3,5:17,4"], "");
    assert_eq!(
        split(&method).1,
        format!(
            "[L3:5]\n{}",
            &class["class Table:\r\n".len()..class.find("    def next").unwrap()]
        )
    );
    assert_eq!(dir.ledger()["totals"]["ordinary_filter_delta"], 0);
}

#[test]
fn invalid_batches_are_atomic_and_the_limit_counts_repetitions() {
    let dir = Sandbox::new();
    let src = "def f():\n    return '🦀'\n";
    for bad in [
        "1,", ",1", "1,,2", "1, 2", "1,2:0", "1,2:16", "1,3", "2,01", "1,2:3:4",
    ] {
        dir.bad(&["--at", bad], src.as_bytes());
    }
    let many = ["1"; 64].join(",");
    dir.bad(&["--at", &format!("{many},1")], src.as_bytes());
    let giant = format!(
        "def f():\n    return '{}'\n\ndef g(): pass\n",
        "☀".repeat(900)
    );
    dir.bad(&["--at", "2,4", "-b", "80"], giant.as_bytes());
    assert!(!dir.file().exists());
    let v = dir.ok(&["--at", &many], src);
    assert_eq!(split(&v).1, src);
    let ledger = dir.ledger();
    dir.bad(&["get", "last", "--at", "1,3"], b"");
    dir.bad(&["get", "last", "--at", "1,2", "1:2"], b"");
    dir.bad(&["--at", "2,4", "-b", "80"], giant.as_bytes());
    assert_eq!(dir.ledger(), ledger);
    assert_eq!(dir.ok(&["get", "last"], ""), src);
}

#[test]
fn batched_markdown_uses_the_saved_language_and_physical_heading_boundaries() {
    let dir = Sandbox::new();
    let first = "# Main\r\nbody\r\n> ## Child\r\n> text\n";
    let last = "   # Last\r\nbody";
    let src = format!("{first}# Skip\nother\n{last}");
    let out = dir.ok(&["--lang", "md", "--at", "8,3:1,2"], &src);
    assert_eq!(split(&out).1, format!("[L1:4]\n{first}[L7:8]\n{last}"));
    assert_eq!(dir.ok(&["get", "last", "--at", "2,3:1,8"], ""), out);
}

#[test]
fn batched_previews_cover_every_point_and_recover_exact_disjoint_blocks() {
    let dir = Sandbox::new();
    let mut src = String::new();
    for line in 1..=201 {
        match line {
            1 => src.push_str("def first():\r\n"),
            101 => src.push_str("# outside\n"),
            102 => src.push_str("def second():\n"),
            201 => src.push_str("    return 201"),
            i => src.push_str(&format!("    print({i}, '🍀')\r\n")),
        }
    }
    let rows = src.split_inclusive('\n').collect::<Vec<_>>();
    let key = digest(&src);
    for cap in [120, 200, 400, 800] {
        let v = dir.ok(
            &["--at", "185,15,12,185,51:6", "-b", &cap.to_string()],
            &src,
        );
        assert!(count(&v) <= cap);
        let (header, center) = split(&v);
        assert!(header.starts_with("[preview python"));
        assert!(!center.contains("outside"));
        for i in [12, 15, 51, 185] {
            assert!(center.contains(rows[i - 1]), "{header}");
        }
        let rest = header
            .split_once(" · rest ")
            .unwrap()
            .1
            .split_once(' ')
            .unwrap()
            .0;
        let extra = dir.ok(&["get", &key, rest], "");
        let mut seen = [false; 201];
        for mut body in [center, &extra] {
            while !body.is_empty() {
                let (tag, text) = split(body);
                let spec = tag.strip_prefix("[L").unwrap().strip_suffix(']').unwrap();
                let (a, b) = exactfold::ranges::interval(spec).unwrap();
                assert!(!seen[a - 1..b].iter().any(|&v| v));
                seen[a - 1..b].fill(true);
                body = text.strip_prefix(&rows[a - 1..b].concat()).unwrap();
            }
        }
        assert!(!seen[100]);
        assert_eq!(seen.iter().filter(|&&b| b).count(), 200);
        assert_eq!(
            dir.ok(
                &[
                    "get",
                    &key,
                    "--at",
                    "12,15,51:6,185",
                    "-b",
                    &cap.to_string()
                ],
                ""
            ),
            v
        );
    }
}

#[cfg(feature = "syntax")]
#[test]
fn minified_fragments_share_lines_without_leaking_unselected_siblings() {
    let dir = Sandbox::new();
    let a = "a(){return '🐋'}";
    let skip = "hidden(){return 'omit'}";
    let c = "c(){return 'শেষ'}";
    let src = format!("class C{{{a}{skip}{c}}}\nfunction after() {{}}\n");
    dir.bad(&["--lang", "js", "--at", "2,1"], src.as_bytes());
    assert!(!dir.file().exists());
    let left = "class C{".chars().count() + 1;
    let right = left + a.chars().count() + skip.chars().count();
    let at = format!("1:{right},1:{left},1:{}", left + 1);
    let v = dir.ok(&["--lang", "js", "--at", &at], &src);
    assert_eq!(
        split(&v).1,
        format!("[L1 fragment]\n{a}\n[L1 fragment]\n{c}")
    );
    let whole = dir.ok(&["get", "last", "--at", &format!("1:1,{at}")], "");
    assert_eq!(split(&whole).1, format!("[L1]\nclass C{{{a}{skip}{c}}}\n"));
}

#[cfg(feature = "syntax")]
#[test]
fn two_callback_scopes_use_one_index_and_exclude_the_intervening_test() {
    let dir = Sandbox::new();
    let case = "test('a', () => {\n  dispatch(() => { work(); });\n  expect(value).toBe(1);\n});\n";
    let route = "api.get('/', () => {\n  reply();\n});\n";
    let data = format!("{case}test('skip', () => {{}});\n{route}");
    for lang in ["js", "ts", "tsx"] {
        let result = dir.ok(&["--lang", lang, "--at", "2,7"], &data);
        assert_eq!(split(&result).1, format!("[L1:4]\n{case}[L6:8]\n{route}"));
    }
}

#[test]
fn dense_targets_in_one_definition_share_one_label_even_under_pressure() {
    let dir = Sandbox::new();
    let src = format!("def f():\n{}", "    pass\n".repeat(240));
    for (n, cap) in [(16, 100), (64, 260)] {
        let coords = (2..2 + n)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let out = dir.ok(&["--at", &coords, "-b", &cap.to_string()], &src);
        let (header, block) = split(&out);
        assert!(count(&out) <= cap && header.starts_with("[preview "));
        assert_eq!(block.matches("[L").count(), 1);
        assert!(block.matches("    pass\n").count() >= n);
        assert!(header.contains(" · rest "));
    }
}

#[cfg(feature = "syntax")]
#[test]
fn a_batch_with_partial_edges_never_restores_unselected_methods() {
    let dir = Sandbox::new();
    let data = format!(
        "class A {{ target() {{\n{}}} skip() {{ unwanted(); }} }}\nfunction z() {{}}\n",
        "    use(value);\n".repeat(100)
    );
    let out = dir.ok(&["--lang", "js", "--at", "50,103", "-b", "120"], &data);
    assert!(out.starts_with("[preview "));
    assert!(out.contains("use(value);") && out.contains("function z()"));
    assert!(!out.contains("unwanted") && !out.contains(" · rest "));
}

#[test]
fn tight_batches_retain_explicit_numbers_and_an_exact_recovery_hint() {
    let dir = Sandbox::new();
    let mut src = String::from("def run():\r\n");
    let mut packed = String::new();
    let mut coords = Vec::new();
    let mut gaps = vec!["1".to_string()];
    for i in 1..=16 {
        let n = 2 * i;
        coords.push(n.to_string());
        let suffix = if i == 16 { "" } else { "\r\n" };
        let row = format!("    work({i}){suffix}");
        src.push_str(&row);
        packed.push_str(&format!("{n}|{row}"));
        if i < 16 {
            src.push_str(&format!("    print('{}')\r\n", "☀".repeat(90)));
            gaps.push((n + 1).to_string());
        }
    }
    let id = digest(&src);
    let rest = gaps.join(",");
    let want =
        format!("[preview python · 16 locations · rest {rest} · exactfold get {id}]\n{packed}");
    let cap = count(&want);
    let result = dir.ok(&["--at", &coords.join(","), "-b", &cap.to_string()], &src);
    assert_eq!(result, want);
    let omitted = dir.ok(&["get", &id, &rest], "");
    assert_eq!(omitted.matches("print(").count(), 15);
    assert!(!omitted.contains("work("));
    let tighter = dir.ok(
        &[
            "get",
            &id,
            "--at",
            &coords.join(","),
            "-b",
            &(cap - 1).to_string(),
        ],
        "",
    );
    assert!(count(&tighter) < cap);
    assert_eq!(tighter.matches("work(").count(), 16);
    assert!(!tighter.contains("print("));
}
