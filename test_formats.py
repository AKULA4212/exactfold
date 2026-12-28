"""Tests for compact representations, including exact values and row order."""

import json
import random
import re
import unittest

import exactfold as ef
from _exactfold_diff import lines_of
from _exactfold_formats import json_candidates, numeric_rows


def expand_numeric(text):
    rows = iter(lines_of(text))
    out = []
    for row in rows:
        marker = re.fullmatch(r"\[(\d+) rows · substitute # left to right\]\n", row)
        if not marker:
            out.append(row)
            continue
        skeleton = next(rows)
        for _ in range(int(marker[1])):
            cells = next(rows).rstrip("\n").split(" ")
            if len(cells) != skeleton.count("#"):
                raise ValueError("ambiguous number of fields")
            parts = iter(cells)
            out.append(re.sub("#", lambda _, parts=parts: next(parts), skeleton))
    return "".join(out)


def expand_table(text):
    rows = iter(lines_of(text))
    header = next(rows)
    obj = None
    if header.startswith("restore rows at key path "):
        path = json.loads(header.removeprefix("restore rows at key path "))
        obj = json.loads(next(rows))
        header = next(rows)
    fixed = {}
    if header.startswith("fixed per row "):
        fixed = json.loads(header.removeprefix("fixed per row "))
        header = next(rows)
    positions = list(range(1, len(fixed) + 1))
    if header.startswith("fixed positions (1-based) "):
        positions = json.loads(header.removeprefix("fixed positions (1-based) "))
        header = next(rows)
    if header.startswith("Only arrays "):
        header = next(rows)
    columns = json.loads(header.removeprefix("columns "))
    output = []
    for row in rows:
        item = json.loads(row)
        if isinstance(item, dict):
            output.append(item)
        else:
            fields = list(zip(columns, item, strict=True))
            for i, member in zip(positions, fixed.items(), strict=True):
                fields.insert(i - 1, member)
            output.append(dict(fields))
    if obj is None:
        return output
    cursor = obj
    for part in path[:-1]:
        cursor = cursor[part]
    cursor[path[-1]] = output
    return obj


class Tables(unittest.TestCase):
    def test_numeric_roundtrip(self):
        rng = random.Random(741)
        for _ in range(70):
            lines = [
                f"node {i}: ok 0x{rng.randrange(5000):04x}, elapsed={rng.choice(['-0.00', '1.0', '+4.00', '0.001', '9.0e-023'])} sec, retries=2\r\n"
                for i in range(100)
            ]
            lines.insert(rng.randrange(100), "EXCEPTION worker failed, status=13\r\n")
            s = "".join(lines) + "untouched"
            view = numeric_rows(s, ef.CRITICAL)
            self.assertIn("EXCEPTION worker failed, status=13", view)
            self.assertEqual(s, expand_numeric(view))

    def test_markers_and_alerts_are_not_numeric_templates(self):
        for prefix in (
            "# example",
            "ERROR",
            "Warning",
            "fatal",
            "ошибка",
            "Traceback",
            "panic",
        ):
            x = "".join(f"{prefix} record {i} trace=11\n" for i in range(40))
            self.assertIsNone(numeric_rows(x, ef.CRITICAL))

    def test_table_in_api_envelope(self):
        arr = [
            {"name": "very_long_constant_group", "id": i, "active": i != 10}
            for i in range(80)
        ]
        obj = {
            "meta": {"next": False},
            "output": {"rows/a~": arr, "ignore": None},
            "total": len(arr),
        }
        s = json.dumps(obj, indent=2)
        views = list(json_candidates(s))
        self.assertTrue(any("fixed per row " in v for v in views))
        for view in views[:-1]:
            self.assertEqual(
                json.dumps(obj, sort_keys=True),
                json.dumps(expand_table(view), sort_keys=True),
            )

    def test_missing_null_and_extra_key(self):
        rows = [{"host": "node", "id": i, "value": None} for i in range(20)]
        rows[0] = {"extra": "unusual"}
        rows[7] = {"host": "node", "id": 7}
        rows[18]["warning"] = "очень важно"
        views = list(json_candidates("\n".join(map(json.dumps, rows)), True))
        self.assertEqual(len(views), 1)
        self.assertEqual(rows, expand_table(views[0]))
        self.assertIn("очень важно", views[0])

    def test_lexical_numbers(self):
        values = [
            '"123456789012345"',
            "123456789012345",
            "-0.0",
            "0",
            "0.00",
            "null",
            "false",
            "true",
            "1e-50",
        ]
        raw = (
            "["
            + ",".join(
                '{"id":' + str(i) + ',"value":' + value + "}"
                for i, value in enumerate(values)
            )
            + "]"
        )
        view = next(json_candidates(raw))
        for i, value in enumerate(values):
            self.assertIn(f"[{i},{value}]", view)
        self.assertNotIn("fixed per row", view)
        for ambiguous in (
            '[{"n":1,"n":2}]',
            '{"invalid":NaN}',
            '{"invalid":Infinity}',
            '{"invalid":-Infinity}',
        ):
            self.assertEqual(list(json_candidates(ambiguous)), [])

    def test_valid_json_never_becomes_number_template(self):
        raw = json.dumps([list(range(i, i + 7)) for i in range(40)], indent=2)
        mode, output, _, _ = ef.render(raw, ef.digest(raw.encode()))
        self.assertIn(mode, ("JSON", "raw"))
        self.assertEqual(
            json.loads(raw),
            json.loads(output.split("\n", 1)[1] if mode == "JSON" else output),
        )


if __name__ == "__main__":
    unittest.main()
