//! Public stdio contract. All paths and request bodies here are synthetic.
#![cfg(target_os = "linux")]
#[allow(dead_code)]
mod support;
use exactfold::{count, storage::digest};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::symlink;
use support::Sandbox;

const MODERN: &str = "2026-07-28";
const FIELD: &str = "io.modelcontextprotocol/protocolVersion";
fn request(id: u16, method: &str, mut params: Value) -> Value {
    params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":MODERN,
        "io.modelcontextprotocol/clientCapabilities":{}});
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

fn call(id: u16, args: Value) -> Value {
    request(
        id,
        "tools/call",
        json!({"name":"exactfold_read","arguments":args}),
    )
}

fn run(dir: &Sandbox, requests: &[Value]) -> Vec<Value> {
    let mut wire = String::new();
    for req in requests {
        wire.push_str(&req.to_string());
        wire.push('\n');
    }
    send(dir, &wire)
}

fn send(dir: &Sandbox, wire: &str) -> Vec<Value> {
    let root = dir.0.join("src");
    fs::create_dir_all(&root).unwrap();
    let out = dir.ok(&["mcp", "--root", root.to_str().unwrap()], wire);
    assert!(!dir.file().exists(), "MCP should not open the CLI ledger");
    out.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn content(response: &Value, err: bool) -> &str {
    assert_eq!(response["result"]["isError"], err, "{response}");
    response["result"]["content"][0]["text"].as_str().unwrap()
}

fn file(dir: &Sandbox, name: &str, s: impl AsRef<[u8]>) {
    let path = dir.0.join("src").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, s).unwrap();
}

#[test]
fn modern_requests_are_independent_and_advertise_one_tool() {
    let dir = Sandbox::new();
    file(&dir, "doc.md", "# Hello\n");
    let mut bad = request(1, "server/discover", json!({}));
    bad["params"]["_meta"][FIELD] = json!("2099-01-01");
    let mut missing = request(3, "tools/list", json!({}));
    missing["params"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove("io.modelcontextprotocol/clientCapabilities");
    let rows = run(
        &dir,
        &[
            call(0, json!({"path":"doc.md"})),
            bad,
            request(2, "server/discover", json!({})),
            missing,
            request(4, "tools/list", json!({})),
            request(5, "unknown", json!({})),
            request(6, "tools/call", json!({"name":"shell","arguments":{}})),
        ],
    );
    assert_eq!(rows.len(), 7);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["id"], i);
    }
    assert!(content(&rows[0], false).ends_with("# Hello\n"));
    assert_eq!(rows[1]["error"]["code"], -32022);
    assert_eq!(rows[1]["error"]["data"]["supported"][0], MODERN);
    assert_eq!(rows[1]["error"]["data"]["requested"], "2099-01-01");
    assert_eq!(rows[2]["result"]["resultType"], "complete");
    assert_eq!(
        rows[2]["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "exactfold"
    );
    assert_eq!(rows[3]["error"]["code"], -32602);
    let list = rows[4]["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "exactfold_read");
    assert_eq!(list[0]["inputSchema"]["properties"]["at"]["type"], "string");
    assert_eq!(list[0]["annotations"]["readOnlyHint"], true);
    assert!(count(&list[0].to_string()) <= 320);
    assert_eq!(rows[5]["error"]["code"], -32601);
    assert_eq!(rows[6]["error"]["code"], -32602);
}

#[test]
fn legacy_sdk_handshake_and_notifications() {
    let dir = Sandbox::new();
    for proposed in [
        "2025-11-25",
        "2025-06-18",
        "2025-03-26",
        "2024-11-05",
        "unknown",
    ] {
        let list = json!({"id":"b","jsonrpc":"2.0","method":"tools/list"});
        let rows = run(
            &dir,
            &[
                json!({"jsonrpc":"2.0","id":"a","method":"initialize","params":{
                "protocolVersion":proposed,"capabilities":{},"clientInfo":{"name":"client","version":"1"}}}),
                list.clone(),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"x"}}),
                list,
                json!({"id":4,"jsonrpc":"2.0","method":"ping"}),
            ],
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0]["result"]["protocolVersion"],
            if proposed == "unknown" {
                "2025-11-25"
            } else {
                proposed
            }
        );
        assert_eq!(rows[1]["error"]["code"], -32602);
        assert_eq!(rows[2]["id"], "b");
        assert!(rows[2]["result"]["tools"].is_array());
        assert_eq!(rows[3]["result"], json!({}));
    }
}

