//! Same-file navigation. The inspected module is parsed, never executed.
use crate::navigation::{Entry, Index, fits_index};
use anyhow::{Result, bail, ensure};
use ruff_python_ast::{
    Expr, ExprContext, ModModule, Stmt,
    token::TokenKind,
    visitor::{self, Visitor},
};
use ruff_python_parser::{Mode, Parsed, lexer::lex, parse_module};
use ruff_text_size::Ranged;
use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;

const INVALID: &str = "Invalid or deeply nested Python. Use -q or read the original.";

pub use crate::navigation::Source;

#[derive(Default)]
struct Definitions<'a> {
    path: String,
    total: usize,
    overflow: bool,
    entries: Vec<(String, &'a Stmt)>,
}

impl<'a> Definitions<'a> {
    fn collect(body: &'a [Stmt]) -> Result<Self> {
        let mut defs = Self::default();
        defs.visit_body(body);
        ensure!(
            !defs.overflow,
            "Source too complex to index safely. Use -q or a line range."
        );
        Ok(defs)
    }
}

impl<'a> Visitor<'a> for Definitions<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if self.overflow {
            return;
        }
        let size = self.path.len();
        let name = match stmt {
            Stmt::ClassDef(c) => Some(&c.name),
            Stmt::FunctionDef(f) => Some(&f.name),
            _ => None,
        };
        if let Some(name) = name {
            // Bound expansion before cloning qualified names, even on a
            // large class containing thousands of short methods.
            let length = size + name.as_str().len();
            self.total += length;
            if !fits_index(self.total, self.entries.len(), length) {
                self.overflow = true;
                return;
            }
            self.path.push_str(name.as_str());
            self.entries.push((self.path.clone(), stmt));
            self.path.push('.');
        }
        visitor::walk_stmt(self, stmt);
        self.path.truncate(size);
    }
    // Expressions cannot contain a class or function definition.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

struct Names<'a> {
    prefix: &'a str,
    used: &'a mut HashSet<String>,
}
impl<'a> Visitor<'a> for Names<'_> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(n) if n.ctx == ExprContext::Load => {
                self.used.insert(n.id.to_string());
            }
            Expr::Attribute(a) => {
                if let Expr::Name(n) = a.value.as_ref() {
                    let id = n.id.as_str();
                    let base = if !self.prefix.is_empty() && matches!(id, "self" | "cls") {
                        self.prefix
                    } else {
                        id
                    };
                    self.used.insert(format!("{base}.{}", a.attr.as_str()));
                }
            }
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }
}

fn bound(stmt: &Stmt) -> Vec<&str> {
    let aliases = match stmt {
        Stmt::Import(i) => &i.names,
        Stmt::ImportFrom(i) => &i.names,
        Stmt::Assign(a) => {
            return a
                .targets
                .iter()
                .filter_map(|t| {
                    if let Expr::Name(n) = t {
                        Some(n.id.as_str())
                    } else {
                        None
                    }
                })
                .collect();
        }
        Stmt::AnnAssign(a) => {
            return if let Expr::Name(n) = a.target.as_ref() {
                vec![n.id.as_str()]
            } else {
                Vec::new()
            };
        }
        _ => return Vec::new(),
    };
    aliases
        .iter()
        .map(|a| {
            a.asname
                .as_ref()
                .map(|n| n.as_str())
                .unwrap_or_else(|| a.name.as_str().split('.').next().unwrap())
        })
        .collect()
}

// Bound recursive parser/visitor depth even on adversarially nested sources.
// Count syntax tokens; parentheses in comments and strings do not contribute.
fn check_depth(s: &str) -> Result<()> {
    use TokenKind::*;
    let mut lexer = lex(s, Mode::Module);
    let mut depth = 0usize;
    let mut chain = 0usize;
    let mut total = 0usize;
    loop {
        let token = lexer.next_token();
        match token {
            EndOfFile => break,
            Lpar | Lbrace | Lsqb | Indent => depth += 1,
            Rpar | Rbrace | Rsqb | Dedent => depth = depth.saturating_sub(1),
            Newline | Comma | Semi => chain = 0,
            _ => {}
        }
        chain += 1;
        total += 1;
        ensure!(depth <= 256 && chain <= 2048 && total <= 1_000_000, INVALID);
    }
    Ok(())
}

