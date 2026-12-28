//! Syntax-aware, non-executing navigation with bounded iterative traversal.
//! This is an index of common declarations, not a type checker.
use crate::navigation::{Entry, Index, Language};
use anyhow::{Result, bail, ensure};
use std::ops::ControlFlow;
use tree_sitter::{Node, ParseOptions, Parser};

const COMPLEX: &str = "Source too complex to parse safely. Use -q or a line range.";

fn grammar(lang: Language) -> tree_sitter::Language {
    match lang {
        Language::Rust => tree_sitter_rust::LANGUAGE,
        Language::JavaScript => tree_sitter_javascript::LANGUAGE,
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
        Language::Go => tree_sitter_go::LANGUAGE,
        Language::Bash => tree_sitter_bash::LANGUAGE,
        Language::Lua => tree_sitter_lua::LANGUAGE,
        Language::C => tree_sitter_c::LANGUAGE,
        Language::Cpp => tree_sitter_cpp::LANGUAGE,
        Language::Java => tree_sitter_java::LANGUAGE,
        Language::Python | Language::Markdown | Language::Diff => unreachable!(),
    }
    .into()
}

struct Frame<'a> {
    node: Node<'a>,
    start: usize,
    leading: Option<usize>,
    prefix: usize,
    wraps: bool,
}

// Check once per parent. Documentation comments are extra nodes, not
// siblings that should detach a single declaration from its wrapper.
fn wraps(n: Node<'_>) -> bool {
    match n.kind() {
        "export_statement" | "template_declaration" | "expression_statement" => true,
        "lexical_declaration"
        | "variable_declaration"
        | "ambient_declaration"
        | "type_declaration"
        | "var_declaration"
        | "var_spec_list"
        | "const_declaration" => {
            n.named_child_count() == 1
                || n.named_children(&mut n.walk())
                    .filter(|c| !c.is_extra())
                    .take(2)
                    .count()
                    == 1
        }
        _ => false,
    }
}

fn attached(lang: Language, n: Node<'_>, s: &str) -> bool {
    match n.kind() {
        "attribute_item" | "decorator" => true,
        "line_comment" | "block_comment" | "comment" => {
            let text = &s[n.byte_range()];
            // Doxygen's trailing markers describe the preceding item.
            if matches!(lang, Language::C | Language::Cpp)
                && (text.starts_with("///<") || text.starts_with("/**<"))
            {
                return false;
            }
            if lang == Language::Rust {
                return text.starts_with("///") && !text.starts_with("////")
                    || text.starts_with("/**") && !text.starts_with("/***") && text != "/**/";
            }
            let doc =
                text.starts_with("///") || text.starts_with("/**") || text.starts_with("--- ");
            // A comment at the end of a statement belongs to that line.
            // Inspect only this node's physical line, once for each doc.
            if doc && (text.starts_with("///") || text.starts_with("--- ")) {
                let col = n.start_position().column;
                return s[n.start_byte() - col..n.start_byte()].trim().is_empty();
            }
            doc
        }
        _ => false,
    }
}

fn reference(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "field_identifier"
            | "type_identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "shorthand_property_identifier"
            | "namespace_identifier"
            | "word"
            | "variable_name"
    )
}

// A standalone call with a block callback often contains the whole test
// or route. Also handle TypeScript's global augmentation. Neither should
// change the names or hierarchy that an outline or -s can look up.
fn extra_scope(n: Node<'_>, start: usize, text: &str) -> Option<Entry> {
    if n.kind() == "ambient_declaration" && n.children(&mut n.walk()).any(|c| c.kind() == "global")
    {
        return Some(Entry {
            name: "global".into(),
            kind: "module",
            start,
            end: n.end_byte(),
        });
    }
    if n.kind() != "expression_statement" {
        return None;
    }
    let call = n.named_child(0)?;
    if call.kind() != "call_expression" {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    if !args.named_children(&mut cursor).any(|arg| {
        matches!(
            arg.kind(),
            "arrow_function" | "function_expression" | "generator_function"
        ) && arg
            .child_by_field_name("body")
            .is_some_and(|body| body.kind() == "statement_block")
    }) {
        return None;
    }
    let function = call.child_by_field_name("function")?;
    // In test.each(cases)(name, fn), keep the test as the unit without
    // including the table values in the receipt.
    let callee = if function.kind() == "call_expression" {
        function
            .child_by_field_name("function")
            .and_then(|f| value(f, text))
            .filter(|s| {
                s.ends_with(".each")
                    && matches!(s.split('.').next(), Some("it" | "test" | "specify"))
            })
    } else {
        value(function, text)
    };
    let callee = callee
        .filter(|s| {
            s.len() <= 96
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'$'))
        })
        .unwrap_or("(expression)");
    Some(Entry {
        name: callee.into(),
        kind: "call",
        start,
        end: n.end_byte(),
    })
}

