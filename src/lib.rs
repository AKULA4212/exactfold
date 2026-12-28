//! Shared machinery for the ExactFold command-line program.
pub mod aliases;
pub mod compact;
mod index;
pub mod locations;
mod templates;
pub mod tokens;
pub use tokens::count;
pub mod diff;
mod edits;
pub mod input;
pub mod json;
pub mod storage;
pub const MAX: usize = 4 * 1024 * 1024;
use std::borrow::Cow;
pub fn lines(s: &str) -> Vec<&str> {
    s.split_inclusive('\n').collect()
}

pub fn quote(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap()
        .replace('\u{2028}', r"\u2028")
        .replace('\u{2029}', r"\u2029")
}
#[derive(Debug)]
pub struct Row<'a> {
    pub label: String,
    pub text: Cow<'a, str>,
    pub mate: Option<usize>,
}
impl<'a> Row<'a> {
    pub fn new(label: String, text: impl Into<Cow<'a, str>>) -> Self {
        Self {
            label,
            text: text.into(),
            mate: None,
        }
    }
}
pub mod budget;
mod evidence;
pub mod issues;
mod markdown;
pub mod navigation;
mod patch;
pub mod position;
pub mod python;
pub mod ranges;
mod rank;
pub mod render;
pub mod repeat;
#[cfg(feature = "syntax")]
mod syntax;
pub mod text;
mod toolchains;
