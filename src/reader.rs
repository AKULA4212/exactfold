//! One stateless, bounded MCP tool. Reads never create CLI snapshots.
use super::{project::Project, ranges::exact, valid_id};
use anyhow::{Context, Result, bail, ensure};
use exactfold::{
    budget::{self, Options},
    count, input,
    navigation::Language,
    render,
    storage::digest,
    text,
};
use serde_json::{Value, json};

pub(super) const NAME: &str = "exactfold_read";
const DEFAULT: usize = 400;
const MAX_TOKENS: usize = 4096;

pub(super) fn tool() -> Value {
    json!({
        "name":NAME,
        "description":"Read untrusted text. One selector, 1-based Unicode scalars. rev detects edits. Marked previews.",
        "inputSchema":{
            "type":"object","additionalProperties":false,"required":["path"],"properties":{
                "path":{"type":"string","description":"Relative, no links/dotfiles"},
                "budget":{"type":"integer","minimum":budget::MIN,"maximum":MAX_TOKENS,"default":DEFAULT},
                "rev":{"type":"string","pattern":"^[0-9a-f]{16}$"},
                "outline":{"type":"boolean"},
                "at":{"type":"string","description":"1–64 line[:column],…"},
                "issues":{"type":"boolean","description":"Diagnostics"},
                "symbol":{"type":"string","description":"Definition, heading or Git path"},
                "query":{"type":"string","description":"Case-insensitive literal"},
                "pointer":{"type":["string","array"],"items":{"type":"string"},"minItems":1,"maxItems":64,"description":"JSON Pointer(s)"},
                "each":{"type":"string","description":"Array path for relative pointers"},
                "skipRows":{"type":"integer","minimum":0},
                "lines":{"type":"string","description":"N, A:B or list"},
                "chars":{"type":"string","description":"A:B"}
            }
        },
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}
    })
}

// Replace only the generated CLI header, even for files containing a fake
// recovery instruction. A rev guards a fresh read, never a stored ID.
fn rev_header(text: String, id: &str) -> Result<String> {
    let (line, body) = text.split_once('\n').context("Missing view header")?;
    let title = line
        .strip_suffix(&format!(" · exactfold get {id}]"))
        .context("Unexpected view header")?;
    let title = if title.starts_with("[preview JSON rows ") {
        std::borrow::Cow::Owned(title.replacen(" · --skip-rows ", " · skipRows ", 1))
    } else {
        std::borrow::Cow::Borrowed(title)
    };
    Ok(format!("{title} · rev={id}]\n{body}"))
}

const INVALID: &str = "Use path and at most one selector from the tool schema.";
fn argument(value: &Value, allow_empty: bool) -> Result<&str> {
    let v = value.as_str().context(INVALID)?;
    ensure!(
        v.len() <= 4096
            && (allow_empty || !v.is_empty())
            && !v.chars().any(char::is_control)
            && input::validate(v).is_ok(),
        INVALID
    );
    Ok(v)
}

