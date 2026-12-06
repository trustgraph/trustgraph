"""worktree-size.sh: one WARN line when a worktree root passes its size limit, from a cache read in the background."""
from __future__ import annotations

import fcntl
import os
import subprocess
import threading
import time
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "worktree-size.sh"
GIB = 1024**3


@pytest.fixture
def run(tmp_path: Path):
    root = tmp_path / "worktrees"
    root.mkdir()
    (root / "f").write_bytes(b"x" * 8192)
    cache = tmp_path / "size"

    def go(limit: str = "50", **env: str) -> subprocess.CompletedProcess:
        cfg = tmp_path / "aos-pr-skills.env"
        cfg.write_text(f'AOS_WORKTREES_WARN_DIR="{root}"\nAOS_WORKTREES_WARN_GIB="{limit}"\n')
        full = {**os.environ, "AOS_PR_SKILLS_ENV": str(cfg), "AOS_WORKTREES_SIZE_CACHE": str(cache), **env}
        return subprocess.run([str(SCRIPT)], capture_output=True, text=True, cwd=tmp_path, env=full, timeout=30)

    go.root, go.cache = root, cache  # type: ignore[attr-defined]
    return go


def test_a_fresh_cache_over_the_limit_prints_one_warn_line(run):
    run.cache.write_text(f"{int(time.time())} {60 * GIB}\n")
    r = run()
    assert r.returncode == 0 and r.stdout == ""
    assert r.stderr.splitlines() == [
        f"WARN|worktrees|{run.root} holds 60 GiB, over the 50 GiB limit (AOS_WORKTREES_WARN_GIB): "
        f"run `just prune-worktrees --dry-run --root {run.root}`"
    ]


def test_under_the_limit_or_off_prints_nothing(run):
    run.cache.write_text(f"{int(time.time())} {40 * GIB}\n")
    assert run().stderr == ""
    run.cache.write_text(f"{int(time.time())} {60 * GIB}\n")
    assert run(limit="0").stderr == ""


def test_a_stale_cache_warns_from_the_old_size_and_is_read_again(run):
    run.cache.write_text(f"1 {60 * GIB}\n")
    r = run(AOS_WORKTREES_SIZE_SYNC="1")
    assert r.returncode == 0 and "holds 60 GiB" in r.stderr
    at, size = run.cache.read_text().split()
    assert at != "1" and 0 < int(size) < GIB
    assert run().stderr == ""


def test_no_cache_prints_nothing_and_starts_a_read(run):
    r = run(AOS_WORKTREES_SIZE_SYNC="1")
    assert r.returncode == 0 and r.stderr == ""
    assert run.cache.exists()


def test_a_stale_cache_is_read_in_the_background_and_the_script_does_not_wait(run, tmp_path):
    # #3642: a stub `du` waits on a named pipe, so the read is still running when the script returns. No sleep:
    # the test waits on the pipe and on the read's lock.
    fifo = tmp_path / "du-gate"
    os.mkfifo(fifo)
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "du").write_text(f'#!/bin/sh\nread k < "{fifo}"\nprintf \'%s\\t%s\\n\' "$k" "$2"\n')
    (bin_dir / "du").chmod(0o755)
    run.cache.write_text(f"1 {60 * GIB}\n")
    r = run(PATH=f"{bin_dir}:{os.environ['PATH']}")
    assert r.returncode == 0 and "holds 60 GiB" in r.stderr
    assert run.cache.read_text() == f"1 {60 * GIB}\n"  # the script returned; the read has not written yet

    opened = threading.Event()

    def release() -> None:
        with open(fifo, "w") as gate:  # blocks until the stub `du` opens the pipe: the read holds its lock
            opened.set()
            gate.write("8\n")

    t = threading.Thread(target=release, daemon=True)
    t.start()
    assert opened.wait(20), "the background read never ran du"
    t.join(20)
    with open(f"{run.cache}.lock", "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)  # the read ends: it held this lock from before du to its last write
    at, size = run.cache.read_text().split()
    assert at != "1" and size == str(8 * 1024)
