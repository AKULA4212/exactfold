use crate::MAX;
use anyhow::{Result, ensure};
use regex::Regex;
use std::borrow::Cow;
use std::fs::OpenOptions;
use std::io::{self, IsTerminal, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::LazyLock;
use unicode_general_category::{GeneralCategory, get_general_category};

const PATTERN: &str = concat!(
    r"(?i)-----BE[G]IN [^\n]*PRIVATE KEY-----",
    r"|\b(?:sk-[a-zA-Z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})",
    r"|\bbearer[ \t]+[A-Za-z0-9._~+/-]{16,}",
    r"|\b(?:https?|postgres(?:ql)?|mysql|redis|mongodb(?:\+srv)?)://[^/\s:@]+:[^/\s@]+@",
    r#"|(?:\b|_)(?:authorization|password|api[_-]?key|access[_-]?token|refresh[_-]?token|client[_-]?secret|secret|cookie|secret[_-]?access[_-]?key|(?:github|gitlab|npm|hf|slack|discord|bot|auth|oauth|session|bearer)[_-]?token)["\x27]?\s*[:=]\s*\S+"#,
    r#"|(?:^|\s)--(?:password|api-key|access-token|client-secret|auth-token|token)[= \t]+\S+"#
);
static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| Regex::new(PATTERN).unwrap());

// Screen for a necessary part of each rule before compiling the Unicode
// regex. Most program text that says "token" or "password" is not assigning
// one. Every matched assignment ends in a known suffix followed by an
// optional quote, whitespace and ':' or '='. CLI flags have separate markers.
// Normalize the four non-ASCII variants before both checks. Otherwise one
// long s anywhere in a file can force an expensive Unicode boundary search.
fn credential(s: &str) -> bool {
    if !s.is_ascii() && s.contains(['İ', 'ı', 'ſ', 'K']) {
        let plain = s
            .chars()
            .map(|c| match c {
                'İ' | 'ı' => 'i',
                'ſ' => 's',
                'K' => 'k',
                _ => c,
            })
            .collect::<String>();
        candidate(&plain)
    } else {
        candidate(s)
    }
}

fn candidate(s: &str) -> bool {
    const FIELDS: &[&str] = &[
        "authorization",
        "password",
        "apikey",
        "api_key",
        "api-key",
        "accesskey",
        "access_key",
        "access-key",
        "secret",
        "_token",
        "-token",
        "accesstoken",
        "refreshtoken",
        "githubtoken",
        "gitlabtoken",
        "npmtoken",
        "hftoken",
        "slacktoken",
        "discordtoken",
        "bottoken",
        "authtoken",
        "sessiontoken",
        "bearertoken",
        "cookie",
    ];
    const FLAGS: &[&str] = &[
        "--password",
        "--api-key",
        "--access-token",
        "--client-secret",
        "--auth-token",
        "--token",
    ];
    const PROVIDER: &[&str] = &["sk-", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];
    const FIXED: &[&str] = &["-----begin ", "bearer ", "bearer\t"];
    // Build the cheap NFA for short inputs. The default matcher takes
    // longer to build but is substantially faster on large reports. Both
    // use exactly the same rules, offsets and overlapping-match policy.
    use aho_corasick::{AhoCorasick, AhoCorasickKind};
    fn build(kind: Option<AhoCorasickKind>) -> AhoCorasick {
        AhoCorasick::builder()
            .kind(kind)
            .ascii_case_insensitive(true)
            .build(FIELDS.iter().chain(FLAGS).chain(PROVIDER).chain(FIXED))
            .unwrap()
    }
    static SHORT: LazyLock<AhoCorasick> =
        LazyLock::new(|| build(Some(AhoCorasickKind::NoncontiguousNFA)));
    static LONG: LazyLock<AhoCorasick> = LazyLock::new(|| build(None));
    let matcher = if s.len() <= 8192 { &SHORT } else { &LONG };
    // A user:password URL must contain '@' before the first path separator.
    let url = s.as_bytes().contains(&b'@')
        && s.match_indices("://").any(|(i, _)| {
            let authority = s[i + 3..]
                .split(|c: char| c == '/' || c.is_whitespace())
                .next()
                .unwrap_or("");
            authority.contains('@') && authority.contains(':')
        });
    let candidate = url
        || matcher.find_overlapping_iter(s).any(|hit| {
            let rule = hit.pattern().as_usize();
            let rest = &s[hit.end()..];
            if rule < FIELDS.len() {
                let value = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
                return value.trim_start().starts_with([':', '=']);
            }
            if rule < FIELDS.len() + FLAGS.len() {
                return rest.starts_with(['=', ' ', '\t']);
            }
            if rule < FIELDS.len() + FLAGS.len() + PROVIDER.len() {
                // All provider-specific rules require at least 20 characters.
                return rest.len() >= 20
                    && rest.as_bytes()[..20].iter().all(|&b| {
                        !b.is_ascii() || b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
                    });
            }
            true
        });
    candidate && marked(s)
}

