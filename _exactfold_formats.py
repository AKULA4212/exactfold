"""Reversible-in-content displays. The snapshot always retains the original bytes."""

import json
import re
from collections import Counter

from _exactfold_diff import lines_of


class LiteralNumber(str):
    """Keep 1, 1.0, -0.0, 1e1 and large integers lexically distinct."""


def _unique(pairs):
    d = dict(pairs)
    if len(d) != len(pairs):
        raise ValueError("duplicate key")
    return d


def _invalid(token):
    raise ValueError("invalid numeric literal")


def _parse(s):
    return json.loads(
        s,
        object_pairs_hook=_unique,
        parse_float=LiteralNumber,
        parse_int=LiteralNumber,
        parse_constant=_invalid,
    )


def _js(v):
    if type(v) is LiteralNumber:
        return str(v)
    if type(v) is dict:
        return "{" + ",".join(_js(k) + ":" + _js(x) for k, x in v.items()) + "}"
    if type(v) is list:
        return "[" + ",".join(map(_js, v)) + "]"
    encoded = json.dumps(v, ensure_ascii=False, allow_nan=False)
    return encoded.replace("\u2028", r"\u2028").replace("\u2029", r"\u2029")


def _tables(rows, strict):
    """An object with missing, reordered or extra fields stays an object."""
    if len(rows) < 3 or not all(type(r) is dict for r in rows):
        return
    keys, n = Counter(tuple(row) for row in rows).most_common(1)[0]
    if not keys or len(keys) > 256 or n < 3 or n * 2 < len(rows):
        return
    uniform = n == len(rows)
    if strict and not uniform:
        return
    note = (
        "" if uniform else "Only arrays use these columns. Other objects are intact.\n"
    )
    yield (
        note
        + "columns "
        + _js(list(keys))
        + "\n"
        + "".join(
            _js(list(row.values()) if tuple(row) == keys else row) + "\n"
            for row in rows
        )
    )
    # Only factor out constants from a uniform table. Compare JSON spellings,
    # never native equality (False == 0, or LiteralNumber('1') == '1').
    if not uniform or strict or len(rows) < 8 or len(keys) < 2:
        return
    constants = {}
    for key in keys:
        first = _js(rows[0][key])
        if len(first) >= 12 and all(_js(r[key]) == first for r in rows[1:]):
            constants[key] = rows[0][key]
    if not constants or len(constants) == len(keys):
        return
    fields = [key for key in keys if key not in constants]
    yield (
        "fixed per row "
        + _js(constants)
        + "\ncolumns "
        + _js(fields)
        + "\n"
        + "".join(_js([row[k] for k in fields]) + "\n" for row in rows)
    )


def _nested(obj, path=()):
    if type(obj) is list:
        if len(obj) >= 3 and type(obj[0]) is dict:
            yield path, obj
    elif type(obj) is dict and len(path) < 6:
        for key, val in obj.items():
            yield from _nested(val, path + (key,))


def _wrapper(root, path):
    """Copy only the dictionaries on the selected path."""
    result = root.copy()
    cursor = result
    for part in path[:-1]:
        cursor[part] = cursor[part].copy()
        cursor = cursor[part]
    cursor[path[-1]] = []
    return "restore rows at key path " + _js(list(path)) + "\n" + _js(result) + "\n"


def _candidates(obj, ndjson, strict):
    if type(obj) is list:
        yield from _tables(obj, strict)
    elif type(obj) is dict and not strict:
        match = max(_nested(obj), key=lambda p: len(p[1]), default=None)
        if match:
            path, rows = match
            for table in _tables(rows, False):
                yield _wrapper(obj, path) + table
    if not ndjson and type(obj) in (dict, list):
        yield _js(obj) + "\n"


def json_candidates(s, ndjson=False, strict=False):
    """Generate compact JSON or labeled tables. Reject uncertain parses."""
    try:
        if ndjson:
            rows = s.strip(" \r\n\t").split("\n")
            if len(rows) < 3 or not all(x.lstrip().startswith("{") for x in rows):
                return
            obj = [_parse(x) for x in rows]
        else:
            obj = _parse(s)
        for result in _candidates(obj, ndjson, strict):
            result.encode("utf-8")
            yield result
    except (ValueError, RecursionError, OverflowError):
        return


def json_view(s, ndjson=False):
    """Single strict view, retained for users of the original helper."""
    return next(json_candidates(s, ndjson, True), None)


