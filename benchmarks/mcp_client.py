"""Client-side text costs for finding a known Python definition in this checkout.

Requires the optional MCP Python SDK 1.x and tiktoken. The AST supplies the
ground truth. No LLM, account, network service or CLI snapshot is used.
"""

from __future__ import annotations

import ast
import asyncio
import json
import re
import sys
import tempfile
from collections import Counter
from pathlib import Path

import tiktoken
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

# Fixed corpus. Never enumerate extra Python files in a developer checkout.
SOURCES = (
    "_exactfold_budget.py",
    "_exactfold_diff.py",
    "_exactfold_formats.py",
    "_exactfold_python.py",
    "bench_cli.py",
    "benchmark.py",
    "benchmarks/concurrency.py",
    "benchmarks/failures.py",
    "benchmarks/patches.py",
    "benchmarks/tokens.py",
    "compare.py",
    "exactfold.py",
    "parity.py",
    "replay.py",
    "test_budget.py",
    "test_changes.py",
    "test_exactfold.py",
    "test_formats.py",
    "test_inline.py",
    "test_json.py",
    "test_navigation.py",
    "test_storage.py",
    "test_terminal.py",
)
ROOT = Path(__file__).resolve().parents[1]
ENC = tiktoken.get_encoding("o200k_base")


def cost(value) -> int:
    if not isinstance(value, str):
        value = json.dumps(value, separators=(",", ":"), ensure_ascii=False)
    return len(ENC.encode_ordinary(value))


def functions(text: str):
    def visit(nodes, prefix=""):
        for node in nodes:
            if isinstance(node, ast.ClassDef):
                yield from visit(node.body, prefix + node.name + ".")
            elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                first = min([node.lineno] + [d.lineno for d in node.decorator_list])
                last = node.end_lineno
                if last is not None and 5 <= last - first + 1 <= 80:
                    yield first, last, prefix + node.name

    return list(visit(ast.parse(text).body))


async def smoke(binary: str):
    with tempfile.TemporaryDirectory() as d:
        path = Path(d) / "doc.md"
        path.write_bytes(b"# Reader\r\nfirst\r\nlast")
        params = StdioServerParameters(command=binary, args=["mcp", "--root", d])
        async with stdio_client(params) as (r, w), ClientSession(r, w) as client:
            await client.initialize()
            await client.send_ping()
            name = "exactfold_read"
            args = {"path": "doc.md", "lines": "2:3"}
            first = await client.call_tool(name, args)
            assert not first.isError
            head, body = first.content[0].text.split("\n", 1)
            assert body == "first\r\nlast"
            rev = re.search(r"rev=([0-9a-f]{16})\]", head)[1]
            listed = await client.list_tools()
            if "at" in listed.tools[0].inputSchema["properties"]:
                section = await client.call_tool(
                    name, {"path": "doc.md", "at": "3:1", "rev": rev}
                )
                assert not section.isError
                label, view = section.content[0].text.split("\n", 1)
                assert view == "# Reader\r\nfirst\r\nlast" and f"rev={rev}" in label
            if "issues" in listed.tools[0].inputSchema["properties"]:
                blocks = await client.call_tool(
                    name, {"path": "doc.md", "lines": "3,1", "rev": rev}
                )
                assert not blocks.isError
                assert blocks.content[0].text.endswith("[L1]\n# Reader\r\n[L3]\nlast")
                (Path(d) / "build.log").write_bytes(
                    b"working\n" * 121 + b"error: missing output\n"
                )
                issues = await client.call_tool(
                    name, {"path": "build.log", "issues": True}
                )
                assert not issues.isError
                result = issues.content[0].text
                assert (
                    "error: missing output" in result
                    and "rev=" in result
                    and "exactfold get" not in result
                )
                invalid = await client.call_tool(
                    name, {"path": "doc.md", "lines": "1,5"}
                )
                assert invalid.isError and "Reader" not in invalid.content[0].text
            path.write_bytes(b"# Edited\nchanged\ntext")
            conflict = await client.call_tool(name, {**args, "rev": rev})
            assert conflict.isError and "changed" in conflict.content[0].text
            again = await client.call_tool(name, args)
            assert not again.isError and again.content[0].text.endswith("changed\ntext")
            denied = await client.call_tool(name, {"path": "../doc.md"})
            assert denied.isError


async def run(binary: str):
    await smoke(binary)
    totals = Counter()
    params = StdioServerParameters(command=binary, args=["mcp", "--root", str(ROOT)])
    async with stdio_client(params) as (r, w), ClientSession(r, w) as client:
        init = await client.initialize()
        tools = (await client.list_tools()).tools
        assert [t.name for t in tools] == ["exactfold_read"]
        tool = tools[0]
        schema = cost(tool.model_dump(mode="json", by_alias=True, exclude_none=True))
        totals["schema"] = schema
        totals["mcp_once_per_run"] = schema
        for relative in SOURCES:
            path = ROOT / relative
            if path.is_symlink() or path.name.startswith("."):
                continue
            raw = path.read_bytes().decode("utf-8")
            options = functions(raw)
            if not options:
                totals["no_target"] += 1
                continue
            totals["eligible"] += 1
            first, last, name = sorted(options, key=lambda x: (x[1] - x[0], x))[
                len(options) // 2
            ]
            expected = "".join(raw.splitlines(keepends=True)[first - 1 : last])
            file = path.relative_to(ROOT).as_posix()
            args = {"path": file, "symbol": name, "budget": 4096}
            result = await client.call_tool(tool.name, args)
            if result.isError:
                totals["rejected"] += 1
                continue
            text = result.content[0].text
            assert cost(text) <= args["budget"]
            if text.startswith("[preview "):
                totals["needs_followup"] += 1
                continue
            assert f"{first}-{last} {name}\n" in text and expected in text, file
            if "at" in tool.inputSchema["properties"]:
                origin = {"path": file, "at": str(first), "budget": 4096}
                by_line = await client.call_tool(tool.name, origin)
                assert not by_line.isError
                shown = by_line.content[0].text
                assert shown.split("\n", 1)[1] == expected and cost(shown) <= 4096, file
                totals["at_verified"] += 1
                totals["at_excluding_schema"] += cost(
                    {"name": tool.name, "arguments": origin}
                ) + cost(shown)
            totals["verified"] += 1
            # Charge for the arguments as well as the entire response text.
            mcp = cost({"name": tool.name, "arguments": args}) + cost(text)
            full = cost(f"cat {file}") + cost(raw)
            totals["cat"] += full
            totals["sed_known_lines"] += cost(
                f"sed -n '{first},{last}p' {file}"
            ) + cost(expected)
            totals["mcp_once_per_run"] += mcp
            totals["mcp_schema_every_time"] += schema + mcp
            totals["wins_including_schema"] += int(mcp + schema < full)
        assert totals["verified"]
        print(json.dumps({"protocol": init.protocolVersion, **totals}, sort_keys=True))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: mcp_client.py PATH_TO_EXACTFOLD_BINARY")
    asyncio.run(asyncio.wait_for(run(str(Path(sys.argv[1]).resolve())), timeout=60))