fn marked(s: &str) -> bool {
    // Prefixed markers are common in environment assignments, but generated
    // system bindings also contain numeric flags ending in _COOKIE or _SECRET.
    // Only skip a complete, explicitly typed numeric flag declaration. A
    // standalone key, string literal, password, URL or bare assignment stays
    // subject to the normal rule. Limit lookaround even on minified input.
    static FLAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^[ \t]*pub const [A-Z][A-Za-z0-9_]+_(?:(?:COOKIE|SECRET):[ \t]*[a-zA-Z0-9_:]+",
            r"|(?:cookie|secret):[ \t]*c_u?(?:long|int))[ \t]*=[ \t]*",
            r"-?(?:0[xX][0-9a-fA-F_]+|[0-9_]+)(?:[iu](?:8|16|32|64|128|size))?",
            r"(?:[ \t]*\+[ \t]*[0-9_]+)?(?:[ \t]+as[ \t]+[A-Za-z0-9_]+)?;[ \t]*\r?$"
        ))
        .unwrap()
    });
    for hit in CREDENTIALS.find_iter(s) {
        if !["_COOKIE:", "_SECRET:", "_cookie:", "_secret:"]
            .iter()
            .any(|key| hit.as_str().starts_with(key))
        {
            return true;
        }
        let start = hit.start();
        let before = &s.as_bytes()[start.saturating_sub(256)..start];
        let first = match before.iter().rposition(|&b| b == b'\n') {
            Some(i) => start - before.len() + i + 1,
            None if start <= 256 => 0,
            _ => return true,
        };
        let after = &s.as_bytes()[start..s.len().min(start + 256)];
        let last = match after.iter().position(|&b| b == b'\n') {
            Some(i) => start + i,
            None if after.len() == s.len() - start => s.len(),
            _ => return true,
        };
        if !FLAG.is_match(&s[first..last]) {
            return true;
        }
    }
    false
}

const SECRET: &str = "Possible credential: no output or snapshot. Redact at source.";
const LONG: &str = "Too many lines or a very long word. Narrow the source first.";

const CONTROL: &str =
    "Unsupported terminal control. Disable terminal formatting or filter at source.";

// Valid input accepts ESC only inside SGR sequences. A precise range
// may include one in full but may never emit an incomplete escape sequence.
fn split_color(s: &str, pos: usize) -> Option<usize> {
    let prefix = &s[..pos];
    prefix.rfind('\x1b').filter(|&i| !prefix[i..].contains('m'))
}

pub fn color_boundary(s: &str, pos: usize) -> bool {
    s.is_char_boundary(pos) && split_color(s, pos).is_none()
}

// Clipping a preview should leave terminal commands intact. Shrink rather
// than extending the fragment into the missing text or past its token cap.
pub(crate) fn intact(s: &str, start: usize, end: usize) -> &str {
    let start = if split_color(s, start).is_some() {
        let Some(until) = s[start..end].find('m') else {
            return "";
        };
        start + until + 1
    } else {
        start
    };
    let end = split_color(s, end).unwrap_or(end);
    &s[start..end]
}

fn invisible(c: char) -> bool {
    matches!(c,'\u{ad}' | '\u{feff}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}')
}

