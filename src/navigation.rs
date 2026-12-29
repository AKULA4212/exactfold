//! Same-file navigation. No imports, subprocesses or language servers.
//! Extension hints are small, fixed names. No filenames are stored.
use crate::{markdown, python, text};
use anyhow::{Result, ensure};
use clap::ValueEnum;
use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, ValueEnum)]
pub enum Language {
    #[default]
    #[value(alias = "py")]
    Python,
    #[value(alias = "md")]
    Markdown,
    #[value(alias = "patch")]
    Diff,
    #[value(alias = "rs")]
    Rust,
    #[value(name = "javascript", alias = "js", alias = "jsx")]
    JavaScript,
    #[value(name = "typescript", alias = "ts")]
    TypeScript,
    Tsx,
    Go,
    Lua,
    #[value(alias = "sh")]
    Bash,
    C,
    #[value(alias = "c++")]
    Cpp,
    Java,
}

impl Language {
    pub fn from_path(name: &str) -> Option<Self> {
        let path = Path::new(name);
        if matches!(
            path.file_name()?.to_str()?,
            ".bashrc" | ".bash_profile" | ".bash_aliases"
        ) {
            return Some(Self::Bash);
        }
        let ext = path.extension()?.to_str()?;
        if ext == "C" || ext == "H" {
            return Some(Self::Cpp);
        }
        Some(match ext.to_ascii_lowercase().as_str() {
            "py" | "pyi" | "pyw" => Self::Python,
            "md" | "markdown" | "mdown" | "mkd" => Self::Markdown,
            "diff" | "patch" => Self::Diff,
            "rs" => Self::Rust,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "go" => Self::Go,
            "lua" => Self::Lua,
            "sh" | "bash" => Self::Bash,
            "c" | "h" => Self::C,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "inl" => Self::Cpp,
            "java" => Self::Java,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Markdown => "markdown",
            Self::Diff => "diff",
            Self::Rust => "rust",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::Go => "go",
            Self::Lua => "lua",
            Self::Bash => "bash",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Java => "java",
        }
    }

    /// A patch piped from Git has no extension to remember on disk.
    pub fn infer(hint: Option<Self>, s: &str) -> Self {
        hint.unwrap_or_else(|| {
            if s.starts_with("diff --git ") {
                Self::Diff
            } else {
                Self::Python
            }
        })
    }

    pub fn stored(name: &str) -> Option<Self> {
        Self::value_variants()
            .iter()
            .copied()
            .find(|lang| lang.as_str() == name)
    }

    pub fn source(self, s: &str, names: &[String], related: bool) -> Result<Source> {
        for name in names {
            crate::input::validate(name)?;
            ensure!(
                !name.trim().is_empty()
                    && name.len() <= 4096
                    && !name.chars().any(char::is_control),
                "Invalid selection name"
            );
        }
        if self == Self::Diff {
            ensure!(!related, "--related applies to code, not patch files");
            return crate::patch::selection(s, names);
        }
        if self == Self::Python {
            ensure!(names.iter().all(|n| valid_python(n)), "Invalid Python name");
            return python::source(s, names, related);
        }
        self.index(s, names, related, None)?.finish(related)
    }

    pub(crate) fn index<'a>(
        self,
        s: &'a str,
        names: &[String],
        related: bool,
        focus: Option<&[(usize, usize)]>,
    ) -> Result<Index<'a>> {
        #[cfg(not(feature = "syntax"))]
        let _ = focus;
        ensure!(self != Self::Diff, "Use -s PATH or -L for Git patches");
        let mut map = Index::new(s, self, names);
        if self == Self::Python {
            python::index(&mut map)?;
            return Ok(map);
        }
        ensure!(
            !s.as_bytes()
                .windows(2)
                .any(|p| p[0] == b'\r' && p[1] != b'\n')
                && !s.ends_with('\r'),
            "Use LF or CRLF for source navigation"
        );
        if self == Self::Markdown {
            ensure!(!related, "--related applies to code, not Markdown headings");
            markdown::index(&mut map)?;
        } else {
            #[cfg(feature = "syntax")]
            crate::syntax::index(&mut map, related, focus)?;
            #[cfg(not(feature = "syntax"))]
            anyhow::bail!(
                "{} needs a build with the syntax feature. Use -q.",
                self.as_str()
            );
        }
        Ok(map)
    }
}

pub fn valid_python(name: &str) -> bool {
    name.split('.').all(|segment| {
        let mut chars = segment.chars();
        chars
            .next()
            .is_some_and(|c| c == '_' || unicode_ident::is_xid_start(c))
            && chars.all(unicode_ident::is_xid_continue)
    })
}

#[derive(Default)]
pub struct Source {
    pub body: String,
    pub spans: Vec<(usize, usize)>,
    // Optional byte ranges for exact clips, including single-line definitions
    // in minified programs. Python keeps its existing whole-line behavior.
    pub fragments: Vec<(usize, usize)>,
    pub hints: String,
    pub missing: usize,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub name: String,
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
}