#[test]
fn invalid_frames_do_not_echo_data_or_break_the_next_request() {
    let dir = Sandbox::new();
    let secret = "canary-hidden";
    let oversized = secret.repeat(13000);
    let wire = format!(
        "{{{secret}\n[1,2]\n{{\"id\":null,\"jsonrpc\":\"2.0\",\"method\":\"ping\"}}\n{oversized}\n{}\n",
        request(7, "ping", json!({}))
    );
    let rows = send(&dir, &wire);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["error"]["code"], -32700);
    for row in &rows[1..4] {
        assert_eq!(row["error"]["code"], -32600);
    }
    assert_eq!(rows[4]["result"]["resultType"], "complete");
    assert!(!format!("{rows:?}").contains(secret));
}

#[test]
fn no_traversal_links_devices_hidden_names_or_sensitive_reads() {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let dir = Sandbox::new();
    let root = dir.0.join("src");
    let canary = "outside-private-canary";
    let paths = [
        "../other.rs",
        "/other.rs",
        "./blocked.rs",
        "..//other.rs",
        "hidden/.git/name.rs",
        "here.rs",
        "via/other.rs",
        "hard.rs",
        "named.txt",
        "dir.txt",
        "data.bin",
        "bad.bin.rs",
        "credentials.json",
        "keys.yml",
        "id_rsa.txt",
        "secrets/x.js",
        "private-key.md",
        "test.env.json",
        ".env",
        "inside/../other.rs",
        "nul\0.rs",
        "t\test.rs",
        "secret-code.txt",
        "binary.txt",
        "too-long.txt",
        "bad-utf8.py",
        "safe.log",
        "bad.log",
    ];
    fs::write(dir.0.join("other.rs"), canary).unwrap();
    for path in [
        "blocked.rs",
        "hidden/.git/name.rs",
        "data.bin",
        "credentials.json",
        "keys.yml",
        "id_rsa.txt",
        "secrets/x.js",
        "private-key.md",
        "test.env.json",
        ".env",
        "t\test.rs",
        "secret-code.txt",
    ] {
        file(&dir, path, canary);
    }
    file(&dir, "binary.txt", format!("{canary}\0"));
    file(&dir, "bad-utf8.py", [255, 254, 253]);
    file(&dir, "too-long.txt", vec![b'm'; exactfold::MAX + 1]);
    file(
        &dir,
        "safe.log",
        format!("{canary}\nAuthorization: Bearer abcdefghijklmnopqrstuvwxyz\n"),
    );
    file(&dir, "bad.log", format!("{canary}\n\x1b]0;title\x07"));
    fs::create_dir(root.join("dir.txt")).unwrap();
    symlink("../other.rs", root.join("here.rs")).unwrap();
    symlink("..", root.join("via")).unwrap();
    symlink("/dev/zero", root.join("bad.bin.rs")).unwrap();
    fs::hard_link(dir.0.join("other.rs"), root.join("hard.rs")).unwrap();
    let fifo = CString::new(root.join("named.txt").as_os_str().as_bytes()).unwrap();
    // SAFETY: NUL-terminated fresh path in our private temporary directory.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for chunk in paths.chunks(8) {
        let reqs: Vec<_> = chunk
            .iter()
            .enumerate()
            .map(|(i, path)| call(i as u16, json!({"path":path,"lines":"1:1"})))
            .collect();
        let rows = run(&dir, &reqs);
        assert_eq!(rows.len(), reqs.len());
        for row in rows {
            let msg = content(&row, true);
            assert!(!msg.contains(canary));
            assert!(!msg.contains(&*dir.0.to_string_lossy()));
        }
    }
    symlink(&root, dir.0.join("linked-root")).unwrap();
    for p in [
        "/",
        ".",
        "./src",
        "..",
        dir.0.join("linked-root").to_str().unwrap(),
        root.join("..").to_str().unwrap(),
    ] {
        dir.bad(&["mcp", "--root", p], b"");
    }
    dir.bad(&["mcp"], b"");
}

