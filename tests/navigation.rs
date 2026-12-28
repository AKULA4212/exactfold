//! Public CLI contracts and source-level coverage of syntax-aware excerpts.
#[allow(dead_code)]
mod support;
use exactfold::{count, navigation::Language};
use std::fs;
use support::Sandbox;

#[test]
fn markdown_headings_skip_code_and_include_children() {
    let source = concat!(
        "# Intro\n\n",
        "Quick *start* with `x`\n--------------------\n\n",
        "```python\n# Hidden\n```\n",
        "### Детали\nline\n\n",
        "## Next\nother\n",
        "## Детали\nrepeat\n"
    );
    let src = Language::Markdown.source(source, &[], false).unwrap();
    assert!(
        src.body.contains("3-11 ## Quick start with x"),
        "{}",
        src.body
    );
    assert!(!src.body.contains("Hidden"));
    let one = Language::Markdown
        .source(source, &["quick-start-with-x".into()], false)
        .unwrap();
    assert!(
        one.body.contains("# Hidden")
            && one.body.contains("### Детали\nline")
            && !one.body.contains("other")
    );
    let both = Language::Markdown
        .source(source, &["детали".into()], false)
        .unwrap();
    assert_eq!(both.spans, vec![(9, 11), (14, 15)]);
    let parent = Language::Markdown
        .source(source, &["Intro".into(), "Next".into()], false)
        .unwrap();
    assert_eq!(parent.spans.len(), 1);
    assert_eq!(parent.body.matches("other").count(), 1);
    assert!(
        Language::Markdown
            .source(source, &["Intro".into()], true)
            .is_err()
    );
    assert!(
        Language::Markdown
            .source("# A&#27;B\n", &[], false)
            .is_err()
    );
}

