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

struct Parser<'a, 'b> {
    s: &'a str,
    fields: Option<&'b mut crate::templates::Fields>,
}
impl<'a> Parser<'a, '_> {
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
        let before = self.s.len();
        let value = match self.s.as_bytes().first()? {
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
        }?;
        if let Some(fields) = &mut self.fields
            && matches!(value, Value::Text(_) | Value::Atom(_))
        {
            fields.scalar(before, self.s.len());
        }
        Some(value)
    }
}

fn parse(s: &str) -> Option<Value<'_>> {
    parse_record(s, None)
}

fn parse_record<'a>(
    s: &'a str,
    fields: Option<&mut crate::templates::Fields>,
) -> Option<Value<'a>> {
    let mut p = Parser { s, fields };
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
    // An escaped newline, SGR sequence or Unicode scalar can hide a
    // diagnostic in the serialized text. Check the decoded field itself.
    fn diagnostic(&self) -> bool {
        match self {
            Self::Text(value) => value
                .split(['\n', '\r'])
                .any(|line| line.len() >= 4 && crate::text::protect(line)),
            Self::Object(pairs) => pairs.iter().any(|(_, v)| v.diagnostic()),
            Self::Array(list) => list.iter().any(Self::diagnostic),
            Self::Atom(_) => false,
        }
    }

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

/// Compile the path once. Relative columns are reused for every member of an array.
struct Pointer<'a>(Vec<Cow<'a, str>>);

impl<'a> Pointer<'a> {
    fn new(path: &'a str) -> Result<Self> {
        const GUIDE: &str = "Use a JSON pointer such as /results/0/name";
        ensure!(path.is_empty() || path.starts_with('/'), GUIDE);
        let mut keys = Vec::new();
        for key in path.split('/').skip(1) {
            ensure!(keys.len() < 256, "JSON pointer exceeds the supported depth");
            keys.push(if key.contains('~') {
                ensure!(
                    key.split('~').skip(1).all(|p| p.starts_with(['0', '1'])),
                    GUIDE
                );
                Cow::Owned(key.replace("~1", "/").replace("~0", "~"))
            } else {
                Cow::Borrowed(key)
            });
        }
        Ok(Self(keys))
    }

    fn lookup<'b, 's>(&self, root: &'b Value<'s>) -> Option<&'b Value<'s>> {
        self.0.iter().try_fold(root, |v, key| v.child(key))
    }
}

fn document(s: &str) -> Result<Value<'_>> {
    parse(s).ok_or_else(|| anyhow::anyhow!("Expected unambiguous UTF-8 JSON with unique keys"))
}

pub fn pointer(s: &str, path: &str) -> Result<String> {
    let path = Pointer::new(path)?;
    let value = document(s)?;
    let v = path
        .lookup(&value)
        .ok_or_else(|| anyhow::anyhow!("JSON pointer does not exist"))?;
    Ok(v.compact() + "\n")
}

/// A batch is strict, including rows beyond the current page. Overlapping
/// subtrees would multiply the size of the document when copied.
#[derive(Clone, Copy)]
pub struct Projection<'a> {
    pub paths: &'a [&'a str],
    pub each: Option<&'a str>,
    pub skip: usize,
}

pub(crate) struct Projected {
    pub body: String,
    /// Byte offsets just after each complete row, before the next comma.
    pub ends: Vec<usize>,
}

impl Projection<'_> {
    pub(crate) fn project(self, s: &str) -> Result<Projected> {
        ensure!(
            (1..=64).contains(&self.paths.len()),
            "Select 1 to 64 JSON pointers"
        );
        ensure!(
            self.each.is_some() || self.skip == 0,
            "Skipping rows requires an array"
        );
        // A column name can be shown even for an empty array.
        for path in self.paths {
            crate::input::validate(path)?;
        }
        let paths = self
            .paths
            .iter()
            .map(|p| Pointer::new(p))
            .collect::<Result<Vec<_>>>()?;
        for (i, p) in paths.iter().enumerate() {
            ensure!(
                paths[..i]
                    .iter()
                    .all(|q| !p.0.starts_with(&q.0) && !q.0.starts_with(&p.0)),
                "Choose distinct JSON pointers without parent/child overlap"
            );
        }
        let root = document(s)?;
        let mut body = String::new();
        let mut ends = Vec::new();
        if let Some(array) = self.each {
            let Some(Value::Array(rows)) = Pointer::new(array)?.lookup(&root) else {
                bail!("Expected a JSON array at the selected pointer")
            };
            ensure!(self.skip <= rows.len(), "Row offset exceeds array length");
            body.push_str("{\"columns\":");
            body.push_str(&fields(self.paths.iter().copied()));
            body.push_str(",\"rows\":[");
            for (i, row) in rows.iter().enumerate() {
                if i > self.skip {
                    body.push(',');
                }
                if i >= self.skip {
                    body.push('[');
                }
                for (j, path) in paths.iter().enumerate() {
                    let Some(v) = path.lookup(row) else {
                        bail!("Missing JSON field in array element {i}, column {}", j + 1);
                    };
                    if i >= self.skip {
                        if j > 0 {
                            body.push(',');
                        }
                        v.emit(&mut body, None);
                    }
                }
                if i >= self.skip {
                    body.push(']');
                    ends.push(body.len());
                }
            }
            body.push_str("]}\n");
        } else {
            body.push('{');
            for (i, path) in paths.iter().enumerate() {
                let Some(v) = path.lookup(&root) else {
                    bail!("JSON pointer {} does not exist", i + 1);
                };
                if i != 0 {
                    body.push(',');
                }
                body.push_str(&quote(self.paths[i]));
                body.push(':');
                v.emit(&mut body, None);
            }
            body.push_str("}\n");
        }
        Ok(Projected { body, ends })
    }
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

