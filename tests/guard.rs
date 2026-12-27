//! Deliberately fake marker values. Never store or echo rejected input.
#[allow(dead_code)]
mod support;
use exactfold::input;
use support::Sandbox;

#[test]
fn markers_survive_json_color_and_invisible_separators() {
    for s in [
        "p\x1b[31mass\x1b[0mword=sentinel",
        "api_\u{200b}key=sentinel",
        r#"{"p\u0061ss\u0077ord":"sentinel"}"#,
        r#"{"body":"https:\/\/name:sentinel@example.invalid"}"#,
        r#"{"key":"be\u0061rer\t1234567890123456"}"#,
        r#"{"pass\u001b[0mword":"sentinel"}"#,
        r#"{"api\u200bKey":"sentinel"}"#,
        "WORKER_DB_PASSWORD=sentinel",
        "pub const FLAG_SECRET: &str = \"sentinel\";",
        "pub const FLAG_PASSWORD: u32 = 234;",
        "pub const FLAG_COOKIE: u32 = 7; password=sentinel",
        "FLAG_SECRET: 123",
        "FLAG_SECRET=123",
        "EXAMPLE_API_KEY=sentinel",
        "AWS_SECRET_ACCESS_KEY=sentinel",
        "GITHUB_TOKEN=sentinel",
        "gitlab-token: sentinel",
        "invoke --token sentinel",
        "example --password=sentinel",
    ] {
        let error = input::validate(s).unwrap_err().to_string();
        assert!(error.contains("credential") && !error.contains("sentinel"));
    }
    for good in [
        "marker variable EXAMPLE_API_KEY has no value",
        "pub const LINUX_OPTION_COOKIE: c_int = 17;",
        "pub const SYS_memfd_secret: c_long = 4000 + 447;",
        "pub const SYS_memfd_secret: c_long = 447;",
        "pub const FORMAT_IS_SECRET: u32 = 42u32;\n",
        "\x1b[32m42 passed in 0.1s\x1b[0m\n",
        "\x1b[38:2:0:1:2mcolor\x1b[m",
        "https://example.invalid:8000",
        "git config --get merge.tool",
        "👩‍🔬 joined",
        "α\r\nβ\n",
        r#"{"message":"plain \u0061 text"}"#,
        "token = 32",
    ] {
        input::validate(good).unwrap();
    }
}

#[test]
fn active_control_strings_rejected_and_normal_color_round_trips() {
    let dir = Sandbox::new();
    for x in [
        "\x1b]title\x07",
        "\x1b[2J",
        "\x1bPpayload\x1b\\",
        "\u{9d}example",
        "\x08backspace",
    ] {
        dir.bad(&["save"], x.as_bytes());
        dir.bad(&["--count"], x.as_bytes());
    }
    assert!(!dir.file().exists());
    let clean = "\x1b[33mwarning: 7\x1b[0m\r\n";
    dir.ok(&["save"], clean);
    assert_eq!(dir.ok(&["get", "last"], ""), clean);
}

#[test]
fn secrets_rejected_even_for_scoped_output_and_named_selection() {
    let dir = Sandbox::new();
    let data = "ordinary text\npass\x1b[0mword=sentinel\n";
    for args in [
        vec!["-q", "ordinary"],
        vec!["-b", "120"],
        vec!["--baseline", "safe"],
        vec!["pack", "-"],
    ] {
        let v = dir.call("test", &args, data.as_bytes());
        assert_eq!(v.status.code(), Some(2));
        assert!(v.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&v.stderr).contains("sentinel"));
    }
    let raw = b"# guide\ntext\n";
    let args = ["--lang", "md", "-s", "guide", "-s", "password=sentinel"];
    let result = dir.call("test", &args, raw);
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&result.stderr).contains("sentinel"));
    assert!(dir.ok(&["recent"], "").contains("No retained"));
}

#[test]
fn every_spelling_enters_validation() {
    for name in [
        "access", "refresh", "github", "gitlab", "npm", "hf", "slack", "discord", "bot", "auth",
        "oauth", "session", "bearer",
    ] {
        for sep in ["", "_", "-"] {
            let text = format!("{}_{}{sep}Token=sentinel", "APP", name.to_uppercase());
            assert!(input::validate(&text).is_err(), "{name} {sep}");
        }
    }
}

#[test]
fn separate_json_fields_are_not_a_single_url_authority() {
    use exactfold::input::validate;
    for text in [
        r#"{"link":"https://example.invalid","maintainer":"@sam"}"#,
        r#"[{"link":"https://example.invalid"},{"contact":"dev@example.invalid"}]"#,
        r#"{"source":"https://example.invalid","people":["@test", "dev@example.invalid"]}"#,
        r#"{"https://example.invalid":"@name"}"#,
        r#"{"pre":"say \"hello\"","link":"https://example.invalid","dev":"@sam"}"#,
    ] {
        assert!(validate(text).is_ok(), "{text}");
    }
    // The full check still sees an assignment or credential-bearing URL,
    // including markers placed after a spurious cross-field URL match.
    for text in [
        r#"{"link":"https://example.invalid","password":"dummy@host.invalid"}"#,
        r#"{"link":"https://example.invalid","owner":"@test","cookie":"dummy"}"#,
        r#"{"ref":"https://example.invalid","other":"@name","cookie":"1.0.0"}"#,
        r#"{"link":"https://example.invalid","owner":"@test","next":"https://name:p,ass@host.invalid"}"#,
        r#"{"pre":"https://example.invalid","post":"https://u:pass@host.invalid"}"#,
        r#"{"link":"https://user:example@example.invalid","other":"@test"}"#,
        r#"{"link":"https://user:ex\"ample@example.invalid","other":"@test"}"#,
        r#"{"link":"https://user:\u0070ass\u0040example.invalid","other":"@test"}"#,
        r#"{"link":"https://example.invalid","owner":"@test""#,
        r#"{"link":"https://example.invalid","link":"@test"}"#,
        r#"text https://example.invalid","owner":"@test""#,
    ] {
        assert!(validate(text).is_err(), "unexpected acceptance");
    }
}
