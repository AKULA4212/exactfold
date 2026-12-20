"""Opt-in bounded excerpts. The ordinary filter never calls this selector."""

import math
import re
from collections import Counter, defaultdict
from itertools import islice

from _exactfold_diff import change_view, first_difference, lines_of
from _exactfold_formats import _NUMBER, json_rows

MIN_BUDGET = 80
_HARD = re.compile(
    r"(?i)\b(?:panic|fatal|critical|segfault|traceback|exception|denied|[\w]*error\w*|fail\w*|ошиб\w*|отказ\w*)\b"
)
# In compact JSON an empty diagnostic field is often part of every row.
# Keep the original text, masking these fields only for alert detection.
_EMPTY_ALERT = re.compile(
    r'(?i)"(?:errors?|exceptions?|warnings?|failed|failures?|timeout)":'
    r'(?:null|false|0|""|\[\]|\{\})(?=[,}])'
)
_DIGITS = re.compile(r"[0-9]+")


_ANSI = re.compile(r"\x1b\[[0-9;]*m")
_UNIT_RAN = re.compile(r"Ran \d+ tests? in [0-9.]+s", re.IGNORECASE)
_UNIT_OK = re.compile(r"OK(?: \(.+\))?")
_PASSED_CASE = re.compile(r"(?:test\w+|runTest)(?: \([^()]*\))? \.\.\. ok")
_RESULT = re.compile(
    r"(?i)(?:"
    r"=*\s*\d+ (?:passed|failed|skipped|errors?|xfailed|xpassed|deselected|warnings?)\b.*\bin [0-9.]+s.*"
    r"|test result: (?:ok|failed)\.\s+\d+ passed;\s+\d+ failed;.*"
    r"|tests run:\s*\d+,\s*failures:\s*\d+,\s*errors:\s*\d+.*"
    r"|(?:tests|test suites):\s+\d+ (?:passed|failed|skipped|total)\b.*"
    r"|(?:(?:test files|tests)\s+)\d+ (?:passed|failed|skipped)\b.*"
    r"|found \d+ errors?\b.*"
    r"|all checks passed!?"
    r"|(?:process )?(?:exited with code|finished with exit code) -?\d+"
    r")"
)


def terminal_summaries(rows):
    """Keep terminal outcome lines near the end. A lone 'OK' needs a run count."""
    found = []
    success = None
    for i in range(len(rows) - 1, max(-1, len(rows) - 33), -1):
        label, line = rows[i]
        if not label.isdigit() or len(line) > 512:
            continue
        text = _ANSI.sub("", line).strip()
        if _UNIT_OK.fullmatch(text):
            success = i
        elif _UNIT_RAN.fullmatch(text):
            if success is not None and success - i <= 3:
                found.append(success)
            found.append(i)
        elif _RESULT.fullmatch(text):
            found.append(i)
        if len(found) >= 3:
            break
    return found[:3]


def _window(lines, start=1):
    return [(str(i), row) for i, row in enumerate(lines, start)]


def _spread(items):
    """Sample endpoints then interval midpoints. Never change presentation order."""
    n = len(items)
    if n:
        yield items[0]
    if n > 1:
        yield items[-1]
    if n <= 2:
        return
    pending = [(0, n - 1)]
    while pending:
        following = []
        for i, j in pending:
            if j - i <= 1:
                continue
            k = (i + j) // 2
            yield items[k]
            if k - i > 1:
                following.append((i, k))
            if j - k > 1:
                following.append((k, j))
        pending = following


def _query_offset(line, queries):
    if not queries:
        return None
    folded = line.casefold()
    best = min((p for q in queries if (p := folded.find(q)) >= 0), default=None)
    if best is not None and len(folded) != len(line):
        # A Unicode case fold can expand one character into several.
        current = 0
        for i, char in enumerate(line):
            current += len(char.casefold())
            if current > best:
                return i
    return best


