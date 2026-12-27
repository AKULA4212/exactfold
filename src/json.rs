//! JSON display retains member order and the original spelling of every
//! number. Duplicate keys, lone surrogates and ambiguous structures fall back
//! to plain text. A JSON Pointer must always address the unmodified snapshot.
use crate::{Row, quote};
use anyhow::{Result, bail, ensure};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

enum Value<'a> {
    Atom(&'a str),
    Text(Cow<'a, str>),
    Object(Vec<(Cow<'a, str>, Value<'a>)>),
    Array(Vec<Value<'a>>),
}

struct Parser<'a> {
    s: &'a str,
}
impl<'a> Parser<'a> {
    fn ws(&mut self) {
        self.s = self.s.trim_start_matches([' ', '\n', '\r', '\t']);
    }
    fn eat(&mut self, pattern: &str) -> bool {
        if let Some(t) = self.s.strip_prefix(pattern) {
            self.s = t;
            true
        } else {
            false
        }
    }
    fn string(&mut self) -> Option<Cow<'a, str>> {
        let full = self.s;
        if !self.eat("\"") {
            return None;
        }
        let mut quoted = false;
        let mut escaped = false;
        for (i, &c) in self.s.as_bytes().iter().enumerate() {
            if c < 32 {
                return None;
            }
            if escaped {
                escaped = false;
                continue;
            }
            if c == b'\\' {
                escaped = true;
                quoted = true;
            }
            if c == b'"' {
                self.s = &full[i + 2..];
                return if quoted {
                    serde_json::from_str::<String>(&full[..i + 2])
                        .ok()
                        .map(Cow::Owned)
                } else {
                    Some(Cow::Borrowed(&full[1..i + 1]))
                };
            }
        }
        None
    }
    fn digits(&mut self) -> Option<()> {
        let rest = self.s.trim_start_matches(|c: char| c.is_ascii_digit());
        if self.s.len() == rest.len() {
            return None;
        }
        self.s = rest;
        Some(())
    }
    fn number(&mut self) -> Option<Value<'a>> {
        let start = self.s;
        self.eat("-");
        if !self.eat("0") {
            self.digits()?;
        }
        if self.eat(".") {
            self.digits()?;
        }
        if self.eat("e") || self.eat("E") {
            if !self.eat("+") {
                self.eat("-");
            }
            self.digits()?;
        }
        Some(Value::Atom(&start[..start.len() - self.s.len()]))
    }
    fn value(&mut self, depth: usize) -> Option<Value<'a>> {
        if depth > 256 {
            return None;
        }
        self.ws();
        match self.s.as_bytes().first()? {
            b'"' => Some(Value::Text(self.string()?)),
            b'{' => {
                self.s = &self.s[1..];
                self.ws();
                let mut obj = Vec::new();
                if self.eat("}") {
                    return Some(Value::Object(obj));
                }
                let mut seen = HashSet::new();
                loop {
                    let key = self.string()?;
                    if !seen.insert(key.clone()) {
                        return None;
                    }
                    self.ws();
                    if !self.eat(":") {
                        return None;
                    }
                    obj.push((key, self.value(depth + 1)?));
                    self.ws();
                    if self.eat("}") {
                        break;
                    }
                    if !self.eat(",") {
                        return None;
                    }
                    self.ws();
                }
                Some(Value::Object(obj))
            }
            b'[' => {
                self.s = &self.s[1..];
                self.ws();
                let mut arr = Vec::new();
                if self.eat("]") {
                    return Some(Value::Array(arr));
                }
                loop {
                    arr.push(self.value(depth + 1)?);
                    self.ws();
                    if self.eat("]") {
                        break;
                    }
                    if !self.eat(",") {
                        return None;
                    }
                }
                Some(Value::Array(arr))
            }
            b'n' if self.eat("null") => Some(Value::Atom("null")),
            b'f' if self.eat("false") => Some(Value::Atom("false")),
            b't' if self.eat("true") => Some(Value::Atom("true")),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }
}

fn parse(s: &str) -> Option<Value<'_>> {
    let mut p = Parser { s };
    let obj = p.value(0)?;
    p.ws();
    p.s.is_empty().then_some(obj)
}