static SGR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;:]*m").unwrap());

pub(crate) fn strip_ansi(text: &str) -> Cow<'_, str> {
    if text.as_bytes().contains(&0x1b) {
        SGR.replace_all(text, "")
    } else {
        Cow::Borrowed(text)
    }
}

/// Search through style changes without moving the reported byte position
/// into a different character of the unmodified source.
pub(crate) fn diagnostic_offset(
    text: &str,
    find: impl FnOnce(&str) -> Option<usize>,
) -> Option<usize> {
    if !text.as_bytes().contains(&0x1b) {
        return find(text);
    }
    let plain = strip_ansi(text);
    let mut at = find(&plain)?;
    for m in SGR.find_iter(text) {
        if m.start() > at {
            break;
        }
        at += m.len();
    }
    Some(at)
}

fn check_spelling(text: &str, literal: bool) -> Result<()> {
    // Match without SGR color sequences so an ANSI transition inside a key
    // can't split a credential marker. The returned bytes stay untouched.
    let plain = strip_ansi(text);
    if literal {
        ensure!(!plain.as_bytes().contains(&0x1b), CONTROL);
    }
    ensure!(!credential(&plain), SECRET);
    if !plain.is_ascii() && plain.contains(invisible) {
        let cleaned = plain.replace(invisible, "");
        ensure!(!credential(&cleaned), SECRET);
    }
    Ok(())
}

fn escaped(s: &str) -> Cow<'_, str> {
    // Inspect common JSON escape spellings, including escaped solidi in
    // connection strings. This is a conservative second pass, not unescaping
    // of the data returned by get.
    static ESC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\\(?:u([0-9a-fA-F]{4})|["/trn])"#).unwrap());
    ESC.replace_all(s, |m: &regex::Captures<'_>| {
        if let Some(hex) = m.get(1) {
            let code = u32::from_str_radix(hex.as_str(), 16).unwrap();
            char::from_u32(code).unwrap_or('\u{fffd}').to_string()
        } else {
            match m[0].as_bytes()[1] {
                b'n' => "\n",
                b'r' => "\r",
                b't' => "\t",
                b'/' => "/",
                _ => "\"",
            }
            .to_owned()
        }
    })
}