pub(super) fn index(
    map: &mut Index<'_>,
    related: bool,
    focus: Option<(usize, usize)>,
) -> Result<()> {
    let text = map.text;
    let lang = map.lang;
    let mut parser = Parser::new();
    parser.set_language(&grammar(lang))?;
    // A deterministic operation budget also stops pathological error recovery.
    let mut remaining = (16_384 + text.len() / 2).min(300_000);
    let mut progress = |_: &tree_sitter::ParseState| {
        if remaining == 0 {
            return ControlFlow::Break(());
        }
        remaining -= 1;
        ControlFlow::Continue(())
    };
    let tree = parser
        .parse_with_options(
            &mut |offset, _| text.as_bytes().get(offset..).unwrap_or_default(),
            None,
            Some(ParseOptions::new().progress_callback(&mut progress)),
        )
        .ok_or_else(|| anyhow::anyhow!(COMPLEX))?;
    if tree.root_node().has_error() {
        let mut bad = tree.root_node();
        for _ in 0..512 {
            if bad.is_error() || bad.is_missing() {
                break;
            }
            let mut walk = bad.walk();
            let Some(child) = bad
                .children(&mut walk)
                .find(|n| n.has_error() || n.is_error() || n.is_missing())
            else {
                break;
            };
            bad = child;
        }
        bail!(
            "Cannot parse {} near line {}. Check --lang or use -q.",
            lang.as_str(),
            bad.start_position().row + 1
        );
    }
    let mut cursor = tree.walk();
    let mut stack: Vec<Frame<'_>> = Vec::new();
    let mut prefix = String::new();
    let mut selected_to = 0;
    let mut visits = 0;
    loop {
        visits += 1;
        ensure!(visits <= 1_000_000 && stack.len() <= 512, COMPLEX);
        let n = cursor.node();
        let kind = n.kind();
        let mut start = n.start_byte();
        let saved = prefix.len();
        if let Some(parent) = stack.last_mut() {
            if attached(lang, n, text) {
                parent.leading.get_or_insert(start);
            } else if !n.is_extra()
                && let Some(at) = parent.leading.take()
            {
                // A trailing comment on an attribute must not consume
                // the pending docs before the actual declaration.
                start = at;
            }
        }
        // The entire file was parsed and checked above. For one location
        // only its containing subtrees can contribute names. Still visit the
        // children of export/declaration wrappers and track leading comments.
        let relevant = focus.is_none_or(|(a, b)| {
            start < b && n.end_byte() > a || stack.last().is_some_and(|frame| frame.wraps)
        });
        if relevant && n.is_named() && !n.is_extra() {
            if let Some((a, b)) = focus
                && start < b
                && n.end_byte() > a
                && matches!(
                    lang,
                    Language::JavaScript | Language::TypeScript | Language::Tsx
                )
                && let Some(entry) = extra_scope(n, start, text)
            {
                map.add(entry)?;
            }
            if related
                && n.start_byte() < selected_to
                && reference(kind)
                && n.end_byte() - n.start_byte() <= 4096
            {
                map.references.insert(text[n.byte_range()].to_owned());
            }
            if let Some((what, name)) = definition(lang, n, text, &stack) {
                ensure!(name.len() <= 4096, COMPLEX);
                if !name.is_empty() && !name.chars().any(char::is_control) {
                    let mut end = n.end_byte();
                    // Include export, template, local declaration and decorator wrappers.
                    for frame in stack.iter().rev() {
                        if !frame.wraps {
                            break;
                        }
                        start = frame.start;
                        end = frame.node.end_byte();
                    }
                    if !prefix.is_empty() {
                        prefix.push('.');
                    }
                    prefix.push_str(&name);
                    if map.add(Entry {
                        name: prefix.clone(),
                        kind: what,
                        start,
                        end,
                    })? {
                        selected_to = selected_to.max(n.end_byte());
                    }
                }
            }
        }
        if relevant && cursor.goto_first_child() {
            stack.push(Frame {
                node: n,
                start,
                leading: None,
                prefix: saved,
                wraps: wraps(n),
            });
            continue;
        }
        prefix.truncate(saved);
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(());
            }
            prefix.truncate(stack.pop().unwrap().prefix);
        }
    }
}

