//! Git patch evidence. File ranges address the source patch, while edit
//! coordinates refer to the old and new files. No working tree is needed.
#[allow(dead_code)]
mod support;
use exactfold::{
    budget::{self, Options},
    count,
    storage::digest,
};
use support::Sandbox;

fn show(s: &str, cap: usize) -> String {
    let v = budget::preview(s, &digest(s), cap, Options::default()).unwrap();
    assert!(count(&v) <= cap && v.contains(&digest(s)), "{cap}: {v}");
    v
}

fn start(name: &str) -> String {
    format!(
        "diff --git a/{name} b/{name}\nindex abba122..7ff9911 100644\n--- a/{name}\t\n+++ b/{name}\t\n"
    )
}

#[test]
fn edits_and_exact_ranges_belong_to_the_right_files() {
    let home = Sandbox::new();
    let mut source = String::new();
    let mut ranges = Vec::new();
    for i in 0..6 {
        let path = format!("src/with b/space {i}.rs");
        let body = format!(
            "{}@@ -89,4 +89,4 @@ pub fn entry() {{\n keep the current behavior here\n-value_{i}_before\n+value_{i}_after\n include this context as well\n and one last unmodified line\n",
            start(&path)
        );
        let a = source.lines().count() + 1;
        source.push_str(&body);
        let b = source.lines().count();
        ranges.push((path, format!("{a}:{b}"), body));
    }
    let v = home.ok(&["--independent", "-b", "400"], &source);
    assert!(
        v.starts_with("[preview git · 6/6 files · 12/12 edits"),
        "{v}"
    );
    assert!(count(&v) <= 400 && v.contains(&digest(&source)));
    assert_eq!(home.ok(&["get", &digest(&source)], ""), source);
    for (i, (path, range, body)) in ranges.iter().enumerate() {
        let expected =
            format!("L{range} \"{path}\" -1 +1\n-90|value_{i}_before\n+90|value_{i}_after\n");
        assert!(v.contains(&expected), "{v}");
        assert_eq!(home.ok(&["get", "last", range], ""), *body);
    }
}

#[test]
fn unicode_pair_keeps_both_changes_and_stays_within_the_cap() {
    let padding = "🦀 тест 東京 AB ".repeat(310);
    let s = format!(
        "{}@@ -1 +1 @@\n-{padding}before🙂{padding}\n+{padding}after🦀{padding}\n",
        start("тест.rs")
    );
    for cap in [80, 81, 91, 100, 120, 160, 240, 400, 800] {
        let v = show(&s, cap);
        if v.starts_with("[preview git") {
            assert!(
                v.contains("clipped 2") && v.contains("-1|") && v.contains("+1|"),
                "{v}"
            );
            if cap >= 100 {
                assert!(v.contains("before") && v.contains("after"), "{v}");
            }
        } else {
            assert!(cap < 100, "{cap}: {v}");
        }
    }
}

#[test]
fn metadata_zero_length_axes_and_missing_line_endings() {
    let s = concat!(
        "diff --git a/from b/to\nsimilarity index 100%\nrename from from\nrename to to\n",
        "diff --git a/run b/run\nold mode 100644\nnew mode 100755\n",
        "diff --git a/empty b/empty\nnew file mode 100644\n--- /dev/null\n+++ b/empty\n@@ -0,0 +1 @@\n+born\n\\ No newline at end of file\n",
        "diff --git a/gone b/gone\ndeleted file mode 100644\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-removed\n",
        "diff --git a/log b/log\n--- a/log\n+++ b/log\n@@ -3,0 +4 @@\n+extra\n@@ -101 +102 @@ end\n-old\n\\ No newline at end of file\n+now\n\\ No newline at end of file\n"
    );
    let v = show(s, 600);
    for text in [
        "5/5 files",
        "5/5 edits",
        "! no LF",
        "rename from from",
        "new mode 100755",
        "+1!|born",
        "-1|removed",
        "+4|extra",
        "-101!|old",
        "+102!|now",
    ] {
        assert!(v.contains(text), "{text} missing from {v}");
    }
}