#[test]
fn stored_language_follows_snapshot_without_paths_and_purges() {
    let tmp = Sandbox::new();
    let src = "# Пример\r\nстрока\r\n## Дочерний\r\nкод\r\n# End\r\nnothing\r\n";
    fs::write(tmp.0.join("long-private-title.md"), src).unwrap();
    let id = exactfold::storage::digest(src);
    tmp.ok(&["save", "-k", "guide", "long-private-title.md"], "");
    let outline = tmp.ok(&["get", "@guide", "--outline"], "");
    assert!(outline.contains("1-4 # Пример"));
    let text = tmp.ok(&["get", "last", "-s", "Пример"], "");
    assert!(text.contains("строка\r\n## Дочерний\r\nкод\r\n"));
    assert!(!text.contains("nothing"));
    assert_eq!(tmp.ok(&["get", &id], ""), src);
    let lang: String = tmp
        .sql()
        .query_row("select lang from languages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(lang, "markdown");
    assert!(!tmp.ok(&["recent", "--json"], "").contains("long-private"));
    tmp.ok(&["purge"], "");
    assert_eq!(
        tmp.sql()
            .query_row("select count(*) from languages", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    tmp.bad(&["--lang", "md"], b"hello");
    tmp.bad(&["-s", "a\nb", "--lang", "md"], b"# hello");
    tmp.bad(&["--lang", "md", "--related", "-s", "hello"], b"# hello");
}

#[test]
fn markdown_subset_is_budgeted_without_unrelated_sections() {
    let tmp = Sandbox::new();
    let input = format!(
        "# Start\n{}# Skip\nFATAL outside\n",
        (0..400)
            .map(|i| format!("inside the section {i}\n"))
            .collect::<String>()
    );
    let body = tmp.ok(
        &["--lang", "md", "-s", "start", "-s", "unknown", "-b", "90"],
        &input,
    );
    assert!(
        body.contains("preview") && body.contains("1 missing") && !body.contains("FATAL outside"),
        "{body}"
    );
    assert!(count(&body) <= 90);
    assert_eq!(tmp.ok(&["get", "last"], ""), input);
}

#[cfg(feature = "syntax")]
#[test]
fn language_matrix() {
    use Language::*;
    let cases = [
        (
            Rust,
            "lib.rs",
            "trait A { fn check(&self); }\nimpl<T> crate::Wrap<T> { fn go(&self) {} }\n",
            "Wrap.go",
            "fn go",
        ),
        (
            JavaScript,
            "file.jsx",
            "export const Page = (props) => <main>{props.title}</main>;\n",
            "Page",
            "export const Page",
        ),
        (
            JavaScript,
            "entry.mjs",
            "export default function() { return 7; }\n",
            "default",
            "export default",
        ),
        (
            JavaScript,
            "module.cjs",
            "const obj = { fn: () => 11, run() { return 12 } };\n",
            "obj.run",
            "return 12",
        ),
        (
            JavaScript,
            "site.js",
            "module.exports.run = function() { return 13 };\n",
            "module.exports.run",
            "return 13",
        ),
        (
            TypeScript,
            "types.d.ts",
            "export interface Build { run(config: string): void; }\n",
            "Build.run",
            "run(config: string)",
        ),
        (
            TypeScript,
            "controller.ts",
            "@component export class Box<T>{ @method public async go() {} }\n",
            "Box.go",
            "@method public",
        ),
        (
            Tsx,
            "test.tsx",
            "export const Card = ({msg}: Props) => <p>{msg}</p>;",
            "Card",
            "<p>",
        ),
        (
            Go,
            "package.go",
            "package main\nfunc (s *Server[ID]) Get(x int) int { return s.id }\n",
            "Server.Get",
            "return s.id",
        ),
        (
            Go,
            "test.go",
            "package main\ntype API interface { Run() error }\n",
            "API.Run",
            "Run() error",
        ),
        (
            Bash,
            "profile.sh",
            "say-hello() {\n  echo ok\n}\n",
            "say-hello",
            "echo ok",
        ),
        (
            Bash,
            ".bashrc",
            "function load { echo 'hello'; }\n",
            "load",
            "function load",
        ),
        (
            Lua,
            "init.lua",
            "local function helper() end\nfunction mod:run(arg) helper() end\n",
            "mod.run",
            "function mod:run",
        ),
        (
            Lua,
            "main.lua",
            "local a = function(x) return x end\n",
            "a",
            "local a =",
        ),
        (
            C,
            "lib.c",
            "static const char *name(void){ return \"value\"; }\n",
            "name",
            "static const char",
        ),
        (
            C,
            "test.h",
            "typedef struct { int value; } Box;\n",
            "Box",
            "typedef struct",
        ),
        (
            Cpp,
            "mod.hpp",
            "namespace mod { template<typename T> struct A { T get(){ return T{}; } }; }\n",
            "mod.A.get",
            "return T{}",
        ),
        (
            Cpp,
            "main.cpp",
            "template<typename T> T mod::A<T>::get() { return value; }\n",
            "mod.A.get",
            "template<typename T>",
        ),
        (
            Java,
            "Box.java",
            "public class Box<T> { @Override public String toString(){ return \"box\"; } }\n",
            "Box.toString",
            "@Override public",
        ),
    ];
    for (lang, path, src, key, needle) in cases {
        assert_eq!(Language::from_path(path), Some(lang));
        let index = lang
            .source(src, &[], false)
            .unwrap_or_else(|e| panic!("{path} {e}"));
        assert!(index.body.contains(key), "{path}: {}", index.body);
        let view = lang.source(src, &[key.into()], false).unwrap();
        assert!(view.body.contains(needle), "{path}: {}", view.body);
        assert_eq!(view.missing, 0);
        assert_eq!(view.spans.len(), 1);
        let (start, end) = view.fragments[0];
        let mark = start + src[start..end].find(needle).unwrap();
        let line = src[..mark].matches('\n').count() + 1;
        let column = src[..mark].rsplit('\n').next().unwrap().chars().count() + 1;
        let at: exactfold::position::Position = format!("{line}:{column}").parse().unwrap();
        let (_, got) = at
            .render(lang, src, &exactfold::storage::digest(src), None)
            .unwrap();
        assert_eq!(
            got.split_once('\n').unwrap().1,
            &src[start..end],
            "{path} {key} {at}"
        );
    }
}

#[cfg(feature = "syntax")]
#[test]
fn rust_attributes_qualified_names_comments_and_references() {
    let tmp = Sandbox::new();
    let s = "fn helper() -> i32 { 4 }\r\nfn unused() {}\r\npub struct C;\r\nimpl C {\r\n    /// Calls `helper`.\r\n    #[inline]\r\n    pub fn run() -> i32 { /* unused */ let _ = \"unused\"; helper() }\r\n}\r\n";
    fs::write(tmp.0.join("job.rs"), s).unwrap();
    let outline = tmp.ok(&["--outline", "job.rs"], "");
    assert!(outline.contains("5-7 fn C.run"), "{outline}");
    let body = tmp.ok(&["get", "last", "-s", "C::run", "--related"], "");
    assert!(body.contains("    /// Calls") && body.contains("#[inline]\r\n"));
    assert!(
        body.contains("L1:1 helper") && !body.contains("L2:2 unused"),
        "{body}"
    );
    assert_eq!(tmp.ok(&["get", "last"], ""), s);
    let out = tmp.ok(&["-s", "C", "-s", "run", "-s", "ghost", "job.rs"], "");
    assert_eq!(out.matches("pub fn run()").count(), 1);
    assert!(out.contains("Not found: ghost"));
    tmp.bad(&["--outline", "--lang", "rs"], b"fn broken( {\n");
    tmp.bad(&["--outline", "--lang", "unknown"], b"fn test(){}");
}

#[cfg(feature = "syntax")]
#[test]
fn minified_neighbors_never_leak_into_selected_preview() {
    let tmp = Sandbox::new();
    let s = format!(
        "function before(){{ throw 'FATAL_BEFORE'; }}function wanted(){{return [{}]}}function after(){{throw 'FATAL_AFTER'}}",
        (0..1000).map(|i| format!("{i},")).collect::<String>()
    );
    let full = tmp.ok(&["--lang", "js", "-s", "wanted"], &s);
    assert!(full.contains("function wanted") && !full.contains("FATAL"));
    for limit in [80, 100, 200, 600] {
        let v = tmp.ok(
            &["get", "last", "-s", "wanted", "-b", &limit.to_string()],
            "",
        );
        assert!(
            v.contains("preview") && !v.contains("FATAL") && count(&v) <= limit,
            "{v}"
        );
    }
    assert_eq!(tmp.ok(&["get", "last"], ""), s);
}

#[cfg(feature = "syntax")]
#[test]
fn malformed_and_deep_syntax_returns_an_error_without_saving() {
    let tmp = Sandbox::new();
    let deep = format!(
        "function deep(){{return {}1{};}}",
        "(".repeat(900),
        ")".repeat(900)
    );
    tmp.bad(&["--lang", "js", "--outline"], deep.as_bytes());
    tmp.bad(&["--lang", "ts", "--outline"], b"export const obj = { ;");
    assert!(tmp.ok(&["recent"], "").contains("No retained"));
}
