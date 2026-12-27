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
}