fn parse(s: &str) -> Result<Parsed<ModModule>> {
    ensure!(
        !s.as_bytes()
            .windows(2)
            .any(|p| p[0] == b'\r' && p[1] != b'\n')
            && !s.ends_with('\r'),
        "Use LF or CRLF for Python source"
    );
    check_depth(s)?;
    parse_module(s).map_err(|_| anyhow::anyhow!(INVALID))
}

fn kind(stmt: &Stmt) -> &'static str {
    if matches!(stmt, Stmt::ClassDef(_)) {
        "class"
    } else {
        "def"
    }
}

pub(crate) fn index(map: &mut Index<'_>) -> Result<()> {
    let parsed = parse(map.text)?;
    for (name, stmt) in Definitions::collect(&parsed.syntax().body)?.entries {
        map.add(Entry {
            name,
            kind: kind(stmt),
            start: stmt.start().into(),
            end: stmt.end().into(),
        })?;
    }
    Ok(())
}

pub fn source(s: &str, names: &[String], related: bool) -> Result<Source> {
    let parsed = parse(s)?;
    let tree = parsed.syntax();
    let mut offsets = vec![0];
    offsets.extend(s.match_indices('\n').map(|(i, _)| i + 1));
    let span = |node: &Stmt| {
        let a = offsets.partition_point(|&p| p <= usize::from(node.start()));
        let b = offsets.partition_point(|&p| p < usize::from(node.end()));
        (a, b)
    };
    let defs = Definitions::collect(&tree.body)?;
    let mut out = Source::default();
    let mut selected = HashSet::new();
    let requested: BTreeSet<_> = names.iter().map(String::as_str).collect();
    let mut missing = requested.clone();
    let mut used = HashSet::new();
    let mut last = 0;
    for (key, stmt) in &defs.entries {
        let (a, b) = span(stmt);
        if names.is_empty() {
            writeln!(out.body, "{a}-{b} {} {key}", kind(stmt))?;
            continue;
        }
        let (prefix, short) = key.rsplit_once('.').unwrap_or(("", key.as_str()));
        if !requested.contains(key.as_str()) && !requested.contains(short) {
            continue;
        }
        missing.remove(key.as_str());
        missing.remove(short);
        if related {
            selected.insert(stmt.range());
            if !prefix.is_empty() {
                used.insert(prefix.to_owned());
            }
            Names {
                prefix,
                used: &mut used,
            }
            .visit_stmt(stmt);
        }
        if b <= last {
            continue;
        }
        out.spans.push((a, b));
        writeln!(out.body, "{a}-{b} {key}")?;
        out.body
            .push_str(&s[offsets[a - 1]..offsets.get(b).copied().unwrap_or(s.len())]);
        out.body.push('\n');
        last = b;
    }
    out.missing = missing.len();
    if out.body.is_empty() {
        out.body = "No matching Python definitions\n".into();
        return Ok(out);
    }
    if !missing.is_empty() {
        let text = missing.into_iter().collect::<Vec<_>>().join(", ");
        out.body.insert_str(0, &format!("Not found: {text}\n"));
    }
    if related && !used.is_empty() {
        let mut found = BTreeSet::new();
        let mut visit = |name: &str, stmt: &Stmt| {
            if used.contains(name) && !selected.contains(&stmt.range()) {
                let (a, b) = span(stmt);
                found.insert((a, b, name.to_owned()));
            }
        };
        for (key, stmt) in &defs.entries {
            visit(key, stmt);
        }
        for stmt in &tree.body {
            for name in bound(stmt) {
                visit(name, stmt);
            }
        }
        if !found.is_empty() {
            out.hints
                .push_str("Possible same-file references (static names only)\n");
            for (a, b, name) in found {
                writeln!(out.hints, "L{a}:{b} {name}")?;
            }
        }
    }
    if out.body.len() > 64 * 1024 * 1024 {
        bail!(INVALID);
    }
    Ok(out)
}
