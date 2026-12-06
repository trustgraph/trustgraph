"""broker_usage.py — the digest's test-broker section: where test runs went, and what they cost.

analyze_fleet.py calls `section()`. It asks `test-broker usage --runs --json`,
the one interface test-broker promises (fields are added, never renamed; its
runs.db is not read). With no `test-broker` on the PATH, the section says so
and the digest goes on.

What only test-broker knows: whether a run went to its remote runner or ran
on this machine (`where`, `boatWhy`: the JSON keys keep test-broker's names),
its CPU-minutes and remote plan hours, the runs it would steer off
(`steer.checks`: sameTree, perWorktree, budget), and the day's remote-runner
hours against its target. A run that bypassed it (TEST_BROKER_OFF,
a `*-direct` recipe, a bare pytest) is not recorded, so a low local count
proves nothing alone: the transcript sections show those.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path


def repo_slug(root: Path) -> str | None:
    url = subprocess.run(["git", "-C", str(root), "remote", "get-url", "origin"], capture_output=True, text=True)
    m = re.search(r"[:/]([^/:]+/[^/]+?)(?:\.git)?$", url.stdout.strip())
    return m.group(1) if m else None


def ask(root: Path, since: datetime, until: datetime) -> tuple[dict | None, str]:
    """test-broker's usage JSON for this repo over the window, or None and why not."""
    if not shutil.which("test-broker"):
        return None, "test-broker is not on the PATH"
    slug = repo_slug(root)
    if not slug:
        return None, "no origin remote to name the repo by"
    days = max(1, (datetime.now(until.tzinfo).date() - since.date()).days + 1)
    out = subprocess.run(["test-broker", "usage", "--runs", "--json", "--days", str(min(days, 366)), "--repo", slug],
                         capture_output=True, text=True, timeout=120)  # fmt: skip
    if out.returncode != 0:
        return None, f"test-broker usage exited {out.returncode}: {(out.stderr or out.stdout).strip()[:120]}"
    try:
        return json.loads(out.stdout), ""
    except ValueError:
        return None, "test-broker usage printed no JSON"


def owner_of(worktree: str, recs: list[dict]) -> str:
    """The session that ran in a worktree: its role and title."""
    best = None
    for r in [*recs, *(s for r in recs for s in r["subagents"])]:
        cwd = r.get("cwd") or ""
        root = worktree.rstrip("/")
        inside = cwd == root or cwd.startswith(root + "/")
        if root and inside and (best is None or r["turns"] > best["turns"]):
            best = r
    return f"{best['role']}: {(best['title'] or best['description'] or best['session'][:8])[:40]}" if best else "?"


def section(root: Path, since: datetime, until: datetime, recs: list[dict], top: int, table) -> list[str]:
    data, why = ask(root, since, until)
    lines = ["", "## Test runs (test-broker)", ""]
    if data is None:
        return lines + [f"No data: {why}."]
    runs = []
    for r in data.get("runs", []):
        try:
            ts = datetime.fromisoformat(str(r.get("startedAt", "")).replace("Z", "+00:00"))
        except ValueError:
            continue
        if since <= ts < until:
            runs.append(r)
    where = Counter(r.get("where") for r in runs)
    failed = sum(1 for r in runs if r.get("exitCode") not in (0, None))
    cpu = sum(r.get("cpuMin") or 0 for r in runs)
    plan = sum(r.get("planHours") or 0 for r in runs)
    lines.append(f"Runs: {len(runs)} (remote {where['boat']}, local {where['local']}, advised {where['advised']}); "
                 f"failed {failed}; remote runner did not start (exit 3) {sum(1 for r in runs if r.get('exitCode') == 3)}; "
                 f"{cpu:.0f} CPU-min; {plan:.1f} plan hours. Runs that bypass test-broker are not here.")  # fmt: skip
    t = data.get("today") or {}
    if t:
        lines.append(
            f"Today ({t.get('day')}): {t.get('boxHours')} remote-runner hours against a target of {t.get('target')}."
        )
    kinds: dict[tuple, Counter] = defaultdict(Counter)
    for r in runs:
        k = kinds[(r.get("suite"), r.get("shape"))]
        k["runs"] += 1
        k[r.get("where") or "?"] += 1
        k["cpu"] += r.get("cpuMin") or 0
        k["secs"] += r.get("secs") or 0
    if kinds:
        lines += ["", "By suite:", ""]
        rows = [[s, sh, k["runs"], k["boat"], k["local"], f"{k['cpu']:.0f}", f"{k['secs'] / 60:.0f}m"]
                for (s, sh), k in sorted(kinds.items(), key=lambda kv: -kv[1]["cpu"])[:top]]  # fmt: skip
        lines += table(
            ["suite", "shape", "runs", "remote", "local", "CPU-min", "wall"], rows, ":---|:---|---:|---:|---:|---:|---:"
        )
    local_why = Counter(r.get("boatWhy") or "?" for r in runs if r.get("where") == "local")
    if local_why:
        lines += ["", "Ran on this machine, by reason: " + "; ".join(f"{k} {n}" for k, n in local_why.most_common(5))]
    steer = Counter(
        c.get("check")
        for r in runs
        for c in ((r.get("steer") or {}).get("checks") or [])
        if c.get("mode", "log") == "log"
    )
    if steer:
        lines += ["", "Runs test-broker would steer off (log mode: they ran): "
                  + ", ".join(f"{k} {n}" for k, n in steer.most_common())]  # fmt: skip
    heavy = Counter(r.get("worktree") or "?" for r in runs if r.get("shape") == "whole" or r.get("heavy"))
    if heavy:
        lines += ["", "Whole or heavy runs by worktree:", ""]
        rows = [[Path(w).name, n, owner_of(w, recs)] for w, n in heavy.most_common(min(top, 8))]
        lines += table(["worktree", "runs", "session"], rows, ":---|---:|:---")
    return lines
