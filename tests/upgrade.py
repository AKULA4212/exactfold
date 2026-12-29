"""Check real 0.3+ snapshot compatibility across an isolated upgrade and rollback.

Run with a trusted old binary and a verified, unpacked 0.4+ release directory.
No home, runtime directory, history or configuration is inherited.
"""

import argparse
import hashlib
import os
import sqlite3
import subprocess
import tempfile
from pathlib import Path


def identifier(text):
    return hashlib.sha256(text).hexdigest()[:16]


def check(old: Path, release: Path, home: Path, thread: bool):
    link = home / ".local/bin/exactfold"
    link.parent.mkdir(parents=True)
    link.symlink_to(old)
    env = {
        "HOME": str(home),
        "XDG_RUNTIME_DIR": str(home),
        "LC_ALL": "C.UTF-8",
        "PATH": os.defpath,
    }
    if thread:
        env["CODEX_THREAD_ID"] = "upgrade"

    def run(*cmd, raw=b"", session=None):
        extra = {} if session is None else {"EXACTFOLD_SESSION": session}
        return subprocess.run(
            cmd,
            cwd=home,
            capture_output=True,
            input=raw,
            timeout=30,
            check=True,
            env={**env, **extra},
        ).stdout

    before = "\r\n".join(f"{i} row · строка 🦀" for i in range(310)).encode()
    after = before.replace(b"105 row", b"105 updated row")
    first = identifier(before)
    second = identifier(after)
    installer = release / "install.sh"
    previous = run(link, "--version").decode().strip()
    version = run(release / "exactfold", "--version").decode().strip()
    assert previous != version
    assert first.encode() in run(link, "--baseline", "sample", raw=before)
    assert run(link, "get", first) == before
    follow = b"--after-preview" in run(release / "exactfold", "--help")
    if (
        follow
        and b"--after-preview" not in run(link, "--help")
        and previous.startswith("0.5.")
    ):
        old_view = run(link, "get", first, "-b", "240")
        assert old_view.startswith(b"[preview ")

    compatible = follow and b"--after-preview" in run(link, "--help")
    if compatible:
        old_view = run(link, "get", first, "-b", "240")
        assert old_view.startswith(b"[preview ")
        original_rest = run(link, "get", first, "--after-preview", "240")
    run("bash", installer)
    installed = home / ".local/share/exactfold/releases" / version
    assert link.readlink() == installed / "exactfold"
    assert (installed / ".previous").readlink() == old
    if follow:
        args = ["get", first, "--after-preview", "240"]
        if compatible:
            assert run(link, *args) == original_rest
        # Earlier versions did not confirm delivery. Installing a new
        # binary cannot retroactively mark material as read.
        if previous.startswith("0.5."):
            try:
                run(link, *args)
            except subprocess.CalledProcessError as e:
                assert e.returncode == 2 and not e.stdout
            else:
                raise AssertionError("Unexpected receipt from an older version")
        assert run(link, "get", first, "-b", "240").startswith(b"[preview ")
        rest = run(link, *args)
        assert rest.startswith((b"[rest ", b"[full]"))
    assert run(link, "get", "@sample") == before
    assert second.encode() in run(link, "-k", "sample", raw=after)
    assert run(link, "get", "@sample") == after
    assert run(link, "get", first) == before
    assert run(link, "get", second, "106:106") == after.splitlines(True)[105]
    other = run(link, "recent", "--json", session="upgrade")
    assert not any(key.encode() in other for key in (first, second))

    run("bash", installed / "install.sh", "--rollback")
    assert link.readlink() == old
    if compatible:
        assert run(link, *args) == original_rest
    assert run(link, "get", second) == after
    assert run(link, "get", first) == before
    assert b"unchanged" in run(link, "-k", "sample", raw=after)

    run("bash", installer)
    assert run(link, "get", "@sample") == after
    if follow:
        assert run(link, *args) == rest
    databases = list(home.rglob("views.sqlite"))
    assert len(databases) == 1 and databases[0].stat().st_mode & 0o077 == 0
    db = sqlite3.connect(databases[0])
    try:
        assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
    finally:
        db.close()
    assert not (home / ".codex").exists() and not (home / ".agents").exists()
    scope = "thread" if thread else "local"
    print(f"{previous} -> {version} -> {previous} -> {version} ({scope}) OK")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("release", type=Path)
    args = parser.parse_args()
    for thread in (False, True):
        with tempfile.TemporaryDirectory(prefix="ExactFold test · ") as td:
            check(
                args.previous.resolve(strict=True),
                args.release.resolve(strict=True),
                Path(td).resolve(),
                thread,
            )


if __name__ == "__main__":
    main()