pub fn validate(s: &str) -> Result<()> {
    ensure!(s.len() <= MAX, "Over 4 MiB. Narrow the source first.");
    ensure!(
        !s.as_bytes().contains(&0),
        "Expected UTF-8 text, got binary data"
    );
    let mut lines = usize::from(!s.ends_with('\n'));
    let (mut run, mut word, mut last) = (0, 0, '\0');
    for c in s.chars() {
        ensure!(
            !matches!(c,'\u{01}'..='\u{08}'|'\u{0e}'..='\u{1a}'|'\u{1c}'..='\u{1f}'|'\u{7f}'..='\u{9f}'),
            CONTROL
        );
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
    match check_raw_and_escapes(s) {
        // A compact JSON URL and @ in a *different field* can look
        // like one authority to the plain-text regex. Recheck all rules
        // after inserting spaces at verified structural separators. Do
        // this before unescaping: a quote inside a string must never be
        // mistaken for a field boundary. Ambiguous JSON stays rejected.
        Err(err) if s.contains("://") && s.contains('@') => {
            if let Some(spaced) = crate::json::spaced_for_checks(s) {
                check_raw_and_escapes(&spaced)
            } else {
                Err(err)
            }
        }
        result => result,
    }
}

fn check_raw_and_escapes(s: &str) -> Result<()> {
    check_spelling(s, true)?;
    if s.as_bytes().contains(&b'\\') {
        let decoded = escaped(s);
        if matches!(decoded, Cow::Owned(_)) {
            check_spelling(&decoded, false)?;
        }
    }
    Ok(())
}

/// Use the same regular-file checks for single views and streaming reports.
pub fn regular(file: &str) -> Result<std::fs::File> {
    ensure!(
        std::path::Path::new(file).is_file(),
        "Expected a regular file"
    );
    // A path may be replaced by a FIFO between the metadata check
    // and open. Do not block waiting for a writer on a non-file.
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(file)?;
    ensure!(f.metadata()?.is_file(), "Expected a regular file");
    Ok(f)
}

pub fn read(file: &str) -> Result<String> {
    let mut raw = Vec::new();
    if file == "-" {
        let stdin = io::stdin();
        ensure!(!stdin.is_terminal(), "Supply a file or pipe UTF-8 text");
        stdin.lock().take((MAX + 1) as u64).read_to_end(&mut raw)?;
    } else {
        let f = regular(file)?;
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

#[cfg(test)]
mod tests {
    use super::{credential, marked};

    #[test]
    fn both_prefilters_screen_the_same_assignments() {
        for size in [8191, 8192, 8193, 65536] {
            for (snippet, flagged) in [
                ("authoriZation \t: example", true),
                ("EXAMPLE_AuTh_ToKen=example", true),
                ("--api-key value", true),
                ("http://name:example@example.invalid/test", true),
                ("Bearer abcdefghijklmnopqrstuv", true),
                ("api_key is deliberately absent", false),
                ("--tokenizer example", false),
                ("https://example.invalid:8000/@path", false),
            ] {
                let plain = format!("{}{}", " ".repeat(size - snippet.len()), snippet);
                assert_eq!(credential(&plain), flagged, "{size} bytes");
                assert_eq!(marked(&plain), flagged, "{size} bytes");
            }
        }
    }

    #[test]
    fn prefilter_keeps_the_complete_credential_rules() {
        let mut keys = ["authorization", "password", "secret", "cookie"]
            .map(str::to_string)
            .to_vec();
        for sep in ["", "-", "_"] {
            for prefix in [
                "access", "refresh", "github", "gitlab", "npm", "hf", "slack", "discord", "bot",
                "auth", "oauth", "session", "bearer",
            ] {
                keys.push(format!("{prefix}{sep}token"));
            }
            keys.push(format!("api{sep}key"));
            keys.push(format!("client{sep}secret"));
            for other in ["", "-", "_"] {
                keys.push(format!("secret{sep}access{other}key"));
            }
        }
        let mut examined = 0;
        for key in &keys {
            for name in [key.clone(), key.to_uppercase(), format!("ENV_{key}")] {
                for q in ["", "\"", "'"] {
                    for space in ["", " ", "\n\t", "\u{2004}", "\u{a0}", "\u{2028}"] {
                        for sep in [":", "="] {
                            let s = format!("text token\n{name}{q}{space}{sep} example\n");
                            assert!(marked(&s) && credential(&s), "{key}");
                            examined += 1;
                        }
                    }
                }
            }
        }
        assert!(examined > 5000);
        for prefix in [
            "--password",
            "--api-key",
            "--access-token",
            "--client-secret",
            "--auth-token",
            "--token",
        ] {
            for sep in [" ", "\t", "="] {
                let s = format!("cli {prefix}{sep}example");
                assert!(marked(&s) && credential(&s), "{prefix}");
            }
        }
        for prefix in [
            "SK-",
            "ghp_",
            "gho_",
            "ghu_",
            "ghs_",
            "ghr_",
            "GITHUB_PAT_",
            "Bearer ",
            "bearer\t",
        ] {
            let s = format!("{prefix}{}", "n".repeat(26));
            assert!(marked(&s) && credential(&s), "{prefix}");
        }
        for s in [
            "https://user:example@example.invalid",
            "paſſword:x",
            "api_Key:x",
            "PASSWORD\u{3000}=example",
        ] {
            assert!(marked(s) && credential(s));
        }
        for scheme in [
            "http",
            "https",
            "postgresql",
            "postgres",
            "redis",
            "mongodb",
            "mongodb+srv",
            "mysql",
        ] {
            for pair in ["usr:ëxample", "name:test:value", "ü:☀", "%20:abc"] {
                let s = format!(
                    "link http://normal.invalid/x and {scheme}://{pair}@example.invalid/path"
                );
                assert!(marked(&s) && credential(&s));
            }
        }
        for s in ["APİ_KEY: example", "apı_key: example"] {
            assert!(credential(s));
        }
    }
}