fn value<'a>(n: Node<'_>, s: &'a str) -> Option<&'a str> {
    let v = s.get(n.byte_range())?.trim();
    if v.is_empty() || v.len() > 4096 || v.chars().any(char::is_control) {
        return None;
    }
    Some(v)
}

/// Peel pointer, reference, generic and qualified type wrappers without
/// confusing a type argument or receiver variable with its declared type.
fn type_name<'a>(mut n: Node<'_>, s: &'a str) -> Option<&'a str> {
    for _ in 0..64 {
        match n.kind() {
            "identifier"
            | "type_identifier"
            | "field_identifier"
            | "primitive_type"
            | "namespace_identifier"
            | "self"
            | "primitive_type_identifier" => return value(n, s),
            "scoped_type_identifier"
            | "scoped_identifier"
            | "qualified_identifier"
            | "template_type"
            | "template_function" => n = n.child_by_field_name("name")?,
            "pointer_type" | "parenthesized_type" | "parameter_list" => n = n.named_child(0)?,
            _ => n = n.child_by_field_name("type")?,
        }
    }
    None
}

type Def = (&'static str, String);
fn definition(lang: Language, n: Node<'_>, s: &str, stack: &[Frame<'_>]) -> Option<Def> {
    let named = |kind| Some((kind, value(n.child_by_field_name("name")?, s)?.to_owned()));
    match lang {
        Language::Rust => match n.kind() {
            "function_item" | "function_signature_item" => named("fn"),
            "struct_item" => named("struct"),
            "enum_item" => named("enum"),
            "trait_item" => named("trait"),
            "mod_item" => named("mod"),
            "macro_definition" => named("macro"),
            "impl_item" => Some((
                "impl",
                type_name(n.child_by_field_name("type")?, s)?.to_owned(),
            )),
            "type_item" | "associated_type" => named("type"),
            "const_item" => named("const"),
            "static_item" => named("static"),
            "union_item" => named("union"),
            _ => None,
        },
        Language::Go => match n.kind() {
            "function_declaration" => named("func"),
            "method_declaration" => {
                let owner = type_name(n.child_by_field_name("receiver")?, s)?;
                let (_, key) = named("method")?;
                Some(("method", format!("{owner}.{key}")))
            }
            "method_elem" => named("method"),
            "type_spec" | "type_alias" => named("type"),
            "const_spec" | "var_spec"
                if stack.len() <= 2
                    || matches!(stack,[_,_,list] if list.node.kind()=="var_spec_list") =>
            {
                named(if n.kind() == "const_spec" {
                    "const"
                } else {
                    "var"
                })
            }
            _ => None,
        },
        Language::JavaScript | Language::TypeScript | Language::Tsx => javascript(n, s, stack),
        Language::Bash if n.kind() == "function_definition" => named("function"),
        Language::Lua => lua(n, s),
        Language::C | Language::Cpp => c_family(n, s),
        Language::Java => match n.kind() {
            "class_declaration" => named("class"),
            "annotation_type_declaration" => named("annotation"),
            "interface_declaration" => named("interface"),
            "enum_declaration" => named("enum"),
            "record_declaration" => named("record"),
            "method_declaration" => named("method"),
            "constructor_declaration" | "compact_constructor_declaration" => named("constructor"),
            _ => None,
        },
        _ => None,
    }
}

