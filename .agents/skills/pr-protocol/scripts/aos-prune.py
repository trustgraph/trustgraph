#!/usr/bin/env -S uv run --script
"""aos-prune.py — delete old fleet workspace files under the primary checkout's `.aos/`.

    aos-prune.py [--dry-run] [--days N]

Days: `--days`, else `AOS_PRUNE_DAYS` (environment, then `.aos-pr-skills.env`), else 7. An age is the newest file's.
It deletes:
  pr-<n>/                               n is neither an open PR nor an open issue, and older than the days
  issue-<n>/                            older than the days (issue-brief.sh writes it again on demand)
  fleet/merge-batch-<date>.md           older than twice the days
  fleet/handoff-coordinator-issue-<n>.md   n is not open, and older than the days
  files under tmp/ and scratch/         older than the days; then their empty subdirectories
It never touches any other name: reports/, security-review/, lane handoffs, sweep state.

Output, sorted by path:
  PRUNE|delete|<path>|<reason>          (PRUNE|would-delete|... with --dry-run)
  PRUNE|summary|dry_run=<yes|no>|deleted=<n>|kept_open=<n>|freed_mb=<x>|days=<d>
Exit 0 on success. Exit 2, with PRUNE-ERROR on stderr and nothing deleted, when a `gh` read fails, when both open
lists come back empty while a pr-<n>/ dir was written in the last day, or on a bad --days.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aos_env  # noqa: E402

DAY = 86400
LIMIT = 5000
PR_DIR = re.compile(r"^pr-(\d+)$")
ISSUE_DIR = re.compile(r"^issue-(\d+)$")
MERGE_BATCH = re.compile(r"^merge-batch-\d{4}-\d{2}-\d{2}\.md$")
ISSUE_HANDOFF = re.compile(r"^handoff-coordinator-issue-(\d+)\.md$")


def fail(msg: str) -> None:
    print(f"PRUNE-ERROR|{msg}", file=sys.stderr)
    sys.exit(2)


def primary_root() -> Path:
    for cwd in (None, str(HERE)):
        out = subprocess.run(
            ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=cwd, capture_output=True, text=True
        )
        if out.returncode == 0:
            return Path(out.stdout.strip()).parent
    fail("not-a-git-checkout")
    raise AssertionError


def config_days() -> str | None:
    return aos_env.config(HERE).get("AOS_PRUNE_DAYS")


def open_numbers(kind: str) -> set[int]:
    try:
        proc = subprocess.run(
            [
                "gh",
                kind,
                "list",
                "--state",
                "open",
                "--limit",
                str(LIMIT + 1),
                "--json",
                "number",
                "--jq",
                ".[].number",
            ],
            capture_output=True,
            text=True,
        )
    except OSError as exc:
        fail(f"gh-read-failed|kind={kind}|error={exc}")
    lines = proc.stdout.split()
    if proc.returncode != 0 or not all(x.isdigit() for x in lines):
        fail(f"gh-read-failed|kind={kind}|exit={proc.returncode}")
    if len(lines) > LIMIT:
        fail(f"gh-list-full|kind={kind}|limit={LIMIT}")
    return {int(x) for x in lines}


def newest(p: Path) -> float:
    if not p.is_dir():
        return p.lstat().st_mtime
    times = [f.lstat().st_mtime for f in p.rglob("*") if not f.is_dir()]
    return max(times) if times else p.lstat().st_mtime


def size(p: Path) -> int:
    if not p.is_dir() or p.is_symlink():
        return p.lstat().st_size
    return sum(f.lstat().st_size for f in p.rglob("*") if not f.is_dir())


def main() -> None:
    ap = argparse.ArgumentParser(description="Delete old fleet workspace files under the fleet dir (AOS_DIR).")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--days")
    a = ap.parse_args()
    raw = a.days or os.environ.get("AOS_PRUNE_DAYS") or config_days() or "7"
    if not raw.isdigit() or int(raw) < 1:
        fail(f"bad-days|days={raw}")
    days = int(raw)
    now = time.time()
    cutoff = now - days * DAY

    aos = aos_env.aos_dir(primary_root())
    pr_dirs = [p for p in aos.iterdir() if PR_DIR.match(p.name) and p.is_dir()] if aos.is_dir() else []
    open_prs = open_numbers("pr")
    open_issues = open_numbers("issue")
    open_any = open_prs | open_issues
    if not open_any and any(newest(p) > now - DAY for p in pr_dirs):
        fail("open-lists-empty|a pr-<n>/ dir was written in the last day")

    found: list[tuple[str, Path, str]] = []
    kept_open = 0

    def age(p: Path) -> str:
        return f"age={int((now - newest(p)) // DAY)}d"

    for p in pr_dirs:
        if int(PR_DIR.match(p.name).group(1)) in open_any:
            kept_open += 1
        elif newest(p) < cutoff:
            found.append((p.name, p, f"closed,{age(p)}"))
    if aos.is_dir():
        for p in aos.iterdir():
            if ISSUE_DIR.match(p.name) and p.is_dir() and newest(p) < cutoff:
                found.append((p.name, p, age(p)))
    fleet = aos / "fleet"
    if fleet.is_dir():
        for p in fleet.iterdir():
            if MERGE_BATCH.match(p.name) and newest(p) < now - 2 * days * DAY:
                found.append((f"fleet/{p.name}", p, age(p)))
            m = ISSUE_HANDOFF.match(p.name)
            if m and int(m.group(1)) not in open_any and newest(p) < cutoff:
                found.append((f"fleet/{p.name}", p, f"closed,{age(p)}"))
    for top in ("tmp", "scratch"):
        d = aos / top
        if d.is_dir():
            for f in d.rglob("*"):
                if not f.is_dir() and f.lstat().st_mtime < cutoff:
                    found.append((str(f.relative_to(aos)), f, age(f)))

    verb = "would-delete" if a.dry_run else "delete"
    freed = 0
    for rel, p, reason in sorted(found):
        freed += size(p)
        print(f"PRUNE|{verb}|{rel}|{reason}")
        if a.dry_run:
            continue
        if p.is_dir() and not p.is_symlink():
            shutil.rmtree(p)
        else:
            p.unlink()
    if not a.dry_run:
        for top in ("tmp", "scratch"):
            d = aos / top
            if d.is_dir():
                for sub in sorted((s for s in d.rglob("*") if s.is_dir()), key=lambda s: len(s.parts), reverse=True):
                    if not any(sub.iterdir()):
                        sub.rmdir()
    print(
        f"PRUNE|summary|dry_run={'yes' if a.dry_run else 'no'}|deleted={len(found)}|kept_open={kept_open}"
        f"|freed_mb={freed / 1e6:.1f}|days={days}"
    )


if __name__ == "__main__":
    main()
