"""Small unified diffs for large terminal snapshots.

Only exact line equality establishes an anchor. The matcher can prefer a
non-minimal edit on ambiguous data, but it never discards an unmatched gap.
"""

import re
from bisect import bisect_left
from difflib import SequenceMatcher
from itertools import chain

# A Unicode line separator inside a record isn't a physical newline in a file.
# LF separates records and a preceding CR remains part of its original line.
_LF = re.compile(r"[^\n]*\n|[^\n]+\Z")
SMALL_GAP = 32_768


def lines_of(s: str) -> list[str]:
    return _LF.findall(s)


def _unique_positions(rows, begin, end):
    positions = {}
    for i in range(begin, end):
        line = rows[i]
        positions[line] = -1 if line in positions else i
    return positions


def _anchors(a, x, xend, b, y, yend):
    """Longest ordered subsequence of lines unique in both intervals."""
    left = _unique_positions(a, x, xend)
    right = _unique_positions(b, y, yend)
    tails: list[int] = []
    end_indexes: list[int] = []
    nodes: list[tuple[int, int, int]] = []
    for line, i in left.items():
        j = right.get(line, -1)
        if i < 0 or j < 0:
            continue
        slot = bisect_left(tails, j)
        nodes.append((i, j, end_indexes[slot - 1] if slot else -1))
        if slot == len(tails):
            tails.append(j)
            end_indexes.append(len(nodes) - 1)
        else:
            tails[slot] = j
            end_indexes[slot] = len(nodes) - 1
    result = []
    cursor = end_indexes[-1] if end_indexes else -1
    while cursor >= 0:
        i, j, cursor = nodes[cursor]
        result.append((i, j))
    return reversed(result)


def _regions(a, x, xend, b, y, yend, allow_anchors=True):
    """Yield disjoint changed half-open spans as (old lo, hi, new lo, hi)."""
    while x < xend and y < yend and a[x] == b[y]:
        x += 1
        y += 1
    while x < xend and y < yend and a[xend - 1] == b[yend - 1]:
        xend -= 1
        yend -= 1
    nx, ny = xend - x, yend - y
    if not nx or not ny:
        if nx or ny:
            yield x, xend, y, yend
        return
    if nx * ny <= SMALL_GAP:
        matcher = SequenceMatcher(None, a[x:xend], b[y:yend], autojunk=False)
        for tag, i, j, k, l in matcher.get_opcodes():
            if tag != "equal":
                yield x + i, x + j, y + k, y + l
        return
    # Fixed length reports may have few unique lines. Preserve aligned runs
    # instead of rematching an arbitrary copy of the same status elsewhere.
    if nx == ny and sum(a[x + i] == b[y + i] for i in range(nx)) * 2 >= nx:
        start = None
        for offset in range(nx):
            if a[x + offset] != b[y + offset]:
                if start is None:
                    start = offset
            elif start is not None:
                yield x + start, x + offset, y + start, y + offset
                start = None
        if start is not None:
            yield x + start, xend, y + start, yend
        return
    # Bound recursion and quadratic matching even for arbitrary input.
    if allow_anchors:
        for i, j in _anchors(a, x, xend, b, y, yend):
            if i > x or j > y:
                yield from _regions(a, x, i, b, y, j, False)
            x, y = i + 1, j + 1
        if x < xend or y < yend:
            yield from _regions(a, x, xend, b, y, yend, False)
    else:
        yield x, xend, y, yend


def _groups(changes, context):
    group: list[tuple[int, int, int, int]] = []
    for change in changes:
        if group and change[0] - group[-1][1] > 2 * context:
            yield group
            group = []
        group.append(change)
    if group:
        yield group


def _span(start, stop):
    length = stop - start
    if length == 1:
        return str(start + 1)
    return f"{start + int(length > 0)},{length}"


def _chunk(prefix, lines, begin, end):
    for i in range(begin, end):
        line = lines[i]
        yield (
            prefix
            + line
            + ("" if line.endswith("\n") else "\n\\ No newline at end of file\n")
        )


def _hunk(a, b, group, context):
    left = min(group[0][0], context)
    right = min(len(a) - group[-1][1], context)
    x, y = group[0][0] - left, group[0][2] - left
    end = group[-1][1] + right
    yield f"@@ -{_span(x, end)} +{_span(y, group[-1][3] + right)} @@\n"
    for i, j, k, l in group:
        yield from _chunk(" ", a, x, i)
        yield from _chunk("-", a, i, j)
        yield from _chunk("+", b, k, l)
        x = j
    yield from _chunk(" ", a, x, end)


def delta(before: str, after: str, old: str, context: int = 2) -> str:
    if before == after:
        return f"unchanged vs {old}\n"
    a, b = lines_of(before), lines_of(after)
    changes = _regions(a, 0, len(a), b, 0, len(b))
    groups = _groups(changes, context)
    body = chain.from_iterable(_hunk(a, b, group, context) for group in groups)
    return f"--- {old}\n+++ current\n" + "".join(body)


def changed_rows(before, after):
    """Emit the old and new absolute line numbers without unchanged neighbours."""
    a, b = lines_of(before), lines_of(after)
    for i, j, k, l in _regions(a, 0, len(a), b, 0, len(b)):
        for idx in range(i, j):
            yield f"-{idx + 1}", a[idx]
        for idx in range(k, l):
            yield f"+{idx + 1}", b[idx]
