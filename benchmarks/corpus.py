"""Verify the frozen public projects for the 0.6 measurements.

Offline by default. With --fetch, create only missing repositories, in a
dedicated directory. Never check out a file, run a project's build, recurse
into submodules, or change an existing repository.
"""

import argparse
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path


def projects():
    spec = Path(__file__).with_name("projects-0.6.json")
    for name, row in json.loads(spec.read_text())["projects"].items():
        repo = row["repository"]
        sha = row["commit"]
        depth = row["depth"]
        if not re.fullmatch(
            r"[a-zA-Z0-9][a-zA-Z0-9_.-]*/[a-zA-Z0-9][a-zA-Z0-9_.-]*", repo
        ):
            raise ValueError("Invalid public project name")
        if name != repo.split("/")[1] or not re.fullmatch(r"[0-9a-f]{40}", sha):
            raise ValueError("Invalid project directory or revision")
        if depth not in (1, 160):
            raise ValueError("Invalid history depth")
        yield name, repo, sha, depth


def git(path, *args):
    env = os.environ.copy()
    for k in (
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
    ):
        env.pop(k, None)
    env.update(GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1")
    return (
        subprocess.check_output(
            [
                "git",
                "--no-replace-objects",
                "-c",
                "core.hooksPath=" + os.devnull,
                "-c",
                "credential.interactive=never",
                "-C",
                str(path),
                *args,
            ],
            env=env,
            stdin=subprocess.DEVNULL,
            timeout=240,
        )
        .decode("ascii")
        .strip()
    )


def verify(path, sha, depth):
    if path.is_symlink() or not (path / ".git").is_dir():
        raise ValueError(f"{path} is not a standalone Git project directory")
    if git(path, "rev-parse", "--verify", sha + "^{commit}") != sha:
        raise ValueError(f"{path} does not contain the pinned commit")
    if depth > 1:
        count = int(
            git(path, "rev-list", "--first-parent", "--max-count=121", "--count", sha)
        )
        if count < 121:
            raise ValueError(f"{path} needs at least 121 first-parent commits")


def download(path, repo, sha, depth):
    # Fetch into a new directory. A failed transfer must be safe to repeat.
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        target = Path(tmp) / path.name
        target.mkdir()
        git(target, "init", "--template=", "--initial-branch=main", "--quiet")
        git(
            target,
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--depth",
            str(depth),
            f"https://github.com/{repo}.git",
            sha,
        )
        if git(target, "rev-parse", "FETCH_HEAD^{commit}") != sha:
            raise ValueError(f"{repo} did not return the pinned revision")
        git(target, "update-ref", "refs/heads/main", sha)
        verify(target, sha, depth)
        if path.exists() or path.is_symlink():
            raise FileExistsError(path)
        target.rename(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--fetch", action="store_true", help="Download missing projects from GitHub"
    )
    parser.add_argument(
        "--only", nargs="+", help="Check a subset of project directory names"
    )
    opts = parser.parse_args()
    entries = list(projects())
    selected = set(opts.only or (item[0] for item in entries))
    if selected.difference(item[0] for item in entries):
        parser.error("Unknown project directory name")
    if opts.fetch:
        opts.root.mkdir(parents=True, exist_ok=True)
    for name, repo, sha, depth in entries:
        if name not in selected:
            continue
        path = opts.root / name
        if opts.fetch and not (path.is_symlink() or path.exists()):
            download(path, repo, sha, depth)
        try:
            verify(path, sha, depth)
        except (ValueError, subprocess.CalledProcessError) as exc:
            parser.error(
                f"{name} failed verification ({exc}). Use --fetch with a fresh directory."
            )
        print(name, sha, flush=True)


if __name__ == "__main__":
    main()
