#!/usr/bin/env python3
"""aos-reports.py — the fleet's report store: session, analyze and improve reports.

    aos-reports.py dir [sessions|analyze|improve]   print (and make) the directory
    aos-reports.py required [--role R]              exit 0 when R must write a session report
    aos-reports.py new --role R [--lane L] [--title T]
                                                    write a session report skeleton, print its path
    aos-reports.py check <path>                     exit 1 and list each problem in a session report
    aos-reports.py has [--session S] [--thread T]   exit 0 when a session report names S or T
    aos-reports.py list [--kind K] [--since S] [--role R] [-n N]
    aos-reports.py digest [--since S]               session reports grouped by target, one line each
    aos-reports.py last [--kind K] [--field F]      print the newest report's path, or one of its keys

The store is `AOS_REPORTS_DIR` in `.aos-pr-skills.env`, relative to the primary
checkout (or absolute). It is machine-local by default (`.aos/reports`, which
`.aos/.gitignore` keeps out of git):

    sessions/<YYYY-MM-DD>/<HHMMSS>-<role>[-<lane>]-<session8>.md
    analyze/<YYYY-MM-DDTHHMM>.md and .json  (pr-session-analyze; `until` is the window's end)
    improve/<YYYY-MM-DDTHHMM>.md            (pr-skills-improve)

`AOS_SESSION_REPORTS` names the roles that write a session report before they
stand down; empty means none do. `t3-thread.py done` applies that rule to
`AOS_SKILL` itself, then asks `has`. `has` counts only a report that passes
`check`: the skeleton `new` writes does not.

A session report is front matter (`key: value`, one per line) and five
headings. Each bullet under Biting, Worked and Proposals starts with a
`[target]`: a skill name, a repo path, or a script name. `digest` groups by
target, so a reader sees every report's word on one skill in one place.

`new` fills the numbers it can read: the ids from `CLAUDE_CODE_SESSION_ID`,
`T3CODE_THREAD_ID` and `AOS_AGENT`, and the token, cache and compaction counts
from this session's transcript (aos_transcripts.py). `--since` takes `<n>d`,
`<n>h`, or an ISO date or time.

Exit 0: done, or yes. Exit 1: no, or a check found problems. Exit 2: usage.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from collections import defaultdict
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aos_env  # noqa: E402
import aos_transcripts as tx  # noqa: E402

KINDS = ("sessions", "analyze", "improve")
HEADINGS = ("Summary", "Biting", "Worked", "Proposals", "Numbers")
TAGGED = ("Biting", "Worked", "Proposals")
REQUIRED_KEYS = ("kind", "role", "ended")
MAX_BODY_LINES = 120


def primary_root() -> Path:
    out = subprocess.run(
        ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], capture_output=True, text=True
    )
    if out.returncode != 0:
        out = subprocess.run(
            ["git", "-C", str(HERE), "rev-parse", "--path-format=absolute", "--git-common-dir"],
            capture_output=True, text=True, check=True,
        )  # fmt: skip
    return Path(out.stdout.strip()).parent


def config() -> dict[str, str]:
    """The `.aos-pr-skills.env` of the checkout this script sits in, as t3-thread.py and board_core.py read it."""
    return aos_env.config(HERE)


def store(cfg: dict[str, str]) -> Path:
    raw = os.environ.get("AOS_REPORTS_DIR") or cfg.get("AOS_REPORTS_DIR")
    if not raw:
        return aos_env.aos_dir(primary_root(), cfg) / "reports"
    p = Path(raw).expanduser()
    return p if p.is_absolute() else primary_root() / p


def kind_dir(cfg: dict[str, str], kind: str) -> Path:
    d = store(cfg) / kind
    d.mkdir(parents=True, exist_ok=True)
    gi = store(cfg).parent / ".gitignore"
    if store(cfg).parent == aos_env.aos_dir(primary_root(), cfg) and not gi.exists():
        gi.write_text("*\n")
    return d


def since_arg(value: str | None) -> datetime | None:
    if not value:
        return None
    m = re.fullmatch(r"(\d+)([dh])", value)
    now = datetime.now(timezone.utc)
    if m:
        n = int(m.group(1))
        return now - (timedelta(days=n) if m.group(2) == "d" else timedelta(hours=n))
    ts = tx.parse_ts(value)
    if ts is None:
        print(f"aos-reports.py: --since wants <n>d, <n>h or an ISO time, not {value!r}", file=sys.stderr)
        raise SystemExit(2)
    return ts


def front(text: str) -> tuple[dict[str, str], str]:
    if not text.startswith("---\n"):
        return {}, text
    end = text.find("\n---\n", 4)
    if end < 0:
        return {}, text
    meta = {}
    for line in text[4:end].splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            meta[k.strip()] = v.strip()
    return meta, text[end + 5 :]


def sections(body: str) -> dict[str, list[str]]:
    out: dict[str, list[str]] = {}
    cur = None
    for line in body.splitlines():
        m = re.match(r"^## (.+?)\s*$", line)
        if m:
            cur = m.group(1)
            out[cur] = []
        elif cur is not None:
            out[cur].append(line)
    return out


def bullets(lines: list[str]) -> list[str]:
    items: list[str] = []
    for line in lines:
        if line.startswith("- "):
            items.append(line[2:].strip())
        elif items and line.startswith("  ") and line.strip():
            items[-1] += " " + line.strip()
    return items


def report_files(cfg: dict[str, str], kind: str) -> list[Path]:
    d = store(cfg) / kind
    return sorted(d.rglob("*.md")) if d.is_dir() else []


def report_time(path: Path, meta: dict[str, str]) -> datetime | None:
    for key in ("ended", "until", "date", "started"):
        ts = tx.parse_ts(meta.get(key))
        if ts:
            return ts
    m = re.search(r"(\d{4}-\d{2}-\d{2})", str(path))
    return tx.parse_ts(m.group(1)) if m else None


def load(cfg, kind, since=None, role=None):
    out = []
    for p in report_files(cfg, kind):
        meta, body = front(p.read_text(encoding="utf-8", errors="replace"))
        ts = report_time(p, meta)
        if since and (ts is None or ts < since):
            continue
        if role and meta.get("role") != role:
            continue
        out.append((ts or datetime.min.replace(tzinfo=timezone.utc), p, meta, body))
    out.sort(key=lambda r: r[0])
    return out


def cmd_required(cfg, role: str | None) -> int:
    roles = cfg.get("AOS_SESSION_REPORTS", "").split()
    role = role or os.environ.get("AOS_SKILL", "")
    print("yes" if role and role in roles else "no")
    return 0 if role and role in roles else 1


def cmd_new(cfg, role: str, lane: str, title: str) -> int:
    now = datetime.now(timezone.utc)
    sid = os.environ.get("CLAUDE_CODE_SESSION_ID", "")
    nums: dict = {}
    path = tx.find_session(sid) if sid else None
    if path:
        nums = tx.session_summary(path)
    name = f"{now:%H%M%S}-{role}" + (f"-{re.sub(r'[^a-z0-9]+', '-', lane.lower())}" if lane else "")
    name += f"-{sid[:8] or 'nosession'}.md"
    out = kind_dir(cfg, "sessions") / f"{now:%Y-%m-%d}" / name
    out.parent.mkdir(parents=True, exist_ok=True)
    meta = {
        "kind": "session",
        "role": role,
        "lane": lane,
        "title": title,
        "agent": os.environ.get("AOS_AGENT", ""),
        "session": sid,
        "thread": os.environ.get("T3CODE_THREAD_ID", ""),
        "repo": primary_root().name,
        "started": nums.pop("started", ""),
        "ended": f"{now:%Y-%m-%dT%H:%MZ}",
        **nums,
        "prs_opened": "",
        "prs_merged": "",
        "issues_filed": "",
    }
    body = [
        "---",
        *(f"{k}: {v}" for k, v in meta.items()),
        "---",
        "",
        "## Summary",
        "",
        "## Biting",
        "",
        "## Worked",
        "",
        "## Proposals",
        "",
        "## Numbers",
        "",
    ]
    out.write_text("\n".join(body), encoding="utf-8")
    print(out)
    return 0


def problems_in(path: Path) -> list[str]:
    meta, body = front(path.read_text(encoding="utf-8", errors="replace"))
    probs = [f"front matter: no `{k}`" for k in REQUIRED_KEYS if not meta.get(k)]
    if not meta:
        return ["no front matter: start the file with `---`"]
    secs = sections(body)
    probs += [f"no `## {h}` heading" for h in HEADINGS if h not in secs]
    if "Summary" in secs and not any(line.strip() for line in secs["Summary"]):
        probs.append("Summary is empty")
    for h in TAGGED:
        for item in bullets(secs.get(h, [])):
            if not re.match(r"^\[[^\]]+\]", item):
                probs.append(f"{h}: a bullet without a [target]: {item[:60]}")
    if not any(bullets(secs.get(h, [])) for h in TAGGED):
        probs.append("Biting, Worked and Proposals are all empty")
    n = len(body.splitlines())
    if n > MAX_BODY_LINES:
        probs.append(f"body is {n} lines; keep it under {MAX_BODY_LINES}")
    return probs


def cmd_check(path: str) -> int:
    probs = problems_in(Path(path))
    for p in probs:
        print(f"PROBLEM|{p}")
    print("CHECK|ok" if not probs else f"CHECK|{len(probs)} problem(s)")
    return 1 if probs else 0


def cmd_has(cfg, session: str | None, thread: str | None) -> int:
    if not session and not thread:
        print("aos-reports.py has: give --session or --thread", file=sys.stderr)
        return 2
    unfinished = []
    for _, p, meta, _ in load(cfg, "sessions"):
        if (session and meta.get("session") == session) or (thread and meta.get("thread") == thread):
            probs = problems_in(p)
            if not probs:
                print(p)
                return 0
            unfinished.append((p, probs))
    # stdout, not stderr: t3-thread.py reads any stderr as a broken read.
    for p, probs in unfinished:
        print(f"UNFINISHED|{p}|" + "; ".join(probs))
    return 1


def cmd_list(cfg, kind, since, role, n) -> int:
    rows = load(cfg, kind, since, role)
    for ts, p, meta, body in rows[-n:] if n else rows:
        secs = sections(body)
        counts = "|".join(f"{h.lower()}={len(bullets(secs.get(h, [])))}" for h in TAGGED) if kind == "sessions" else ""
        bits = [f"{ts:%Y-%m-%dT%H:%MZ}", meta.get("role", kind), meta.get("lane", ""), str(p)]
        print("REPORT|" + "|".join(bits) + (f"|{counts}" if counts else ""))
    print(f"COUNT|{len(rows)}")
    return 0


def cmd_digest(cfg, since) -> int:
    rows = load(cfg, "sessions", since)
    by_target: dict[str, list[str]] = defaultdict(list)
    print(f"# Session reports: {len(rows)}" + (f" since {since:%Y-%m-%dT%H:%MZ}" if since else ""))
    print()
    print("| ended | role | lane | turns | out tok | cache hit | peak ctx | compactions | subagents | file |")
    print("| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |")
    for ts, p, meta, body in rows:
        cells = [f"{ts:%m-%dT%H:%M}", meta.get("role", ""), meta.get("lane", "")]
        cells += [meta.get(k, "") for k in ("turns", "tokens_output", "cache_hit", "peak_context", "compactions")]
        cells += [meta.get("subagents", ""), p.name]
        print("| " + " | ".join(cells) + " |")
        secs = sections(body)
        who = f"{meta.get('role', '?')}{'/' + meta['lane'] if meta.get('lane') else ''}@{ts:%m-%d}"
        for h in TAGGED:
            for item in bullets(secs.get(h, [])):
                m = re.match(r"^\[([^\]]+)\]\s*(.*)$", item)
                target, text = (m.group(1), m.group(2)) if m else ("untagged", item)
                text = text if len(text) <= 240 else text[:237] + "..."
                by_target[target.strip()].append(f"- {h.lower()}: {text} ({who})")
        summary = " ".join(line.strip() for line in secs.get("Summary", []) if line.strip())
        if summary:
            by_target["_summaries"].append(f"- {who}: {summary[:300]}")
    for target in sorted(by_target, key=lambda t: (t == "_summaries", -len(by_target[t]), t)):
        print()
        print(f"## [{target}] ({len(by_target[target])})")
        print("\n".join(by_target[target]))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(prog="aos-reports.py", description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    d = sub.add_parser("dir")
    d.add_argument("kind", nargs="?", choices=KINDS)
    r = sub.add_parser("required")
    r.add_argument("--role")
    nw = sub.add_parser("new")
    nw.add_argument("--role", required=True)
    nw.add_argument("--lane", default="")
    nw.add_argument("--title", default="")
    c = sub.add_parser("check")
    c.add_argument("path")
    h = sub.add_parser("has")
    h.add_argument("--session")
    h.add_argument("--thread")
    ls = sub.add_parser("list")
    ls.add_argument("--kind", choices=KINDS, default="sessions")
    ls.add_argument("--since")
    ls.add_argument("--role")
    ls.add_argument("-n", type=int, default=0)
    dg = sub.add_parser("digest")
    dg.add_argument("--since")
    la = sub.add_parser("last")
    la.add_argument("--kind", choices=KINDS, default="improve")
    la.add_argument("--field", help="print this front-matter key of the newest report, not its path")
    a = ap.parse_args()
    cfg = config()
    if a.cmd == "dir":
        print(kind_dir(cfg, a.kind) if a.kind else store(cfg))
        return 0
    if a.cmd == "required":
        return cmd_required(cfg, a.role)
    if a.cmd == "new":
        return cmd_new(cfg, a.role, a.lane, a.title)
    if a.cmd == "check":
        return cmd_check(a.path)
    if a.cmd == "has":
        return cmd_has(cfg, a.session, a.thread)
    if a.cmd == "list":
        return cmd_list(cfg, a.kind, since_arg(a.since), a.role, a.n)
    if a.cmd == "digest":
        return cmd_digest(cfg, since_arg(a.since))
    rows = load(cfg, a.kind)
    if not rows:
        return 1
    if a.field:
        print(rows[-1][2].get(a.field, ""))
        return 0 if rows[-1][2].get(a.field) else 1
    print(rows[-1][1])
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:  # exit 1 means "no"; a crash must not read as one
        print(f"aos-reports.py: {type(exc).__name__}: {exc}", file=sys.stderr)
        sys.exit(2)
