use crate::MAX;
use anyhow::{Result, ensure};
use regex::Regex;
use std::fs::File;
use std::io::{self, IsTerminal, Read};
use std::sync::LazyLock;
use unicode_general_category::{GeneralCategory, get_general_category};

const PATTERN: &str = concat!(
    r"(?i)-----BE[G]IN [^\n]*PRIVATE KEY-----",
    r"|\b(?:sk-[a-zA-Z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})",
    r"|\bbearer[ \t]+[A-Za-z0-9._~+/-]{16,}",
    r"|\b(?:https?|postgres(?:ql)?|mysql|redis|mongodb(?:\+srv)?)://[^/\s:@]+:[^/\s@]+@",
    r#"|\b(?:authorization|password|api[_-]?key|access[_-]?token|refresh[_-]?token|client[_-]?secret|secret|cookie)["\x27]?\s*[:=]\s*\S+"#
);
static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| Regex::new(PATTERN).unwrap());

// Skip heavyweight matching only when *no* marker can start. Unicode
// spellings of ASCII letters accepted by case-insensitive matching must
// enter the same slow path. Apply this guard to decoded JSON too.
fn credential(s: &str) -> bool {
    static START: LazyLock<aho_corasick::AhoCorasick> = LazyLock::new(|| {
        aho_corasick::AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .build([
                "-----begin ",
                "sk-",
                "ghp_",
                "gho_",
                "ghu_",
                "ghs_",
                "ghr_",
                "github_pat_",
                "bearer",
                "://",
                "authorization",
                "password",
                "api",
                "access",
                "refresh",
                "client",
                "secret",
                "cookie",
                "İ",
                "ı",
                "ſ",
                "K",
            ])
            .unwrap()
    });
    if !START.is_match(s) {
        return false;
    }
    if !s.is_ascii() && s.contains(['İ', 'ı']) {
        CREDENTIALS.is_match(&s.replace(['İ', 'ı'], "i"))
    } else {
        CREDENTIALS.is_match(s)
    }
}

const SECRET: &str = "Possible credential: no output or snapshot. Redact at source.";
const LONG: &str = "Too many lines or a very long word. Narrow the source first.";

pub fn validate(s: &str) -> Result<()> {
    ensure!(s.len() <= MAX, "Over 4 MiB. Narrow the source first.");
    ensure!(
        !s.as_bytes().contains(&0),
        "Expected UTF-8 text, got binary data"
    );
    let mut lines = usize::from(!s.ends_with('\n'));
    let (mut run, mut word, mut last) = (0, 0, '\0');
    for c in s.chars() {
        if c == '\n' {
            lines += 1;
            run = 0;
        } else if c == last {
            run += 1;
        } else {
            run = 1;
        }
        last = c;
        let letter = if c.is_ascii() {
            c.is_ascii_alphabetic() || c == '_'
        } else {
            matches!(
                get_general_category(c),
                GeneralCategory::UppercaseLetter
                    | GeneralCategory::LowercaseLetter
                    | GeneralCategory::TitlecaseLetter
                    | GeneralCategory::OtherLetter
                    | GeneralCategory::ModifierLetter
                    | GeneralCategory::LetterNumber
                    | GeneralCategory::OtherNumber
            )
        };
        word = if letter { word + 1 } else { 0 };
        ensure!(lines <= 100000 && word < 32768, LONG);
        ensure!(
            run <= 8192,
            "Pathological repeated characters. Narrow the source first."
        );
    }
    ensure!(!credential(s), SECRET);
    // JSON display decodes ASCII escapes. Check those spellings as well.
    if s.contains("\\u") {
        static ESC: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\\u00([0-7][0-9a-fA-F])").unwrap());
        let decoded = ESC.replace_all(s, |m: &regex::Captures<'_>| {
            char::from(u8::from_str_radix(&m[1], 16).unwrap()).to_string()
        });
        ensure!(!credential(&decoded), SECRET);
    }
    Ok(())
}

pub fn read(file: &str) -> Result<String> {
    let mut raw = Vec::new();
    if file == "-" {
        let stdin = io::stdin();
        ensure!(!stdin.is_terminal(), "Supply a file or pipe UTF-8 text");
        stdin.lock().take((MAX + 1) as u64).read_to_end(&mut raw)?;
    } else {
        ensure!(
            std::path::Path::new(file).is_file(),
            "Expected a regular file"
        );
        let f = File::open(file)?;
        ensure!(f.metadata()?.is_file(), "Expected a regular file");
        f.take((MAX + 1) as u64).read_to_end(&mut raw)?;
    }
    decode(raw)
}

/// One validation path for files, pipelines and child process output.
pub fn decode(raw: Vec<u8>) -> Result<String> {
    ensure!(raw.len() <= MAX, "Over 4 MiB. Narrow the source first.");
    let text = String::from_utf8(raw).map_err(|_| anyhow::anyhow!("Expected UTF-8 text"))?;
    validate(&text)?;
    Ok(text)
}