def _unusual_rows(rows):
    """Prioritize isolated numeric changes among comparable records.

    Rank by distance past the outer quartile. This affects selection only,
    never the spelling of a number or the severity attributed to a line.
    """
    groups = defaultdict(list)
    for i, (_, line) in enumerate(rows):
        if len(line) > 512 or not _DIGITS.search(line):
            continue
        chunks = _NUMBER.split(line, maxsplit=13)
        if not 3 <= len(chunks) <= 25:
            continue
        groups[tuple(chunks[::2])].append(i)
    scores: dict[int, float] = {}
    for positions in groups.values():
        n = len(positions)
        if n < 12:
            continue
        cells = [_NUMBER.findall(rows[i][1]) for i in positions]
        for strings in zip(*cells, strict=True):
            if len(set(strings)) == 1:
                continue
            try:
                values = [float(value) for value in strings]
            except (ValueError, OverflowError):
                continue
            if not all(map(math.isfinite, values)):
                continue
            order = sorted(values)
            q1, q3 = order[n // 4], order[(n * 3) // 4]
            width = q3 - q1
            if not math.isfinite(width):
                continue
            for i, v in zip(positions, values, strict=True):
                diff = max(q1 - v, v - q3)
                if diff > 3 * width:
                    score = diff / width if width else 4.0
                    scores[i] = max(scores.get(i, 0), score)
    return sorted(scores, key=scores.__getitem__, reverse=True)


def _rank(rows, queries, context, critical, changed, mates):
    """Prioritize distinct failure lines. Similar events remain individually addressable."""
    matches = {}
    alerts = {}
    hard = set()
    for i, (label, line) in enumerate(rows):
        offset = _query_offset(line, queries)
        if offset is not None:
            matches[i] = offset
        scan = line
        if (
            label.isdigit()
            and len(line) < 1200
            and _PASSED_CASE.fullmatch(_ANSI.sub("", line).strip())
        ):
            scan = ""
        elif label.startswith("/"):
            scan = _EMPTY_ALERT.sub(lambda m: " " * len(m[0]), line)
        alert = critical.search(scan)
        if alert:
            severe = _HARD.search(scan)
            alerts[i] = (severe or alert).start()
            if severe:
                hard.add(i)
        elif (
            label.startswith("/")
            and line not in {"null", "false", "0", '""', "[]", "{}"}
            and critical.search(label)
        ):
            alerts[i] = 0
            if _HARD.search(label):
                hard.add(i)

    # A query may request only a few records. A context of zero must not
    # expose an unrelated alert. Count those alerts in the header instead.
    eligible = bytearray(len(rows)) if queries else None
    stop = 0
    if eligible is not None:
        for i in matches:
            begin = max(stop, i - context)
            stop = min(len(rows), i + context + 1)
            eligible[begin:stop] = b"\1" * (stop - begin)

    groups = defaultdict(list)
    categories = set()
    for i, (label, line) in enumerate(rows):
        if eligible is not None and not eligible[i]:
            continue
        if i in matches:
            priority = 0 if i in alerts else 1
        elif i in alerts:
            priority = 2 if i in hard else 3
        elif changed:
            priority = 4
        else:
            continue
        # Coalesce only for ranking, never for content. A one-off failure
        # should not be crowded out by hundreds of similar warnings.
        offset = matches.get(i, alerts.get(i, 0))
        pattern = _DIGITS.sub("#", line[max(0, offset - 8) : offset + 110].casefold())
        family = (priority, label[0] if changed else "", pattern)
        bucket = priority + (5 if family in categories else 0)
        categories.add(family)
        groups[bucket].append(i)

    summaries = terminal_summaries(rows) if not queries and not changed else []

    def ordered_candidates():
        # Explicit matches and the first strong failure stay ahead of the footer.
        for slot in (0, 1):
            yield from _spread(groups[slot])
        if groups[2]:
            yield groups[2][0]
        yield from summaries
        yield from _spread(groups[2])
        if context:
            # The assertion immediately above an exception is stronger
            # evidence than a long path or an unrelated successful test.
            for center in _spread(groups[2]):
                for neighbour in (center - 1, center + 1):
                    if neighbour in alerts:
                        yield neighbour
            for center in _spread(groups[2]):
                yield center - 1
                yield center + 1
        # Show at least one of each warning type. Repetitions come later.
        yield from _spread(groups[3])
        if changed:
            yield from _spread(groups[4])
        if not queries and len(rows) >= 12:
            # Only activate when there is a real background of similar events.
            # Values are masked for ranking alone. A rare row is shown verbatim.
            shapes = [_DIGITS.sub("#", s[:120].casefold()).strip() for _, s in rows]
            counts = Counter(shapes)
            if len(counts) * 2 <= len(rows):
                rare = [
                    i for i, k in enumerate(shapes) if len(k) >= 3 and counts[k] <= 2
                ]
                # Mix the two signals so neither can crowd out the other.
                unusual = _unusual_rows(rows)
                yield from unusual[:2]
                yield from _spread(rare)
                yield from unusual[2:]
        for k in (5, 6, 7):
            yield from _spread(groups[k])
        yield 0
        yield len(rows) - 1
        # Keep a sample of repeated alerts before adding further context.
        for slot in (8, 9):
            yield from islice(_spread(groups[slot]), 2)
        for distance in range(1, min(3, context) + 1):
            for slot in (0, 1, 2, 3):
                for center in _spread(groups[slot]):
                    yield center - distance
                    yield center + distance
        for slot in (8, 9):
            yield from _spread(groups[slot])
        yield from _spread(range(len(rows)))

    def order():
        seen = set()
        decoration = []
        for i in ordered_candidates():
            if (
                0 <= i < len(rows)
                and i not in seen
                and (eligible is None or eligible[i])
            ):
                seen.add(i)
                if (
                    (alerts or summaries)
                    and not changed
                    and not queries
                    and i not in alerts
                ):
                    line = rows[i][1].strip()
                    if not line or (len(line) >= 5 and not line.strip("-=_*")):
                        decoration.append(i)
                        continue
                yield i
                if i in mates and mates[i] not in seen and eligible is None:
                    seen.add(mates[i])
                    yield mates[i]
        yield from decoration

    return matches, alerts, summaries, order()


def _fragment(text, pivot, limit, count):
    """Return a visibly clipped substring, measured on complete code points."""
    n = len(text)
    pivot = min(pivot, max(0, n - 1))

    def take(size):
        i = max(0, min(pivot - size // 4, n - size))
        end = i + size
        return ("…" if i else "") + text[i:end] + ("…" if end < n else "")

    lo, hi = 0, min(n, limit * 8)
    best = ""
    while lo < hi:
        step = (lo + hi + 1) // 2
        item = take(step)
        if count(item) <= limit:
            lo = step
            best = item
        else:
            hi = step - 1
    return best


def _excerpt(
    rows,
    ref,
    limit,
    count,
    critical,
    *,
    queries=(),
    context=2,
    scope="",
    changed=False,
    mates=None,
):
    terms = tuple(q.casefold() for q in queries)
    mates = mates or {}
    matches, alerts, summaries, order = _rank(
        rows, terms, context, critical, changed, mates
    )

    def shown(item, mapping, check):
        i, text, clipped = item
        return i in mapping and (not clipped or check(text.partition("|")[2]))

    def header(kept):
        fields = [f"preview {len(kept)}/{len(rows)}"]
        if scope:
            fields.append(scope)
        if terms:
            fields.append(
                f"hits {sum(shown(row, matches, lambda body: _query_offset(body, terms) is not None) for row in kept)}/{len(matches)}"
            )
        if alerts:
            fields.append(
                f"alerts {sum(shown(row, alerts, lambda body: bool(critical.search(body))) for row in kept)}/{len(alerts)}"
            )
        trimmed = sum(item[2] for item in kept)
        if trimmed:
            fields.append(f"clipped {trimmed}")
        fields.append(f"exactfold get {ref}")
        return "[" + " · ".join(fields) + "]\n"

    def build(kept):
        return header(kept) + "".join(item[1] for item in sorted(kept))

    room = limit - count(header([]))
    if room <= 0:
        raise ValueError("Budget cannot fit the retrieval header")
    items: list[tuple[int, str, bool]] = []
    spent = 0
    skipped = 0
    # A bounded row budget avoids replacing an entire result with one giant line.
    important = len(alerts.keys() | matches.keys() | set(summaries))
    target = max(10, room // min(3, max(1, important)))
    for i in order:
        label, line = rows[i]
        plain = line.removesuffix("\n").removesuffix("\r")
        prefix = f"{label}|"
        cap = max(12, room - 4)
        if i in mates:
            # Leave space for both sides including the clipping indicator.
            cap = min(cap, max(10, (room - 5) // 2))
        elif important > 1 and (i in matches or i in alerts or i in summaries):
            cap = min(cap, max(16, target))
        text = prefix + plain + "\n"
        oversized = len(plain) > cap * 8 or count(text) > cap
        if oversized:
            pivot = matches.get(i, alerts.get(i, 0))
            if i in mates and not terms:
                pivot = first_difference(line, rows[mates[i]][1])
            fragment = _fragment(
                plain,
                pivot,
                max(4, cap - count(prefix) - 2),
                count,
            )
            if not fragment:
                continue
            text = prefix + fragment + "\n"
        cost = count(text)
        # One expensive path must not prevent a later, short explanation.
        # Look ahead a bounded number of candidates to fill spare space.
        if items and spent + cost > room + 2 and not changed:
            skipped += 1
            if skipped >= 16 or room - spent < 5:
                break
            continue
        spent += cost
        items.append((i, text, oversized))
        if spent > room + 8:
            break
    result = build(items)
    if count(result) <= limit:
        return result
    # BPE cost at row boundaries is not additive. Verify the final string.
    low, high = 0, max(0, len(items) - 1)
    while low < high:
        n = (low + high + 1) // 2
        if count(build(items[:n])) <= limit:
            low = n
        else:
            high = n - 1
    return build(items[:low])


def preview(
    s,
    ref,
    limit,
    count,
    critical,
    *,
    q=(),
    c=2,
    first=1,
    old=None,
    baseline_missing=False,
    outline=None,
    symbol_ranges=None,
    note="",
    structured=True,
):
    """Only call after a complete view exceeded an explicitly requested cap."""
    if limit < MIN_BUDGET:
        raise ValueError(f"--budget must be at least {MIN_BUDGET}")
    scope = ""
    pointers = False
    mates = {}
    if old:
        rows, mates = change_view(old[1], s)
        scope = f"changes -{old[0]} +current"
    elif outline is not None:
        rows = [("~" + str(i), x) for i, x in enumerate(lines_of(outline), 1)]
        scope = "outline"
    elif symbol_ranges is not None:
        lines = lines_of(s)
        rows = []
        end = 0
        for a, b in sorted(symbol_ranges):
            start = max(a - 1, end)
            rows.extend(_window(lines[start:b], start + 1))
            end = max(b, end)
        scope = "definition excerpt"
    else:
        structured_rows = json_rows(s) if structured and not q and first == 1 else None
        if structured_rows is None:
            rows = _window(lines_of(s), first)
        else:
            rows = structured_rows
            scope = "JSON --pointer"
            pointers = True
        if baseline_missing:
            scope = ("no prior baseline " + scope).rstrip()
    result = _excerpt(
        rows,
        ref,
        limit,
        count,
        critical,
        queries=q,
        context=c,
        scope=scope + note,
        changed=bool(old),
        mates=mates,
    )
    if pointers and result.count("\n") == 1:
        # A long multi-byte pointer can consume all the available tokens.
        # Retry with actual source line numbers before emitting an empty view.
        return preview(
            s,
            ref,
            limit,
            count,
            critical,
            c=c,
            baseline_missing=baseline_missing,
            structured=False,
        )
    if count(result) > limit:
        raise ValueError("Budget exceeded")
    return result
