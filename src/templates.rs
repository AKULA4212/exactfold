//! Factor repeated JSON Lines layouts without serializing their values.
//! The existing strict JSON parser supplies the byte ranges of scalar values.
//! Every gap (including keys, spacing and delimiters) must match literally.
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

const MAX_FIELDS: usize = 24;
const MAX_SHAPES: usize = 512;
const MAX_PATTERNS: usize = 6;
const MAX_TOTAL: usize = 96 * 1024;

#[derive(Default)]
pub(super) struct Fields {
    bytes: usize,
    slots: Vec<Range<usize>>,
}

impl Fields {
    pub fn reset(&mut self, line: &str) {
        self.bytes = line.len();
        self.slots.clear();
    }
    pub fn scalar(&mut self, before: usize, after: usize) {
        // Keep one overflow slot, so a wide record is never mistaken for a
        // narrow record whose suffix happens to contain literal values.
        if self.slots.len() <= MAX_FIELDS {
            self.slots.push(self.bytes - before..self.bytes - after);
        }
    }
}

struct Row<'a> {
    index: usize,
    values: Vec<&'a str>,
}

#[derive(Default)]
pub(super) struct Templates<'a> {
    groups: HashMap<Vec<&'a str>, Vec<Row<'a>>>,
    total: usize,
}

impl<'a> Templates<'a> {
    pub fn new(source: &str, trimmed: &str) -> Option<Self> {
        let body = source
            .strip_suffix("\r\n")
            .or_else(|| source.strip_suffix('\n'))
            .unwrap_or(source);
        // Keep blank lines and outer whitespace out of the format. The final
        // row may have no terminator. Inner rows may mix LF and CRLF.
        (source.len() >= 240
            && body == trimmed
            && source.as_bytes().iter().filter(|&&b| b == b'\n').count() <= 32_768)
            .then(Self::default)
    }

    pub fn add(&mut self, index: usize, line: &'a str, fields: &Fields) {
        let size = fields.slots.len();
        if !(1..=MAX_FIELDS).contains(&size)
            || self.total + size > MAX_TOTAL
            || line.contains('\r')
            || crate::text::protect(line)
        {
            return;
        }
        let mut start = 0;
        let mut values = Vec::with_capacity(size);
        let mut gaps = Vec::with_capacity(size + 1);
        for span in &fields.slots {
            gaps.push(&line[start..span.start]);
            values.push(&line[span.clone()]);
            start = span.end;
        }
        gaps.push(&line[start..]);
        let length: usize = gaps.iter().map(|s| s.len()).sum();
        if !(18..=768).contains(&length)
            || (self.groups.len() >= MAX_SHAPES && !self.groups.contains_key(&gaps))
        {
            return;
        }
        self.groups
            .entry(gaps)
            .or_default()
            .push(Row { index, values });
        self.total += size;
    }

    pub fn render(self, s: &str, count: usize) -> Option<String> {
        let mut patterns: Vec<_> = self
            .groups
            .into_iter()
            .filter_map(|(gaps, rows)| Pattern::new(gaps, rows))
            .collect();
        if patterns.is_empty() {
            return None;
        }
        patterns.sort_unstable_by_key(|p| (std::cmp::Reverse(p.gain), p.rows[0].index));
        patterns.truncate(MAX_PATTERNS);
        let mut out = String::from("Each bare ? takes the next value from the matching row\n");
        // Index borrowed values, then emit the rows once in input order.
        // Do not allocate an intermediate encoded string for each record.
        let mut replacements = vec![None; count];
        for (marker, p) in ('A'..='Z').zip(&patterns) {
            writeln!(out, "{marker} {}", p.spec).unwrap();
            for row in &p.rows {
                *replacements.get_mut(row.index)? = Some((marker, &p.varying, &row.values));
            }
        }
        out.push_str("--\n");
        let mut lines = s.split_inclusive('\n');
        for replace in replacements {
            let line = lines.next()?;
            if let Some((marker, varying, values)) = replace {
                out.push(marker);
                out.push_str(" [");
                for (j, &i) in varying.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    out.push_str(values[i]);
                }
                out.push(']');
                if line.ends_with("\r\n") {
                    out.push_str("\r\n");
                } else if line.ends_with('\n') {
                    out.push('\n');
                }
            } else {
                out.push_str(line);
            }
        }
        // A parser with different line boundaries must never truncate the suffix.
        lines.next().is_none().then_some(out)
    }
}

struct Pattern<'a> {
    spec: String,
    varying: Vec<usize>,
    rows: Vec<Row<'a>>,
    gain: usize,
}

impl<'a> Pattern<'a> {
    fn new(gaps: Vec<&str>, rows: Vec<Row<'a>>) -> Option<Self> {
        if rows.len() < 3 {
            return None;
        }
        let first = &rows[0].values;
        let mut spec = String::new();
        let mut varying = Vec::new();
        for (i, &v) in first.iter().enumerate() {
            spec.push_str(gaps[i]);
            // Repeated short tags such as "match" can stay in the template.
            // Keep individual signs, exponent spellings, booleans and nulls.
            if v.starts_with('"')
                && v.len() <= 120
                && rows.iter().skip(1).all(|row| row.values[i] == v)
            {
                spec.push_str(v);
            } else {
                spec.push('?');
                varying.push(i);
            }
        }
        spec.push_str(gaps.last()?);
        if varying.is_empty() || varying.len() > 16 || spec.len() > 1024 {
            return None;
        }
        // Estimate only the order of the layouts. The ordinary renderer
        // tokenizes the full result with all headers before accepting it.
        let gain = spec.len().saturating_sub(5 + varying.len() * 2) * (rows.len() - 1);
        (gain >= 40).then_some(Self {
            spec,
            varying,
            rows,
            gain,
        })
    }
}