#[test]
fn exact_ranges_unicode_and_revision_guard() {
    let dir = Sandbox::new();
    let s = "a\r\nСтрока 🧭\nlast";
    let rev = digest(s);
    file(&dir, "x.txt", s);
    let reqs = [
        json!({"lines":"1:1"}),
        json!({"lines":"2:3"}),
        json!({"lines":"3:3"}),
        json!({"chars":"2:4"}),
        json!({"chars":"11:12"}),
        json!({"lines":"1:3","rev":rev}),
        json!({}),
        json!({"lines":"0:4"}),
        json!({"lines":"1:4"}),
        json!({"chars":"2:1"}),
        json!({"chars":"01:2"}),
        json!({"chars":"1:20"}),
        json!({"lines":"1:1","chars":"1:2"}),
        json!({"budget":79}),
        json!({"budget":4097}),
        json!({"budget":2.5}),
        json!({"extra":true}),
        json!({"symbol":["x"]}),
        json!({"at":2}),
        json!({"at":"3","lines":"1:4"}),
        json!({"at":"3","issues":true}),
        json!({"at":"1:0"}),
        json!({"query":""}),
        json!({"query":"ok","outline":true}),
        json!({"outline":0}),
        json!({"rev":"wrong"}),
        json!({"rev":"0000000000000000"}),
    ];
    let exact = ["a\r\n", "Строка 🧭\nlast", "last", "\r\nС", "🧭\n", s, s];
    for (i, p) in reqs.into_iter().enumerate() {
        let mut args = p;
        args["path"] = json!("x.txt");
        let row = run(&dir, &[call(i as u16, args)]).pop().unwrap();
        let msg = content(&row, i >= exact.len());
        if let Some(expected) = exact.get(i) {
            assert_eq!(msg.split_once('\n').unwrap().1, *expected);
            assert!(msg.contains(&format!("rev={rev}")));
        } else {
            assert!(!msg.contains("Строка"));
        }
    }
    file(&dir, "x.txt", "new version");
    let changed = run(
        &dir,
        &[call(77, json!({"path":"x.txt","rev":rev,"lines":"1:1"}))],
    );
    assert!(content(&changed[0], true).contains("changed"));
}

#[test]
fn selectors_cover_code_queries_json_and_caps() {
    let dir = Sandbox::new();
    let sample = "def hello():\n    return 'Straße'\n\ndef bye():\n    return 2\n";
    file(&dir, "lib.py", sample);
    file(&dir, "doc.md", "# User\nNotes\n\n## Detail\nHere\n");
    file(&dir, "data.json", "{\"x/y\":{\"~\":2.20e-1}}\n");
    file(
        &dir,
        "log.txt",
        "INFO step\n".repeat(220) + "FATAL: problem\n",
    );
    let original = "[user · exactfold get 1111111111111111]\n";
    file(&dir, "fake.txt", original);
    let cases = [
        (json!({"path":"lib.py","at":"2:8"}), "return 'Straße'"),
        (json!({"path":"doc.md","at":"5"}), "## Detail"),
        (json!({"path":"lib.py","symbol":"hello"}), "return 'Straße'"),
        (
            json!({"path":"lib.py","query":"STRASSE"}),
            "1 matching lines",
        ),
        (json!({"path":"lib.py","outline":true}), "bye"),
        (json!({"path":"doc.md","symbol":"Detail"}), "Here"),
        (json!({"path":"data.json","pointer":"/x~1y/~0"}), "2.20e-1"),
        (json!({"path":"log.txt","budget":80}), "preview"),
        (json!({"path":"log.txt","query":"INFO","budget":80}), "hits"),
        (json!({"path":"fake.txt"}), original),
        (json!({"path":"fake.txt","query":"user"}), original),
    ];
    for (args, expected) in cases {
        let limit = args["budget"].as_u64().unwrap_or(400) as usize;
        let rows = run(&dir, &[call(0, args)]);
        let text = content(&rows[0], false);
        assert!(text.contains(expected), "{text}");
        assert!(count(text) <= limit);
        assert!(text.lines().next().unwrap().contains("rev="));
        assert!(!text.lines().next().unwrap().contains("exactfold get"));
    }
    let long = run(
        &dir,
        &[call(
            1,
            json!({"path":"log.txt","lines":"1:151","budget":80}),
        )],
    );
    assert!(content(&long[0], true).contains("exceeds budget"));
}