/// Separate structural punctuation for credential checks. Only accept a
/// complete unambiguous JSON document. Never change a byte inside a string.
/// In particular, preserve escapes, URL credentials and number spellings.
pub(crate) fn spaced_for_checks(s: &str) -> Option<String> {
    if !s.trim_start().starts_with(['{', '[']) {
        return None;
    }
    parse(s)?;
    let (mut quoted, mut escape) = (false, false);
    let mut spaced = String::with_capacity(s.len());
    for c in s.chars() {
        spaced.push(c);
        match c {
            _ if escape => escape = false,
            '\\' if quoted => escape = true,
            '"' => quoted = !quoted,
            ',' | ':' if !quoted => spaced.push(' '),
            _ => {}
        }
    }
    Some(spaced)
}

impl Value<'_> {
    fn emit(&self, out: &mut String, empty_at: Option<&[&str]>) {
        if empty_at == Some(&[]) {
            out.push_str("[]");
            return;
        }
        match self {
            Self::Text(t) => out.push_str(&quote(t)),
            Self::Atom(a) => out.push_str(a),
            Self::Array(list) => {
                out.push('[');
                for (i, v) in list.iter().enumerate() {
                    if i != 0 {
                        out.push(',');
                    }
                    v.emit(out, None);
                }
                out.push(']');
            }
            Self::Object(list) => {
                out.push('{');
                for (i, (k, v)) in list.iter().enumerate() {
                    if i != 0 {
                        out.push(',');
                    }
                    out.push_str(&quote(k));
                    out.push(':');
                    v.emit(
                        out,
                        empty_at.and_then(|path| (path[0] == k).then_some(&path[1..])),
                    );
                }
                out.push('}');
            }
        }
    }
    fn compact(&self) -> String {
        let mut out = String::new();
        self.emit(&mut out, None);
        out
    }
    fn child(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(obj) => obj.iter().find(|(k, _)| k == key).map(|p| &p.1),
            Self::Array(arr)
                if key.len() <= 9
                    && (key == "0" || !key.starts_with('0'))
                    && key.bytes().all(|c| c.is_ascii_digit()) =>
            {
                arr.get(key.parse::<usize>().ok()?)
            }
            _ => None,
        }
    }
}

pub fn pointer(s: &str, path: &str) -> Result<String> {
    ensure!(
        path.is_empty() || path.starts_with('/'),
        "Use a JSON pointer such as /results/0/name"
    );
    let keys = path.split('/').skip(1);
    for key in keys.clone() {
        ensure!(
            key.split('~').skip(1).all(|p| p.starts_with(['0', '1'])),
            "Use a JSON pointer such as /results/0/name"
        );
    }
    let Some(value) = parse(s) else {
        bail!("Expected unambiguous UTF-8 JSON with unique keys");
    };
    let mut v = &value;
    for key in keys {
        let decoded = key.replace("~1", "/").replace("~0", "~");
        v = v
            .child(&decoded)
            .ok_or_else(|| anyhow::anyhow!("JSON pointer does not exist"))?;
    }
    Ok(v.compact() + "\n")
}