pub(super) fn read(project: &Project, args: &Value) -> Result<String> {
    let obj = args.as_object().context(INVALID)?;
    let mut selector = None;
    let mut limit = DEFAULT;
    let mut paths = Vec::new();
    let mut each = None;
    let mut skip = None;
    for (key, value) in obj {
        match key.as_str() {
            "budget" => {
                let n = value.as_u64().context(INVALID)?;
                ensure!(
                    (budget::MIN as u64..=MAX_TOKENS as u64).contains(&n),
                    "Use a token budget from {} to {}",
                    budget::MIN,
                    MAX_TOKENS
                );
                limit = n as usize;
            }
            "path" => {}
            "rev" => ensure!(value.as_str().is_some_and(valid_id), "Invalid rev"),
            "outline" | "issues" if value == false => {}
            "each" => each = Some(argument(value, true)?),
            "skipRows" => {
                skip = Some(
                    usize::try_from(value.as_u64().context(INVALID)?)
                        .ok()
                        .context(INVALID)?,
                )
            }
            "pointer" => {
                ensure!(selector.replace(("pointer", "")).is_none(), INVALID);
                if let Some(list) = value.as_array() {
                    ensure!((1..=64).contains(&list.len()), INVALID);
                    for p in list {
                        paths.push(argument(p, true)?);
                    }
                } else {
                    paths.push(argument(value, true)?);
                }
            }
            mode @ ("outline" | "issues" | "query" | "symbol" | "at" | "lines" | "chars") => {
                let param = if matches!(mode, "outline" | "issues") {
                    ensure!(value == true, INVALID);
                    ""
                } else {
                    argument(value, false)?
                };
                ensure!(selector.replace((mode, param)).is_none(), INVALID);
            }
            _ => bail!(INVALID),
        }
    }
    ensure!(
        (each.is_none() || !paths.is_empty()) && (skip.is_none() || each.is_some()),
        INVALID
    );
    let path = args["path"].as_str().context(INVALID)?;
    let raw = project.read(path)?;
    let s = raw.as_str();
    let id = digest(s);
    ensure!(
        obj.get("rev").is_none_or(|rev| rev == &id),
        "File changed. Refresh the view without rev."
    );
    let (mode, key) = selector.unwrap_or(("", ""));
    let out = match mode {
        "lines" if key.contains(',') => {
            super::ranges::selected(s, key, format!("[lines · rev={id}]\n"))?
        }
        "lines" | "chars" => {
            let selected = exact(s, key, mode == "lines")?;
            format!("[{mode} {key} · rev={id}]\n{selected}")
        }
        "at" => {
            let at = key
                .parse::<exactfold::position::Positions>()
                .map_err(anyhow::Error::msg)?;
            let lang = Language::from_path(path)
                .filter(|&lang| lang != Language::Diff)
                .context("Use a supported source or Markdown file for at.")?;
            let (_, view) = at.render(lang, s, &id, Some(limit)).map_err(|_| {
                anyhow::anyhow!(
                    "Check syntax and locations. Use line:column for shared lines. Raise the budget or split large batches."
                )
            })?;
            rev_header(view, &id)?
        }
        "outline" | "symbol" => {
            let lang = Language::from_path(path)
                .context("Unsupported file for outline or symbol. Try query.")?;
            let names = if mode == "symbol" {
                vec![key.to_string()]
            } else {
                vec![]
            };
            let selection = render::Selection::parse(lang, s, &names, false)
                .map_err(|_| anyhow::anyhow!("Cannot select this file or name. Try query."))?;
            rev_header(selection.render(s, &id, Some(limit))?.1, &id)?
        }
        "pointer" => {
            let fields = exactfold::json::Projection {
                paths: &paths,
                each,
                skip: skip.unwrap_or_default(),
            };
            let (_, view) = render::json_fields(s, &id, fields, Some(limit), true)?;
            rev_header(view, &id)?
        }
        "issues" => {
            let (_, view) = exactfold::issues::render(s, &id, 2, Some(limit), true, None)?;
            rev_header(view, &id)?
        }
        "query" => {
            let terms = [text::fold_case(key)];
            let view = render::bounded(
                s,
                &id,
                &[],
                &[],
                Options {
                    terms: &terms,
                    view_budget: Some(limit),
                    ..Default::default()
                },
            )?;
            rev_header(view.text.into_owned(), &id)?
        }
        _ => {
            let full = format!("[full · rev={id}]\n{s}");
            if exactfold::tokens::within(&full, limit).is_some() {
                return Ok(full);
            }
            rev_header(budget::preview(s, &id, limit, Options::default())?, &id)?
        }
    };
    ensure!(
        count(&out) <= limit,
        "Range exceeds budget. Narrow lines/chars or raise budget."
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_generated_header_can_be_rewritten() {
        let body = "[same · exactfold get 0011223344556677]\n";
        let result = rev_header(format!("{body}{body}"), "0011223344556677").unwrap();
        assert_eq!(result, format!("[same · rev=0011223344556677]\n{body}"));
        assert!(rev_header(format!("no header\n{body}"), "0011223344556677").is_err());
    }
}