#[test]
fn patch_selectors_read_only_the_requested_project_file() {
    let dir = Sandbox::new();
    let x =
        "diff --git a/lib.rs b/lib.rs\n--- a/lib.rs\n+++ b/lib.rs\n@@ -5 +5 @@\n-early\n+later\n";
    let y = "diff --git a/meta b/meta\n--- a/meta\n+++ b/meta\n@@ -1 +1 @@\n-left\n+right\n";
    let data = format!("{x}{y}");
    file(&dir, "changes.patch", &data);
    file(&dir, "lib.rs", "Contents on disk differ from patch.");
    let rev = digest(&data);
    let list = run(
        &dir,
        &[
            call(1, json!({"path":"changes.patch","outline":true})),
            call(
                2,
                json!({"path":"changes.patch","symbol":"lib.rs","rev":rev}),
            ),
            call(
                3,
                json!({"path":"changes.patch","symbol":"other.rs","rev":rev}),
            ),
        ],
    );
    let overview = content(&list[0], false);
    assert!(overview.contains("L1:6 \"lib.rs\"") && overview.contains("L7:12 \"meta\""));
    let block = content(&list[1], false);
    assert!(block.contains(&format!("rev={rev}")));
    assert_eq!(block.split_once('\n').unwrap().1, x);
    assert!(!content(&list[2], true).contains("lib.rs"));
    assert!(!dir.file().exists());
}

#[test]
fn exact_block_lists_use_one_revision_and_fail_as_a_unit() {
    let dir = Sandbox::new();
    let raw = format!("A\r\n{}\n🐢\nD\nE", "wait for next task ".repeat(70));
    let rev = digest(&raw);
    file(&dir, "code.txt", &raw);
    let responses = run(
        &dir,
        &[
            call(1, json!({"path":"code.txt","rev":rev,"lines":"5,3,1,3:4"})),
            call(2, json!({"path":"code.txt","lines":"1:2,4","budget":80})),
            call(3, json!({"path":"code.txt","lines":"3,7"})),
            call(
                4,
                json!({"path":"code.txt","lines":"3,4","rev":"0000000000000000"}),
            ),
            call(5, json!({"path":"code.txt","chars":"1:1,2:3"})),
        ],
    );
    assert_eq!(
        content(&responses[0], false),
        format!("[lines · rev={rev}]\n[L1]\nA\r\n[L3:5]\n🐢\nD\nE")
    );
    for row in &responses[1..] {
        let err = content(row, true);
        assert!(!err.contains('🐢') && !err.contains("wait for next task"));
    }
    assert!(!dir.file().exists());
}

#[test]
fn issue_excerpts_are_revision_bound_without_creating_snapshots() {
    let dir = Sandbox::new();
    let data = "task complete\n".repeat(120) + "error: no input provided\n";
    file(&dir, "build.log", &data);
    let rev = digest(&data);
    let rows = run(
        &dir,
        &[
            call(1, json!({"path":"build.log","issues":true,"rev":rev})),
            call(2, json!({"path":"build.log","issues":true,"outline":true})),
            call(3, json!({"path":"build.log","issues":true,"lines":"2"})),
            call(4, json!({"path":"build.log","issues":1})),
        ],
    );
    let out = content(&rows[0], false);
    assert!(
        out.contains(&format!("rev={rev}"))
            && out.contains("no input provided")
            && !out.contains("exactfold get")
    );
    assert!(out.contains("[L119:121]"));
    for row in &rows[1..] {
        assert!(!content(row, true).contains("no input provided"));
    }
    assert!(!dir.file().exists());
}

#[test]
fn at_uses_the_bounded_project_read_and_checks_the_revision() {
    let dir = Sandbox::new();
    let data = "def needle():\n".to_string()
        + &"    print('...')\n".repeat(90)
        + "    return 'exactfold get 1111111111111111'\n";
    file(&dir, "lib.py", &data);
    let rev = exactfold::storage::digest(&data);
    let answers = run(
        &dir,
        &[
            call(1, json!({"path":"lib.py","at":"92","budget":80,"rev":rev})),
            call(2, json!({"path":"lib.py","at":"93"})),
            call(
                3,
                json!({"path":"lib.py","at":"92:1","rev":"1111111111111111"}),
            ),
        ],
    );
    let text = content(&answers[0], false);
    assert!(text.starts_with("[preview python") && text.contains(&format!("rev={rev}")));
    assert!(count(text) <= 80);
    assert!(text.ends_with("    return 'exactfold get 1111111111111111'\n"));
    if let Some((_, tail)) = text.split_once(" · rest ") {
        let range = tail.split_once(' ').unwrap().0;
        let remaining = run(
            &dir,
            &[call(
                4,
                json!({"path":"lib.py","lines":range,"rev":rev,"budget":4096}),
            )],
        );
        let rest = content(&remaining[0], false).split_once('\n').unwrap().1;
        assert_eq!(format!("{rest}{}", text.split_once('\n').unwrap().1), data);
    } else {
        panic!("no rest range in {text}");
    }
    assert!(content(&answers[1], true).contains("location"));
    assert!(content(&answers[2], true).contains("changed"));
    assert!(!dir.file().exists());
}