type Selected<'a> = (Vec<&'a str>, &'a [Value<'a>]);
fn nested<'a>(obj: &'a Value<'a>) -> Option<Selected<'a>> {
    fn visit<'a>(node: &'a Value<'a>, path: &mut Vec<&'a str>, best: &mut Option<Selected<'a>>) {
        match node {
            Value::Array(a) if a.len() >= 3 && matches!(a[0], Value::Object(_)) => {
                if best.as_ref().is_none_or(|x| a.len() > x.1.len()) {
                    *best = Some((path.clone(), a));
                }
            }
            Value::Object(kvs) if path.len() < 6 => {
                for (key, v) in kvs {
                    path.push(key);
                    visit(v, path, best);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut best = None;
    visit(obj, &mut Vec::new(), &mut best);
    best
}

fn fields<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    format!(
        "[{}]",
        names.into_iter().map(quote).collect::<Vec<_>>().join(",")
    )
}

fn tables(rows: &[Value], wrapper: &str, mut consider: impl FnMut(String)) -> bool {
    if rows.len() < 3 {
        return false;
    }
    let mut groups = HashMap::new();
    let mut objects = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let Value::Object(obj) = row else {
            return false;
        };
        let keys: Vec<&str> = obj.iter().map(|(k, _)| k.as_ref()).collect();
        let freq = groups.entry(keys).or_insert((0, i));
        freq.0 += 1;
        objects.push(obj);
    }
    let (keys, (n, first)) = groups
        .into_iter()
        .max_by_key(|(_, (n, idx))| (*n, std::cmp::Reverse(*idx)))
        .unwrap();
    if keys.is_empty() || keys.len() > 256 || n < 3 || n * 2 < rows.len() {
        return false;
    }
    let uniform = n == rows.len();
    let mut out = String::from(wrapper);
    if !uniform {
        out.push_str("Only arrays use these columns. Other objects are intact.\n");
    }
    out.push_str("columns ");
    out.push_str(&fields(keys.iter().copied()));
    out.push('\n');
    for (row, obj) in rows.iter().zip(&objects) {
        if obj.iter().map(|(k, _)| k.as_ref()).eq(keys.iter().copied()) {
            out.push('[');
            for (i, (_, v)) in obj.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                v.emit(&mut out, None);
            }
            out.push(']');
        } else {
            row.emit(&mut out, None);
        }
        out.push('\n');
    }
    consider(out);
    if !uniform || rows.len() < 8 || keys.len() < 2 {
        return true;
    }
    let mut fixed = Vec::new();
    let mut varying = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let v = objects[first][i].1.compact();
        if v.chars().count() >= 12 && objects.iter().skip(1).all(|obj| obj[i].1.compact() == v) {
            fixed.push(format!("{}:{v}", quote(key)));
        } else {
            varying.push(i);
        }
    }
    if fixed.is_empty() || varying.is_empty() {
        return true;
    }
    let mut out = format!(
        "{wrapper}fixed per row {{{}}}\ncolumns {}\n",
        fixed.join(","),
        fields(varying.iter().map(|&i| keys[i]))
    );
    for obj in objects {
        out.push('[');
        for (j, &col) in varying.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            obj[col].1.emit(&mut out, None);
        }
        out.push_str("]\n");
    }
    consider(out);
    true
}

pub fn candidates(s: &str, mut consider: impl FnMut(&'static str, String)) -> bool {
    if let Some(root) = parse(s) {
        match &root {
            Value::Array(items) => {
                tables(items, "", |v| consider("JSON", v));
            }
            Value::Object(_) => {
                if let Some((path, arr)) = nested(&root) {
                    let mut wrapper = format!(
                        "restore rows at key path {}\n",
                        fields(path.iter().copied())
                    );
                    root.emit(&mut wrapper, Some(&path));
                    wrapper.push('\n');
                    tables(arr, &wrapper, |v| consider("JSON", v));
                }
            }
            _ => return false,
        }
        consider("JSON", root.compact() + "\n");
        return true;
    }
    let mut items = Vec::new();
    for line in s.trim_matches([' ', '\n', '\r', '\t']).split('\n') {
        if !line.trim_start().starts_with('{') {
            return false;
        }
        let Some(obj) = parse(line) else {
            return false;
        };
        items.push(obj);
    }
    tables(&items, "", |v| consider("JSONL", v))
}

fn segment(key: &str) -> String {
    format!("/{}", key.replace('~', "~0").replace('/', "~1"))
}

pub fn rows(s: &str) -> Option<Vec<Row<'static>>> {
    if !s.trim_start().starts_with(['[', '{']) {
        return None;
    }
    let root = parse(s)?;
    let (path, records) = nested(&root)?;
    if records.len() > 100000 {
        return None;
    }
    let mut rows = Vec::new();
    let mut cursor = &root;
    let mut prefix = String::new();
    for key in path {
        let Value::Object(fields) = cursor else {
            return None;
        };
        for (name, node) in fields {
            if key != name {
                let label = prefix.clone() + &segment(name);
                if !valid_label(&label) || rows.len() + records.len() >= 100000 {
                    return None;
                }
                rows.push(Row::new(label, node.compact()));
            }
        }
        cursor = cursor.child(key)?;
        prefix.push_str(&segment(key));
        if prefix.chars().count() > 24 || !valid_label(&prefix) {
            return None;
        }
    }
    for (i, node) in records.iter().enumerate() {
        rows.push(Row::new(format!("{prefix}/{i}"), node.compact()));
    }
    Some(rows)
}

fn valid_label(label: &str) -> bool {
    use unicode_general_category::{GeneralCategory::*, get_general_category};
    label.chars().count() <= 32
        && !label.contains('|')
        && label.chars().all(|c| {
            c == ' '
                || !matches!(
                    get_general_category(c),
                    Control
                        | Format
                        | PrivateUse
                        | Unassigned
                        | SpaceSeparator
                        | LineSeparator
                        | ParagraphSeparator
                )
        })
}