fn tables(
    rows: &[Value],
    wrapper: &str,
    literal: &[Option<&str>],
    mut consider: impl FnMut(String),
) -> bool {
    if rows.len() < 3 {
        return false;
    }
    let mut groups = HashMap::new();
    let mut objects = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let Value::Object(obj) = row else {
            return false;
        };
        objects.push(obj);
        if literal.get(i).is_some_and(Option::is_some) {
            continue;
        }
        let keys: Vec<&str> = obj.iter().map(|(k, _)| k.as_ref()).collect();
        let freq = groups.entry(keys).or_insert((0, i));
        freq.0 += 1;
    }
    let Some((keys, (n, first))) = groups
        .into_iter()
        .max_by_key(|(_, (n, idx))| (*n, std::cmp::Reverse(*idx)))
    else {
        return false;
    };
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
    for (i, (row, obj)) in rows.iter().zip(&objects).enumerate() {
        if let Some(Some(line)) = literal.get(i) {
            out.push_str(line);
        } else if obj.iter().map(|(k, _)| k.as_ref()).eq(keys.iter().copied()) {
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
    let mut positions = Vec::new();
    let mut varying = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let v = objects[first][i].1.compact();
        if v.chars().count() >= 12
            && !crate::text::protect(key)
            && !objects[first][i].1.diagnostic()
            && objects.iter().skip(1).all(|obj| obj[i].1.compact() == v)
        {
            positions.push(i + 1);
            fixed.push(format!("{}:{v}", quote(key)));
        } else {
            varying.push(i);
        }
    }
    if fixed.is_empty() || varying.is_empty() {
        return true;
    }
    // A non-leading fixed field needs its original column number. Otherwise
    // the same view could expand to records with different key order.
    let order = if positions.iter().copied().eq(1..=fixed.len()) {
        String::new()
    } else {
        format!("fixed positions (1-based) {positions:?}\n")
    };
    let mut out = format!(
        "{wrapper}fixed per row {{{}}}\n{order}columns {}\n",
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

pub fn candidates(s: &str, consider: impl FnMut(&'static str, String)) -> bool {
    guarded(s, false, consider).is_some()
}

/// Return the rows that must also stay literal in a phrase dictionary.
/// None means the input was not a supported JSON or JSONL document.
pub(crate) fn guarded(
    s: &str,
    check_aliases: bool,
    mut consider: impl FnMut(&'static str, String),
) -> Option<Vec<std::ops::Range<usize>>> {
    if let Some(root) = parse(s) {
        match &root {
            Value::Array(items) => {
                tables(items, "", &[], |v| consider("JSON", v));
            }
            Value::Object(_) => {
                if let Some((path, arr)) = nested(&root) {
                    let mut wrapper = format!(
                        "restore rows at key path {}\n",
                        fields(path.iter().copied())
                    );
                    root.emit(&mut wrapper, Some(&path));
                    wrapper.push('\n');
                    tables(arr, &wrapper, &[], |v| consider("JSON", v));
                }
            }
            _ => return None,
        }
        consider("JSON", root.compact() + "\n");
        let mut protected = Vec::new();
        if check_aliases && s.len() <= crate::aliases::MAX_SOURCE && root.diagnostic() {
            protected.push(0..s.len());
        }
        return Some(protected);
    }
    let mut items = Vec::new();
    let data = s.trim_matches([' ', '\n', '\r', '\t']);
    let mut layouts = crate::templates::Templates::new(s, data);
    let mut fields = crate::templates::Fields::default();
    let mut offset = s.len() - s.trim_start_matches([' ', '\n', '\r', '\t']).len();
    let mut protected = Vec::new();
    let mut literal = Vec::new();
    for raw in data.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if !line.trim_start().starts_with('{') {
            return None;
        }
        fields.reset(line);
        let obj = parse_record(line, layouts.as_ref().map(|_| &mut fields))?;
        let sensitive = obj.diagnostic();
        literal.push(sensitive.then_some(line));
        if sensitive {
            protected.push(offset..offset + line.len());
        } else if let Some(groups) = &mut layouts {
            groups.add(items.len(), line, &fields);
        }
        offset += raw.len() + 1;
        items.push(obj);
    }
    let table = tables(&items, "", &literal, |v| consider("JSONL", v));
    let template = layouts.and_then(|m| m.render(s, items.len()));
    let recognized = table || template.is_some() || !protected.is_empty();
    if let Some(view) = template {
        consider("JSONL templates", view);
    }
    recognized.then_some(protected)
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

#[test]
fn skipping_unused_alias_guards_keeps_json_candidates_and_jsonl_diagnostics() {
    for s in [
        r#"{"message":"line\nFATAL: no config"}"#,
        "{\"message\":\"done\"}\n{\"message\":\"line\\nFATAL: no config\"}\n",
    ] {
        let mut yes = Vec::new();
        let mut no = Vec::new();
        let guarded_rows = guarded(s, true, |k, v| yes.push((k, v))).unwrap();
        let unguarded_rows = guarded(s, false, |k, v| no.push((k, v))).unwrap();
        assert_eq!(yes, no);
        assert_eq!(guarded_rows.len(), 1);
        if s.contains('\n') {
            assert_eq!(unguarded_rows, guarded_rows);
        } else {
            assert!(unguarded_rows.is_empty());
        }
    }
}