# No numbers converted to int or float. Preserve lexical values and row order.
_NUMBER = re.compile(
    r"((?:(?<![\w.])[+-])?(?:0[xX][0-9a-fA-F]+|[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?))"
)
_HAS_DIGIT = re.compile("[0-9]")


def _pattern(line, critical):
    if (
        len(line) > 2048
        or len(line) < 16
        or not _HAS_DIGIT.search(line)
        or critical.search(line)
        or any(c in line for c in ("#", "\x1b", "\r\r"))
    ):
        return None
    parts = _NUMBER.split(line, maxsplit=13)
    if len(parts) > 25:
        return None
    shape = tuple(parts[::2])
    if sum(map(len, shape)) < 12:
        return None
    return shape, parts[1::2]


def _numeric_group(shape, values):
    # A stable scalar belongs in the pattern, not in every row.
    varying = [i for i, v in enumerate(values[0]) if any(r[i] != v for r in values[1:])]
    if not varying:
        return None
    template = shape[0] + "".join(
        ("#" if i in varying else values[0][i]) + tail
        for i, tail in enumerate(shape[1:])
    )
    if not template.endswith("\n"):
        return None
    return (
        f"[{len(values)} rows · substitute # left to right]\n"
        + template
        + "".join(" ".join(row[i] for i in varying) + "\n" for row in values)
    )


def numeric_rows(text, critical):
    """Pack adjacent numeric records. Alerts split runs and stay literal."""
    if not _HAS_DIGIT.search(text):
        return None
    lines = lines_of(text)
    result = []
    start = 0
    shape = None
    values: list[list[str]] = []
    packed = False

    def flush(end):
        nonlocal packed
        if shape and len(values) >= 5:
            view = _numeric_group(shape, values)
            if view and len(view) < sum(len(lines[i]) for i in range(start, end)):
                result.append(view)
                packed = True
                return
        result.extend(lines[start:end])

    for i, line in enumerate(lines):
        parts = _pattern(line, critical)
        current = parts[0] if parts else None
        if current != shape:
            flush(i)
            shape = current
            start = i
            values = []
        if parts:
            values.append(parts[1])
    flush(len(lines))
    return "".join(result) if packed else None


def pointer_value(s: str, pointer: str) -> str:
    """Select one RFC 6901 string pointer, keeping JSON number spellings."""
    if pointer and (not pointer.startswith("/") or re.search(r"~(?![01])", pointer)):
        raise ValueError("Use a JSON pointer such as /results/0/name")
    try:
        value = _parse(s)
        for part in pointer.split("/")[1:]:
            name = part.replace("~1", "/").replace("~0", "~")
            if type(value) is list and re.fullmatch(r"0|[1-9][0-9]{0,8}", name):
                value = value[int(name)]
            elif type(value) is dict:
                value = value[name]
            else:
                raise KeyError
        text = _js(value) + "\n"
        text.encode("utf-8")
        return text
    except (KeyError, IndexError):
        raise ValueError("JSON pointer does not exist") from None
    except (ValueError, RecursionError, OverflowError):
        raise ValueError("Expected unambiguous UTF-8 JSON with unique keys") from None


def _pointer(parts):
    return "".join("/" + part.replace("~", "~0").replace("/", "~1") for part in parts)


def json_rows(s: str) -> list[tuple[str, str]] | None:
    """Return pointer-labelled records for one array plus its sibling fields.

    Use a text preview if a path could be mistaken for a delimiter or the
    document has duplicate keys. Selected records can be read with --pointer.
    """
    if not s.lstrip(" \t\r\n").startswith(("[", "{")):
        return None
    try:
        obj = _parse(s)
        match = max(_nested(obj), key=lambda p: len(p[1]), default=None)
        if not match:
            return None
        path, records = match
        if not 3 <= len(records) <= 100000:
            return None
        parts = []
        current = obj
        # Sibling values are real subtrees, without synthetic placeholders.
        for n, segment in enumerate(path):
            for key, value in current.items():
                if key != segment:
                    parts.append((_pointer(path[:n] + (key,)), value))
            current = current[segment]
        prefix = _pointer(path)
        if len(parts) + len(records) > 100000 or len(prefix) > 24:
            return None
        parts.extend((f"{prefix}/{i}", item) for i, item in enumerate(records))
        rows = []
        for label, item in parts:
            if len(label) > 32 or "|" in label or not label.isprintable():
                return None
            line = _js(item)
            line.encode("utf-8")
            rows.append((label, line))
        return rows
    except (ValueError, RecursionError, OverflowError):
        return None
