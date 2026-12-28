"""Offline release checks. Use only a verified native archive that you trust."""

from __future__ import annotations

import fcntl
import hashlib
import os
import platform
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def validate(archive: Path, folder: Path):
    name = archive.name.removesuffix(".tar.gz")
    with tarfile.open(archive, mode="r:gz") as tar:
        seen = set()
        for item in tar:
            path = Path(item.name)
            assert path.parts[0] == name and ".." not in path.parts
            assert path not in seen and (item.isfile() or item.isdir())
            assert item.uid == 0 and item.gid == 0 and item.mtime == 0
            seen.add(path)
        # Native executables are run below. Trust only verified builds.
        tar.extractall(folder, filter="data")
    files = folder / name
    assert (files / "tour.sh").is_file()
    assert (files / "skills/exactfold/SKILL.md").is_file()
    assert (files / "skills/exactfold/agents/openai.yaml").is_file()
    assert (files / "RUST-COPYRIGHT.html").stat().st_size > 10000
    assert (files / "THIRD_PARTY.txt").stat().st_size > 10000
    subprocess.run(
        ["sha256sum", "--check", "--strict", "--status", "SHA256SUMS"],
        check=True,
        cwd=files,
    )
    return files


def exercise(work: Path, release: Path, version: str, previous: str):
    binary = release / "exactfold"
    signature = sha(binary)
    home = work / f"user with spaces {previous}"
    entry = home / ".local/bin/exactfold"
    entry.parent.mkdir(parents=True)
    root = home / ".local/share/exactfold"
    install = root / "releases" / version
    env = {
        "HOME": str(home),
        "PATH": os.defpath,
        "LC_ALL": "C",
        "XDG_RUNTIME_DIR": str(home),
    }

    def invoke(script, *args, ok=True):
        proc = subprocess.run(
            ["bash", script, *args],
            cwd=home,
            env=env,
            timeout=12,
            check=False,
            capture_output=True,
            stdin=subprocess.DEVNULL,
        )
        assert (proc.returncode == 0) == ok, (proc.returncode, proc.stderr)
        assert not list(entry.parent.glob(".exactfold.*"))
        assert not list((root / "releases").glob(".exactfold.*"))

    source = release / "install.sh"
    roll = install / "install.sh"
    if previous == "symlink":
        (entry.parent / "older").write_bytes(b"previous command")
        entry.symlink_to("older")
    elif previous == "regular":
        entry.write_bytes(b"previous command")
        entry.chmod(0o751)

    def original():
        if previous == "absent":
            assert not entry.exists() and not entry.is_symlink()
        elif previous == "symlink":
            assert entry.is_symlink() and os.readlink(entry) == "older"
            assert entry.read_bytes() == b"previous command"
        else:
            assert not entry.is_symlink() and entry.read_bytes() == b"previous command"
            assert entry.stat().st_mode & 0o777 == 0o751

    # A damaged archive must leave the previous command alone.
    with binary.open("ab") as stream:
        size = stream.tell()
        stream.write(b"damage")
    invoke(source, ok=False)
    original()
    with binary.open("r+b") as stream:
        stream.truncate(size)
    assert sha(binary) == signature
    # An incomplete inventory used to pass sha256sum --check as long
    # as the files that remained in it were intact.
    manifest = release / "SHA256SUMS"
    full = manifest.read_bytes()
    manifest.write_bytes(full.partition(b"\n")[2])
    invoke(source, ok=False)
    original()
    manifest.write_bytes(full)
    skill = release / "skills/exactfold/SKILL.md"
    saved = skill.read_bytes()
    skill.write_bytes(saved + b"\nchanged\n")
    invoke(source, ok=False)
    original()
    skill.write_bytes(saved)
    invoke(source)
    invoke(source)
    assert entry.is_symlink() and entry.resolve() == install / "exactfold"
    assert sha(entry) == signature
    for doc in release.rglob("*"):
        if doc.is_file():
            copied = install / doc.relative_to(release)
            assert not copied.is_symlink() and sha(copied) == sha(doc)
    assert not (home / ".codex").exists() and not (home / ".agents").exists()
    assert (
        subprocess.check_output([entry, "--version"], env=env).decode().strip()
        == version
    )
    assert b"o200k_base ready" in subprocess.check_output([entry, "init"], env=env)
    demo = subprocess.check_output([entry, "cost", "--demo", "--html"], env=env)
    assert demo.lower().startswith(b"<!doctype html>")
    assert bytes(home) not in demo and b"{{DATA}}" not in demo
    batch = subprocess.check_output(
        [entry, "cost", "--demo", "--sweep", "--html"], env=env
    )
    assert b'"sweep":[' in batch and b'"demo":true' in batch
    assert bytes(home) not in batch and b"{{DATA}}" not in batch
    with (root / "install.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        invoke(roll, "--rollback", ok=False)
    assert sha(entry) == signature
    entry.unlink()
    entry.write_text("changed by the user", encoding="utf-8")
    invoke(roll, "--rollback", ok=False)
    invoke(source, ok=False)
    assert entry.read_text() == "changed by the user"
    entry.unlink()
    entry.symlink_to(install / "exactfold")
    invoke(roll, "--rollback")
    original()
    invoke(source)
    assert sha(entry) == signature
    invoke(roll, "--rollback")
    original()
    assert not (home / ".codex").exists() and not (home / ".agents").exists()
    print(previous, "OK")


def run(archive: Path):
    assert f"-linux-{platform.machine()}.tar.gz" in archive.name
    version = archive.name.split("-")[1]
    with tempfile.TemporaryDirectory() as td:
        work = Path(td)
        release = validate(archive, work)
        for previous in ["absent", "symlink", "regular"]:
            exercise(work, release, version, previous)


if __name__ == "__main__":
    if len(sys.argv) != 2 or not __debug__:
        raise SystemExit("usage: python tests/release.py VERIFIED_NATIVE_ARCHIVE")
    run(Path(sys.argv[1]).resolve(strict=True))