impl Entry {
    // Keep indentation and the original line ending when possible.
    // Don't pull unrelated functions into a one-line selection.
    pub(crate) fn clip(&self, text: &str, first: usize, next: usize) -> (usize, usize) {
        let start = if text[first..self.start].trim().is_empty() {
            first
        } else {
            self.start
        };
        let end = if matches!(text[self.end..next].trim(), "" | ";") {
            next
        } else {
            self.end
        };
        (start, end)
    }
}

pub(crate) fn fits_index(total: usize, entries: usize, name: usize) -> bool {
    total <= 8 * 1024 * 1024 && entries < 65_536 && name <= 4096
}

pub(crate) struct Index<'a> {
    pub text: &'a str,
    pub lang: Language,
    pub entries: Vec<Entry>,
    pub references: HashSet<String>,
    names: BTreeSet<String>,
    selected: Vec<usize>,
    missing: BTreeSet<String>,
    total: usize,
}

impl<'a> Index<'a> {
    fn new(text: &'a str, lang: Language, names: &[String]) -> Self {
        let names = names
            .iter()
            .map(|s| match lang {
                Language::Markdown => text::fold_case(s.trim()),
                Language::Rust | Language::Cpp => s.replace("::", "."),
                Language::Lua => s.replace(':', "."),
                _ => s.clone(),
            })
            .collect::<BTreeSet<_>>();
        Self {
            text,
            lang,
            entries: Vec::new(),
            references: HashSet::new(),
            missing: names.clone(),
            names,
            selected: Vec::new(),
            total: 0,
        }
    }

    pub fn add(&mut self, entry: Entry) -> Result<bool> {
        self.total += entry.name.len();
        ensure!(
            fits_index(self.total, self.entries.len(), entry.name.len())
                && entry.start < entry.end
                && self.text.get(entry.start..entry.end).is_some(),
            "Source too complex to index safely. Use -q or a line range."
        );
        let index = self.entries.len();
        let key = entry.name.as_str();
        let mut selected = false;
        if !self.names.is_empty() {
            let mut accept = |name: &str| {
                if self.names.contains(name) {
                    self.missing.remove(name);
                    selected = true;
                }
            };
            if self.lang == Language::Markdown {
                let name = text::fold_case(key);
                accept(&name);
                accept(&markdown::slug(&name));
            } else {
                accept(key);
                if let Some((_, short)) = key.rsplit_once('.') {
                    accept(short);
                }
            }
        }
        if selected {
            self.selected.push(index);
        }
        self.entries.push(entry);
        Ok(selected)
    }

    fn finish(self, related: bool) -> Result<Source> {
        let mut offsets = vec![0];
        offsets.extend(self.text.match_indices('\n').map(|(i, _)| i + 1));
        let span = |e: &Entry| {
            let first = offsets.partition_point(|&p| p <= e.start);
            let last = offsets.partition_point(|&p| p < e.end);
            (first, last)
        };
        let mut out = Source {
            missing: self.missing.len(),
            ..Default::default()
        };
        if self.names.is_empty() {
            for e in &self.entries {
                let (a, b) = span(e);
                writeln!(out.body, "{a}-{b} {} {}", e.kind, e.name)?;
            }
        } else {
            let mut selected = self
                .selected
                .iter()
                .map(|&i| &self.entries[i])
                .collect::<Vec<_>>();
            selected.sort_by_key(|e| (e.start, std::cmp::Reverse(e.end)));
            let mut end = 0;
            for e in selected {
                if e.end <= end {
                    continue;
                }
                let (a, b) = span(e);
                let start;
                (start, end) = e.clip(
                    self.text,
                    offsets[a - 1],
                    offsets.get(b).copied().unwrap_or(self.text.len()),
                );
                out.spans.push((a, b));
                out.fragments.push((start, end));
                writeln!(out.body, "{a}-{b} {}", e.name)?;
                out.body.push_str(&self.text[start..end]);
                if !out.body.ends_with('\n') {
                    out.body.push('\n');
                }
            }
        }
        if out.body.is_empty() {
            let what = if self.lang == Language::Markdown {
                "headings"
            } else {
                "definitions"
            };
            writeln!(out.body, "No matching {} {what}", self.lang.as_str())?;
            return Ok(out);
        }
        if !self.missing.is_empty() {
            let text = self.missing.into_iter().collect::<Vec<_>>().join(", ");
            out.body.insert_str(0, &format!("Not found: {text}\n"));
        }
        if related {
            let mut hints = BTreeSet::new();
            for e in &self.entries {
                let short = e.name.rsplit('.').next().unwrap();
                if !self.references.contains(short) {
                    continue;
                }
                let i = out
                    .fragments
                    .partition_point(|&(start, _)| start <= e.start);
                if i > 0 && e.end <= out.fragments[i - 1].1 {
                    continue;
                }
                let (a, b) = span(e);
                hints.insert((a, b, &e.name));
            }
            if !hints.is_empty() {
                out.hints
                    .push_str("Possible same-file references (static names only)\n");
                for (a, b, name) in hints {
                    writeln!(out.hints, "L{a}:{b} {name}")?;
                }
            }
        }
        Ok(out)
    }
}