#[test]
fn explicit_query_and_small_inputs_take_precedence() {
    let s = format!(
        "{}@@ -1,2 +1,2 @@\n shared query\n-previous\n+current\n",
        start("f")
    );
    let v = budget::preview(
        &s,
        &digest(&s),
        100,
        Options {
            terms: &["shared".into()],
            context: 0,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        v.contains("shared query") && !v.contains("previous") && !v.starts_with("[preview git")
    );
    assert_eq!(Sandbox::new().ok(&["-b", "400"], &s), s);
}

#[test]
fn malformed_or_unsupported_patches_use_the_ordinary_preview() {
    for tail in [
        "@@ -1,9 +1,2 @@\n-old\n+new\n",
        "@@ -1 +1 @@\n-old\n+new",
        "@@ -1 +1 @@\n-old\n+new\n-extra\n",
        "@@ -10 +10 @@\n-old\n+new\n@@ -4 +4 @@\n-x\n+y\n",
        "@@ -1 +1 @@\n same\n",
        "@@ -18446744073709551615 +1 @@\n-old\n+new\n",
        "@@ -1 +1 @@\n-old\n+new\n\\ No newline at end of file\n\\ No newline at end of file\n",
        "@@@ -1 -1 +1 @@@\n--one\n++two\n",
        "@@ -1 +1 @@\n-old\n+\x1b[34mblue\x1b[0m\n",
        "@@ -1 +1 @@\n-old\n+new\ndiff --git a/x b/x\nold mode 100644\nnew mode 100755\n--- a/x\n+++ b/x\n",
        "",
    ] {
        let v = show(&(start("src/f") + tail), 240);
        assert!(!v.starts_with("[preview git"), "{v}");
    }
    for s in [
        "diff --git a/a b/a\n--- a/a\n+++ b/b\n@@ -1 +1 @@\n-old\n+new\n",
        "diff --git a/a b/a\nBinary files a/a and b/a differ\n",
        "diff --git a/a b/a\n--- /dev/null\n+++ /dev/null\n@@ -1 +1 @@\n-old\n+new\n",
    ] {
        assert!(!show(s, 120).starts_with("[preview git"));
    }
}

#[test]
fn rare_edits_survive_a_mechanical_rename() {
    let mut s = start("main.rs");
    s.push_str("@@ -1,200 +1,200 @@\n");
    for i in 1..=200 {
        s.push_str(&format!("-let value_{i} = Some({i});\n"));
    }
    for i in 1..=200 {
        if i == 132 {
            s.push_str("+let measurement_132 = Err(30353);\n");
        } else {
            s.push_str(&format!("+let measurement_{i} = Some({i});\n"));
        }
    }
    let v = show(&s, 130);
    assert!(
        v.contains("-132|let value_132 = Some(132);")
            && v.contains("+132|let measurement_132 = Err(30353);"),
        "{v}"
    );
}

#[test]
fn patch_index_and_exact_selections_preserve_paths_and_offsets() {
    let dir = Sandbox::new();
    let a = format!("{}@@ -4 +4 @@\n-early\n+new\n", start("src/mod.rs"));
    let b = format!(
        "{}@@ -8 +8 @@\n-older\n+later\n",
        start("пример с пробелами.rs")
    );
    let c = format!("{}@@ -9 +9 @@\n-old\n+new\n", start("src/item.rs"));
    let s = format!("{a}{b}{c}");
    let id = digest(&s);
    let list = dir.ok(&["--outline"], &s);
    assert_eq!(
        list,
        format!(
            "[diff outline · exactfold get {id}]\nL1:7 \"src/mod.rs\" -1 +1\nL8:14 \"пример с пробелами.rs\" -1 +1\nL15:21 \"src/item.rs\" -1 +1\n"
        )
    );
    let selected = dir.ok(
        &[
            "get",
            &id,
            "-s",
            "src/item.rs",
            "-s",
            "src/mod.rs",
            "-s",
            "src/item.rs",
        ],
        "",
    );
    assert_eq!(selected.split_once('\n').unwrap().1, format!("{a}{c}"));
    let unicode = dir.ok(&["get", "last", "-s", "пример с пробелами.rs"], "");
    assert_eq!(unicode.split_once('\n').unwrap().1, b);
    assert_eq!(dir.ok(&["get", "last", "8:14"], ""), b);
    assert_eq!(dir.ok(&["-s", "пример с пробелами.rs"], &s), unicode);
    assert_eq!(dir.ok(&["--lang", "patch", "--outline"], &s), list);
    assert_eq!(dir.ok(&["get", &id], ""), s);
    dir.bad(&["get", "last", "-s", "src/item.rs", "-s", "src/oops"], b"");
    dir.bad(&["get", "last", "-s", "item.rs"], b"");
    dir.bad(&["get", "last", "-s", "src/item.rs", "--related"], b"");
    dir.bad(&["-s", "src/mod.rs"], format!("{a}{a}").as_bytes());
    assert_eq!(dir.ok(&["get", &id], ""), s);
}

#[test]
fn narrowed_git_previews_keep_the_original_patch_coordinates() {
    let dir = Sandbox::new();
    let a = format!("{}@@ -1 +1 @@\n-initial\n+first\n", start("a.rs"));
    let mut b = start("b.rs");
    for i in 1..=90 {
        let n = i * 100;
        b.push_str(&format!(
            "@@ -{n} +{n} @@\n-old code for item {i}\n+new code for item {i}\n"
        ));
    }
    let raw = format!("{a}{b}{a}");
    let id = digest(&raw);
    dir.ok(&["save"], &raw);
    for cap in ["120", "240", "400"] {
        let v = dir.ok(&["get", &id, "-s", "b.rs", "-b", cap], "");
        assert!(v.starts_with("[preview git · 1/1 selected files"), "{v}");
        assert!(v.contains("L8:281 \"b.rs\" -90 +90\n"));
        assert!(!v.contains("a.rs") && v.contains(&id) && count(&v) <= cap.parse().unwrap());
        assert_eq!(dir.ok(&["get", &id, "8:281", "-b", cap], ""), v);
        let cut = dir.ok(&["get", &id, "8:278", "-b", cap], "");
        assert!(!cut.starts_with("[preview git"), "truncated section {cut}");
    }
    assert_eq!(dir.ok(&["get", &id, "8:281"], ""), b);
    assert_eq!(dir.ok(&["get", &id], ""), raw);
}

#[test]
fn patch_selectors_require_recognized_input_before_storing_anything() {
    let dir = Sandbox::new();
    let s = format!("{}@@ -5 +5 @@\n-incomplete\n", start("x.rs"));
    dir.bad(&["--outline"], s.as_bytes());
    dir.bad(&["-s", "x.rs"], s.as_bytes());
    dir.bad(&["--lang", "diff", "--outline"], b"not a Git patch\n");
    assert!(!dir.file().exists());
}

#[test]
fn signed_blocks_keep_both_sides_coordinates_and_physical_lines() {
    let dir = Sandbox::new();
    let mut patch = start("путь с пробелами.rs");
    patch.push_str(concat!(
        "@@ -15,6 +15,7 @@ hidden function name\n",
        " first unchanged\n",
        "-red\r\n",
        "-green\n",
        "+new\r\n",
        " unchanged again\n",
        "+extra\n",
        "+\n",
        " context\n",
        " end\n",
        "@@ -40,1 +41,1 @@\n",
        "-старый\n",
        "\\ No newline at end of file\n",
        "+новый\n",
        "\\ No newline at end of file\n",
    ));
    let id = digest(&patch);
    let view = dir.ok(&["--changes"], &patch);
    assert_eq!(
        view,
        format!(
            "[git changes · no context · exactfold get {id}]\nL1:19 \"путь с пробелами.rs\" -3 +4\n@@ -16 +16\n-red\r\n-green\n+new\r\n@@ +18\n+extra\n+\n@@ -40 +41\n-старый\n\\ No newline at end of file\n+новый\n\\ No newline at end of file\n"
        )
    );
    assert_eq!(dir.ok(&["get", &id], ""), patch);
    assert_eq!(dir.ok(&["get", &id, "--changes"], ""), view);
    assert!(
        dir.ok(&["get", &id, "-s", "путь с пробелами.rs"], "")
            .ends_with(&patch)
    );
}

#[test]
fn change_selection_preserves_modes_coordinates_and_paths() {
    let dir = Sandbox::new();
    let mut patch =
        String::from("diff --git a/launcher b/launcher\nold mode 100644\nnew mode 100755\n");
    patch.push_str(
        "diff --git a/past b/current\nsimilarity index 100%\nrename from past\nrename to current\n",
    );
    patch.push_str(&start("doc"));
    patch.push_str(
        "@@ -3,1 +2,0 @@\n-deleted\n@@ -8,0 +8,2 @@\n+added\n+diff --git a/example b/example\n",
    );
    let file = dir.0.join("sample.rs");
    std::fs::write(&file, &patch).unwrap();
    let view = dir.ok(&["--changes", "sample.rs"], "");
    assert!(view.contains("L1:3 \"launcher\" -0 +0 · \"old mode 100644\" · \"new mode 100755\""));
    assert!(view.contains("L4:7 \"a/past b/current\" -0 +0 · \"similarity index 100%\""));
    assert!(view.contains("\"rename from past\" · \"rename to current\""));
    assert!(view.contains("@@ -3\n-deleted\n@@ +8\n+added\n+diff --git a/example b/example\n"));
    let outline = dir.ok(&["get", "last", "--outline"], "");
    assert!(outline.contains("\"doc\" -1 +2"));
    assert_eq!(
        dir.ok(&["get", "last", "1:3"], ""),
        patch.split("diff --git a/past").next().unwrap()
    );
}

#[test]
fn only_an_explicit_cap_can_omit_signed_lines() {
    let dir = Sandbox::new();
    let mut patch = start("src/main.rs");
    patch.push_str("@@ -1 +1,280 @@\n-previous\n");
    for i in 0..280 {
        patch.push_str(&format!("+new version {i}\n"));
    }
    let id = digest(&patch);
    let changes = dir.ok(&["--changes"], &patch);
    assert_eq!(changes.lines().filter(|l| l.starts_with('+')).count(), 280);
    let n = count(&changes);
    for cap in [80, 160, n - 1, n, n + 1] {
        let amount = cap.to_string();
        let out = dir.ok(&["--changes", "-b", &amount], &patch);
        assert!(count(&out) <= cap && out.contains(&id));
        if cap < n {
            assert!(out.starts_with("[preview "));
        } else {
            assert_eq!(out, changes);
        }
        assert_eq!(dir.ok(&["get", &id, "--changes", "-b", &amount], ""), out);
        assert_eq!(dir.ok(&["get", &id], ""), patch);
    }
}

#[test]
fn changes_refuse_unrecognized_input_and_conflicting_selectors() {
    let dir = Sandbox::new();
    for body in [
        "ordinary text\n",
        "diff --git a/x b/x\nBinary files differ\n",
        "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n",
    ] {
        dir.bad(&["--changes"], body.as_bytes());
        dir.bad(&["--changes", "-b", "120"], body.as_bytes());
        dir.bad(&["cost", "--changes"], body.as_bytes());
    }
    for flags in [
        &["--outline"][..],
        &["--count"],
        &["-q", "word"],
        &["-s", "symbol"],
        &["--pointer", "/x"],
        &["stats"],
    ] {
        dir.bad(&[&["--changes"][..], flags].concat(), b"sample");
    }
    assert!(!dir.file().exists());
}
