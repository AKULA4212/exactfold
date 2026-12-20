"""Static Python source navigation. Never import or execute the inspected file."""

import ast
from collections import defaultdict
from dataclasses import dataclass

from _exactfold_diff import lines_of


class SourceError(ValueError):
    """The input cannot be safely indexed using Python's line numbers."""


@dataclass
class SourceView:
    body: str
    spans: list[tuple[int, int]]
    hints: str = ""
    missing: tuple[str, ...] = ()


def _span(node):
    return min(
        [node.lineno] + [x.lineno for x in getattr(node, "decorator_list", [])]
    ), node.end_lineno


def _definitions(tree):
    def visit(node, prefix):
        for v in ast.iter_child_nodes(node):
            if isinstance(v, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
                key = prefix + v.name
                yield key, v
                yield from visit(v, key + ".")
            else:
                yield from visit(v, prefix)

    return list(visit(tree, ""))


def _bound_names(node):
    if isinstance(node, (ast.Import, ast.ImportFrom)):
        for alias in node.names:
            yield alias.asname or alias.name.split(".")[0]
    elif isinstance(node, (ast.Assign, ast.AnnAssign)):
        for target in node.targets if isinstance(node, ast.Assign) else [node.target]:
            if isinstance(target, ast.Name):
                yield target.id


def _hints(tree, definitions, selected):
    """Lexical candidates, not a call graph. Ignore dynamic object dispatch."""
    available = defaultdict(list)
    for k, node in definitions:
        available[k].append(node)
    for node in tree.body:
        for name in _bound_names(node):
            available[name].append(node)
    references = set()
    for key, node in selected:
        prefix = key.rpartition(".")[0]
        if prefix:
            references.add(prefix)
        for obj in ast.walk(node):
            if isinstance(obj, ast.Name) and isinstance(obj.ctx, ast.Load):
                references.add(obj.id)
            if isinstance(obj, ast.Attribute) and isinstance(obj.value, ast.Name):
                base = obj.value.id
                if base in ("self", "cls") and prefix:
                    base = prefix
                references.add(base + "." + obj.attr)
    protected = {n for _, n in selected}
    found = set()
    for name in references:
        for candidate in available.get(name, ()):
            if candidate not in protected:
                a, b = _span(candidate)
                found.add((a, b, name))
    if not found:
        return ""
    return "Possible same-file references (static names only)\n" + "".join(
        f"L{a}:{b} {name}\n" for a, b, name in sorted(found)
    )


def source_view(s, names=None, related=False):
    if "\r" in s.replace("\r\n", ""):
        raise SourceError("Use LF or CRLF for Python source")
    try:
        tree = ast.parse(s)
        definitions = _definitions(tree)
    except (SyntaxError, ValueError, RecursionError) as exc:
        raise SourceError(
            "Invalid or deeply nested Python. Use -q or read the original."
        ) from exc
    if not names:
        body = []
        for key, node in definitions:
            a, b = _span(node)
            kind = "class" if isinstance(node, ast.ClassDef) else "def"
            body.append(f"{a}-{b} {kind} {key}\n")
        return SourceView("".join(body) or "No matching Python definitions\n", [])
    targets = {names} if isinstance(names, str) else set(names)
    matched = set()
    chosen = []
    for key, node in definitions:
        hits = targets.intersection((node.name, key))
        if hits:
            matched.update(hits)
            chosen.append((key, node))
    missing = tuple(sorted(targets - matched))
    if not chosen:
        return SourceView("No matching Python definitions\n", [], missing=missing)
    out = []
    if missing:
        out.append("Not found: " + ", ".join(missing) + "\n")
    lines = lines_of(s)
    end = 0
    spans = []
    for key, node in chosen:
        a, b = _span(node)
        if b <= end:
            continue  # Already inside the selected parent.
        spans.append((a, b))
        out.append(f"{a}-{b} {key}\n")
        out.extend(lines[a - 1 : b])
        out.append("\n")
        end = b
    hints = _hints(tree, definitions, chosen) if related else ""
    return SourceView("".join(out), spans, hints, missing)