fn callable(mut n: Node<'_>) -> Option<&'static str> {
    for _ in 0..12 {
        match n.kind() {
            "arrow_function"
            | "function_expression"
            | "generator_function"
            | "function_definition" => return Some("fn"),
            "object" | "table_constructor" => return Some("object"),
            "class" => return Some("class"),
            "parenthesized_expression" | "as_expression" | "satisfies_expression" => {
                n = n.named_child(0)?
            }
            _ => return None,
        }
    }
    None
}

fn javascript(n: Node<'_>, s: &str, stack: &[Frame<'_>]) -> Option<Def> {
    let field = |key| n.child_by_field_name(key);
    let from = |kind, key| Some((kind, value(field(key)?, s)?.to_owned()));
    match n.kind() {
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            from("fn", "name")
        }
        "class_declaration" | "abstract_class_declaration" => from("class", "name"),
        "interface_declaration" => from("interface", "name"),
        "type_alias_declaration" => from("type", "name"),
        "enum_declaration" => from("enum", "name"),
        "internal_module" | "module" => from("module", "name"),
        "method_definition" | "method_signature" | "abstract_method_signature" => {
            from("method", "name")
        }
        "variable_declarator" if field("name")?.kind() == "identifier" => {
            let at_top = stack.iter().all(|p| {
                matches!(
                    p.node.kind(),
                    "program"
                        | "export_statement"
                        | "lexical_declaration"
                        | "variable_declaration"
                        | "ambient_declaration"
                )
            });
            let what = field("value")
                .and_then(callable)
                .or(at_top.then_some("binding"))?;
            from(what, "name")
        }
        "field_definition" => from(callable(field("value")?)?, "property"),
        "public_field_definition" => from(callable(field("value")?)?, "name"),
        "pair" => from(callable(field("value")?)?, "key"),
        "assignment_expression" => from(callable(field("right")?)?, "left"),
        "export_statement" if field("value").is_some() => {
            Some((callable(field("value")?)?, "default".into()))
        }
        _ => None,
    }
}

fn lua(n: Node<'_>, s: &str) -> Option<Def> {
    let (kind, key) = match n.kind() {
        "function_declaration" => ("function", n.child_by_field_name("name")?),
        "assignment_statement" => {
            let vars = n.named_child(0)?;
            let exprs = n.named_child(1)?;
            if vars.named_child_count() != 1 || exprs.named_child_count() != 1 {
                return None;
            }
            (callable(exprs.named_child(0)?)?, vars.named_child(0)?)
        }
        "field" => (
            callable(n.child_by_field_name("value")?)?,
            n.child_by_field_name("name")?,
        ),
        _ => return None,
    };
    Some((kind, value(key, s)?.replace(':', ".")))
}

fn c_family(n: Node<'_>, s: &str) -> Option<Def> {
    let named = |kind| Some((kind, value(n.child_by_field_name("name")?, s)?.to_owned()));
    let (what, mut key) = match n.kind() {
        "function_definition" => ("fn", n.child_by_field_name("declarator")?),
        "type_definition" => ("type", n.child_by_field_name("declarator")?),
        "alias_declaration" => return named("type"),
        "namespace_definition" => return named("namespace"),
        "preproc_def" | "preproc_function_def" => return named("macro"),
        "class_specifier" if n.child_by_field_name("body").is_some() => return named("class"),
        "struct_specifier" if n.child_by_field_name("body").is_some() => return named("struct"),
        "enum_specifier" if n.child_by_field_name("body").is_some() => return named("enum"),
        "union_specifier" if n.child_by_field_name("body").is_some() => return named("union"),
        _ => return None,
    };
    let mut name = String::new();
    for _ in 0..64 {
        match key.kind() {
            "qualified_identifier" => {
                let owner = type_name(key.child_by_field_name("scope")?, s)?;
                name.push_str(owner);
                name.push('.');
                key = key.child_by_field_name("name")?;
            }
            "identifier" | "type_identifier" | "field_identifier" | "destructor_name"
            | "operator_name" => {
                name.push_str(value(key, s)?);
                return Some((what, name));
            }
            "template_function" => key = key.child_by_field_name("name")?,
            "parenthesized_declarator" | "reference_declarator" => key = key.named_child(0)?,
            _ => key = key.child_by_field_name("declarator")?,
        }
    }
    None
}
