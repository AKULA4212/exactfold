// Convert the pinned o200k_base vocabulary into a read-only lookup table once.
// The executable references the table in-place, without a decoder or a cache.
#[path = "src/index.rs"]
mod index;

use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/index.rs");
    let enc = tiktoken::get_encoding("o200k_base").unwrap();
    let mut check = Sha256::new();
    let mut slots = vec![0u32; index::SLOTS];
    let mut entries = vec![0];
    // The scanner fast path counts every 1..=3 digit decimal piece as
    // one token. Include leading zeroes in this build-time invariant.
    let mut decimals = std::collections::BTreeSet::new();
    for rank in 0..199998u32 {
        let bytes = enc.token_bytes(rank).expect("missing vocabulary rank");
        assert!((1..=128).contains(&bytes.len()));
        let len = bytes.len() as u8;
        if len <= 3 && bytes.iter().all(u8::is_ascii_digit) {
            decimals.insert(bytes.to_vec());
        }
        check.update([len]);
        check.update(bytes);
        let mut i = index::hash(bytes);
        while slots[i] != 0 {
            i = (i + 1) % index::SLOTS;
        }
        slots[i] = entries.len() as u32;
        entries.push(len);
        entries.extend_from_slice(&rank.to_le_bytes()[..3]);
        entries.extend_from_slice(bytes);
    }
    assert_eq!(decimals.len(), 10 + 100 + 1000, "missing decimal pieces");
    // SHA-256 of (length:u8, bytes) in rank order, from OpenAI tiktoken 0.14.0.
    let digest: [u8; 32] = check.finalize().into();
    let digest: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        digest,
        "bac143fe7fe950090c6e4ed9a2f80de5412a92495758b52becbbe5a7eea25ecb"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(
        out.join("slots"),
        slots
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    fs::write(out.join("vocabulary"), entries).unwrap();
    marker_table(&out);
    diagnostic_table(&out);
}

// CLI commands run in fresh processes. Build the ASCII prefilter once,
// keeping every overlapping match, including --password and its suffix.
// Only the cheap necessary conditions use this table. The authoritative
// Unicode patterns and structural checks still run in input.rs.
fn marker_table(out: &std::path::Path) {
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
    let groups = [FIELDS, FLAGS, PROVIDER, FIXED];
    let tags: Vec<u16> = groups
        .iter()
        .enumerate()
        .flat_map(|(i, set)| std::iter::repeat_n(1 << (9 + i), set.len()))
        .collect();
    table::<512, 32>(
        out.join("markers.rs"),
        groups.into_iter().flatten().copied(),
        &tags,
    );
}

// These literal diagnostic phrases are used in both complete views and
// previews. There are no suffix overlaps in this set. A tag is the match
// length, so the byte position is recoverable without a second search.
fn diagnostic_table(out: &std::path::Path) {
    const TERMS: &[&str] = &[
        "command not found",
        "no such file or directory",
        "undefined reference to",
        "undefined symbol:",
        "undefined symbols for architecture",
        "could not resolve host",
        "connection refused",
        "connection reset by peer",
        "no space left on device",
        "read-only file system",
        "too many open files",
        "out of memory",
        "not enough memory",
        "segmentation fault",
        "killed by signal",
        "stack overflow",
        "panicked at ",
        "cannot find module",
        "cannot find package",
        "cannot import name",
        "cannot open shared object",
        "не найден файл",
        "не удается найти",
        "нет места на диске",
        "Не найден файл",
        "Не удается найти",
        "Нет места на диске",
    ];
    let tags = TERMS
        .iter()
        .map(|s| {
            assert!(!s.is_empty() && s.len() < 64);
            assert!(TERMS.iter().all(|other| {
                other.len() >= s.len()
                    || !s
                        .to_ascii_lowercase()
                        .ends_with(&other.to_ascii_lowercase())
            }));
            (s.len() as u16) << 10
        })
        .collect::<Vec<_>>();
    table::<1024, 64>(out.join("diagnostics.rs"), TERMS.iter().copied(), &tags);
    fs::write(
        out.join("diagnostic_phrases.rs"),
        format!("const TERMS:&[&str]=&{TERMS:?};\n"),
    )
    .unwrap();
}

fn table<'a, const STATES: usize, const WIDTH: usize>(
    out: PathBuf,
    words: impl IntoIterator<Item = &'a str>,
    tags: &[u16],
) {
    use aho_corasick::{Anchored, automaton::Automaton, dfa::DFA};
    use std::collections::HashMap;
    // States occupy the low bits. The caller encodes its output tags
    // above those bits. The table layout is deterministic across targets.
    assert!(STATES.is_power_of_two() && STATES <= 65536 && WIDTH <= 256);
    assert!(tags.iter().all(|tag| usize::from(*tag) & (STATES - 1) == 0));
    let machine = DFA::builder()
        .ascii_case_insensitive(true)
        .build(words)
        .unwrap();
    let start = machine.start_state(Anchored::No).unwrap();
    let mut keys = HashMap::from([(start, 0u16)]);
    let mut states = vec![start];
    let mut columns = vec![[0u16; STATES]; 256];
    let mut row = 0;
    while row < states.len() {
        for byte in u8::MIN..=u8::MAX {
            let next = machine.next_state(Anchored::No, states[row], byte);
            let id = *keys.entry(next).or_insert_with(|| {
                assert!(states.len() < STATES, "widen marker state indices");
                states.push(next);
                (states.len() - 1) as u16
            });
            let mut cell = id;
            if machine.is_match(next) {
                for n in 0..machine.match_len(next) {
                    cell |= tags[machine.match_pattern(next, n).as_usize()];
                }
            }
            columns[byte as usize][row] = cell;
        }
        row += 1;
    }
    // Merge byte columns only when all their transitions and tags agree.
    // Using insertion order makes this independent of randomized map keys.
    let mut used = HashMap::new();
    let mut classes = [0u8; 256];
    let mut next = vec![[0u16; WIDTH]; STATES];
    for (byte, column) in columns.into_iter().enumerate() {
        let index = used.len();
        let k = *used.entry(column).or_insert(index);
        assert!(k < WIDTH, "widen marker alphabet indices");
        classes[byte] = k as u8;
        for (row, value) in column.into_iter().enumerate() {
            next[row][k] = value;
        }
    }
    fs::write(
        out,
        format!(
            "static CLASS: [u8; 256] = {classes:?};\nstatic NEXT: [[u16; {WIDTH}]; {STATES}] = {next:?};\n"
        ),
    )
    .unwrap();
}