#[test]
fn json_projections_use_one_revision_and_cursor_per_page() {
    let dir = Sandbox::new();
    let rows = (0..55)
        .map(|i| json!({"n":i,"t":"день","skip":"else"}))
        .collect::<Vec<_>>();
    let raw = json!({"a":1,"b":true,"rows":rows}).to_string();
    file(&dir, "table.json", &raw);
    let rev = digest(&raw);
    let single = run(
        &dir,
        &[call(1, json!({"path":"table.json","pointer":["/b","/a"]}))],
    );
    assert_eq!(
        content(&single[0], false),
        format!("[JSON fields · rev={rev}]\n{{\"/b\":true,\"/a\":1}}\n")
    );
    let mut next = 0;
    while next < rows.len() {
        let q = json!({"path":"table.json","rev":rev,"pointer":["/n","/t"],"each":"/rows","skipRows":next,"budget":92});
        let answer = run(&dir, &[call(2, q)]);
        let view = content(&answer[0], false);
        assert!(count(view) <= 92);
        let (header, body) = view.split_once('\n').unwrap();
        assert!(header.ends_with(&format!(" · rev={rev}]")));
        let page: Value = serde_json::from_str(body).unwrap();
        assert_eq!(page["columns"], json!(["/n", "/t"]));
        let part = page["rows"].as_array().unwrap();
        assert!(!part.is_empty());
        for v in part {
            assert_eq!(v, &json!([next, "день"]));
            next += 1;
        }
        if next < rows.len() {
            assert!(header.contains(&format!(" · skipRows {next} · ")));
        } else {
            assert!(!header.contains("preview"));
        }
    }
    let too_many = vec!["/a"; 65];
    for mut args in [
        json!({"pointer":[]}),
        json!({"pointer":too_many}),
        json!({"pointer":[0]}),
        json!({"pointer":[null]}),
        json!({"pointer":["/a","/a"]}),
        json!({"pointer":["/a","/b"],"query":"q"}),
        json!({"pointer":["/a","/b"],"rev":"0000000000000000"}),
        json!({"pointer":["/a","/b"],"skipRows":1}),
        json!({"each":"/rows"}),
        json!({"each":"/rows","pointer":"/n","skipRows":-1}),
        json!({"each":"/rows","pointer":"/n","skipRows":1.2}),
        json!({"each":null,"pointer":"/n"}),
        json!({"pointer":["/a","/b\n"]}),
        json!({"each":"/rows","pointer":["/n","/missing"]}),
    ] {
        args["path"] = json!("table.json");
        let answer = run(&dir, &[call(3, args)]);
        assert!(!content(&answer[0], true).contains("день"));
    }
}

#[test]
fn one_at_list_respects_the_revision_and_never_partially_succeeds() {
    let dir = Sandbox::new();
    let input = format!(
        "def f():\n{}# skip\ndef g():\n    return 7",
        "    print('inside')\n".repeat(50)
    );
    let rev = digest(&input);
    file(&dir, "module.py", &input);
    let at = "54:5,22,22";
    let requests = [
        call(
            1,
            json!({"path":"module.py","at":at,"budget":120,"rev":rev}),
        ),
        call(
            2,
            json!({"path":"module.py","at":at,"budget":4096,"rev":rev}),
        ),
        call(3, json!({"path":"module.py","at":"22,55"})),
        call(4, json!({"path":"module.py","at":"22,,54"})),
        call(
            5,
            json!({"path":"module.py","at":at,"rev":"1111111111111111"}),
        ),
        call(6, json!({"path":"module.py","at":at,"lines":"2"})),
        call(7, json!({"path":"module.py","at":["22","54"]})),
    ];
    let replies = run(&dir, &requests);
    let cli = Sandbox::new();
    for (i, budget) in [120, 4096].into_iter().enumerate() {
        let view = content(&replies[i], false);
        assert!(count(view) <= budget && !view.contains("# skip"));
        assert!(view.contains("inside") && view.contains("return 7"));
        let local = cli.ok(&["--at", at, "-b", &budget.to_string()], &input);
        assert_eq!(view, local.replacen(" · exactfold get ", " · rev=", 1));
    }
    for response in &replies[2..] {
        assert!(!content(response, true).contains("inside"));
    }
    assert!(content(&replies[4], true).contains("changed"));
}
