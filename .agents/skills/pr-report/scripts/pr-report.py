#!/usr/bin/env python3
"""pr-report.py — the owner's PR report: one HTML page with charts, tables and a summary for a time window.

    pr-report.py plan     [--repo R]                       what exists, and the window to use when nobody says
    pr-report.py generate [--since S] [--until U] [--include-today] [--replace ID]... [--repo R]
                                                           collect, write the report, print its path
    pr-report.py list     [--repo R]                       one line per report, newest first

Data: `gh` (PRs, issues, review-round comments) and this machine's Claude Code transcripts (aos_transcripts.py,
the same reader pr-session-analyze uses). Tokens from other machines are not counted. Cost is list price
(pr-session-analyze's cost_whatif.PRICES).

Windows are whole days by default, so every number is final and a re-run gives the same window:

    --since <n>d       the n full days before today (local midnight to midnight)
    --since <n>h       the n whole hours before the current hour
    --since last       from the end of the newest report to today's midnight; 7d when there is none, or when
                       it already reaches today
    --since <date>     from that date's midnight; or an ISO time
    --until <date>     to the end of that day (or an ISO time); default: today's midnight
    --include-today    end at now: today (or the current hour) is in, as a partial last column

A window of HOUR_MAX hours or less is grouped by hour, one longer than WEEK_MIN_DAYS days by week (Monday to
Sunday), and the rest by day. Each report compares with the window of the same length just before it.

Tokens come from transcripts Claude Code keeps for `cleanupPeriodDays` (its settings.json; default 30). A window
that starts before that marks its tokens incomplete (`tokPartial`, `priorTokPartial` in the JSON).

Store: `<AOS_REPORTS_DIR>/pr-reports/` (default `.aos/reports/pr-reports/`, machine-local and gitignored):

    <YYYY-MM-DDTHHMM>.html and .json   one report (the id is the generation time)
    manifest.js                        every report, newest first; each page reads it for its report picker
    index.html                         a copy of the newest report

`plan` prints, one per line:

    REPORTS|<count>|<dir>
    LAST|<id>|<since>|<until>|<hours since its end>      only when a report exists
    DEFAULT|<--since value>|<why>                           the window an unattended run uses
    REPLACE|<id>|<why>                                      an older report the default window covers (ask first)

`generate` prints `REPORT|<html path>`, `NUMBERS|<key=value ...>` (the headline numbers), `TIME|<key=value ...>`
(seconds: total, gh reads, review-round reads, transcript scan, PR linking; the reads and the scan overlap), then
`REPLACED|<id>` for each report it removed.

Exit 0: done. Exit 1: a refusal (an unknown --replace id, a bad window). Exit 2: a read failed (gh, git).
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import socket
import statistics
import time as clock
from bisect import bisect_right
import subprocess
import sys
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from datetime import date, datetime, time, timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parent
SKILLS = HERE.parents[1]
sys.path.insert(0, str(SKILLS / "pr-protocol" / "scripts"))
sys.path.insert(0, str(SKILLS / "pr-session-analyze" / "scripts"))
import aos_env  # noqa: E402
import aos_transcripts as tx  # noqa: E402
from cost_whatif import PRICES, model_key  # noqa: E402

TEMPLATE = HERE.parent / "assets" / "report.html"
KIND = "pr-reports"
ROUND_START = re.compile(r"@aos action=round-start\b")
ROLES = (
    ("Implementer", {"pr-implementer", "pr-work-on-issue", "pr-designer"}),
    ("Reviewer", {"pr-review-owner", "pr-review-subagent", "pr-security-review"}),
    ("Merger", {"pr-merger"}),
    ("Coordinator", {"pr-coordinator", "pr-director", "pr-status"}),
    ("Other", set()),
)
ROLE_NAMES = [r for r, _ in ROLES]
OVERHEAD = ROLES[3][1]  # the Coordinator group: work across many PRs, never linked to one

# Command linking ("Tokens per PR"). The branch rules link a message by its head branch, or a number in its branch,
# worktree or a `#N` in its session title. With COMMAND_LINKING on, a message they leave unlinked is linked, in order,
# by: any 3-6 digit number in the session title (`rev-5518`); the PR the session's own commands named last
# (PR_MENTIONS; before the first one, the PR it names most); and, for a subagent, its parent session's PR at that time.
# Coordinator-group sessions skip these rules: their tokens stay fleet overhead. `generate --command-linking off`
# overrides it for one run. The `TIME|` line shows its cost.
COMMAND_LINKING = True
HOUR_MAX = 72  # hours: a window this long or shorter is grouped by hour
WEEK_MIN_DAYS = 45  # days: a window longer than this is grouped by week
GH_THREADS = 6  # gh calls at once (the PR, issue and review-round reads)
PR_MENTIONS = tuple(re.compile(p) for p in (
    r"\bgh pr (?:view|diff|checks|comment|review|edit|merge|ready|checkout|close)\s+(\d+)",
    r"\bgh api \S*/(?:pulls|issues)/(\d+)",
    r"(?:pr-brief|review-package|pr-merge-land|stack-check|resolution-verify|pr-thread-watch|check-closing-intent)"
    r"\.sh\s+(?:--?\S+\s+(?:\S+\s+)?)*?(\d+)\b",
    r"--pr[= ](\d+)\b",
))  # fmt: skip


class Instrument(Exception):
    """A read failed: exit 2."""


class Refuse(Exception):
    """The request cannot be done as asked: exit 1."""


# ---------------------------------------------------------------- store


def primary_root(repo: Path) -> Path:
    out = subprocess.run(["git", "-C", str(repo), "rev-parse", "--path-format=absolute", "--git-common-dir"],
                         capture_output=True, text=True)  # fmt: skip
    if out.returncode != 0:
        raise Instrument(f"git: {repo} is not a checkout: {out.stderr.strip()}")
    return Path(out.stdout.strip()).parent


def store_dir(repo: Path, cfg: dict[str, str], make: bool = False) -> Path:
    root = primary_root(repo)
    raw = os.environ.get("AOS_REPORTS_DIR") or cfg.get("AOS_REPORTS_DIR")
    base = Path(raw).expanduser() if raw else aos_env.aos_dir(root, cfg) / "reports"
    if not base.is_absolute():
        base = root / base
    d = base / KIND
    if make:
        d.mkdir(parents=True, exist_ok=True)
        aos = aos_env.aos_dir(root, cfg)
        if base.parent == aos and not (aos / ".gitignore").exists():
            (aos / ".gitignore").write_text("*\n")
    return d


def reports(d: Path) -> list[dict]:
    """Every report in the store, newest first, from its JSON."""
    out = []
    for f in sorted(d.glob("*.json")) if d.is_dir() else []:
        try:
            data = json.loads(f.read_text())
        except (OSError, ValueError):
            continue
        if data.get("kind") != KIND:
            continue
        out.append({"id": f.stem, "file": f.stem + ".html", "since": data["since"], "until": data["until"],
                    "generated": data["generated"], "label": data.get("rangeLabel", ""), "unit": data.get("unit", ""),
                    "repo": data.get("repo", "")})  # fmt: skip
    return sorted(out, key=lambda r: r["generated"], reverse=True)


def write_manifest(d: Path) -> None:
    rows = reports(d)
    (d / "manifest.js").write_text("window.PR_REPORTS = " + json.dumps(rows, indent=1) + ";\n")
    if rows:
        shutil.copyfile(d / rows[0]["file"], d / "index.html")
    elif (d / "index.html").exists():
        (d / "index.html").unlink()


# ---------------------------------------------------------------- window


def local_tz():
    return datetime.now().astimezone().tzinfo


def parse_when(value: str, tz, end: bool = False) -> datetime:
    if re.fullmatch(r"\d{4}-\d\d-\d\d", value):
        d = date.fromisoformat(value) + timedelta(days=1 if end else 0)
        return datetime.combine(d, time(), tz)
    ts = tx.parse_ts(value) if value.endswith("Z") or re.search(r"[+-]\d\d:?\d\d$", value) else None
    if ts is None:
        try:
            ts = datetime.fromisoformat(value).replace(tzinfo=tz)
        except ValueError:
            raise Refuse(f"not a date or time: {value}") from None
    return ts


def midnight(d: date, tz) -> datetime:
    return datetime.combine(d, time(), tz)


def window(spec: str, until_spec: str | None, now: datetime, last_until: datetime | None,
           include_today: bool = False) -> tuple[datetime, datetime]:  # fmt: skip
    """The window [since, until) a `--since`/`--until` pair names (module doc, "Windows")."""
    tz = now.tzinfo
    today = midnight(now.date(), tz)
    hours = re.fullmatch(r"(\d+)h", spec)
    if until_spec:
        until = parse_when(until_spec, tz, end=True)
    elif include_today:
        until = now
    elif hours:
        until = now.replace(minute=0, second=0, microsecond=0)
    else:
        until = today
    if spec == "last":
        if last_until is not None and last_until < until:
            return last_until, until
        spec = "7d"
    if m := re.fullmatch(r"(\d+)d", spec):
        n = int(m.group(1))
        if n < 1:
            raise Refuse("--since wants at least 1d")
        u = until.astimezone(tz)
        end_day = u.date() if u == midnight(u.date(), tz) else u.date() + timedelta(days=1)
        return midnight(end_day - timedelta(days=n), tz), until
    if hours:
        if int(hours.group(1)) < 1:
            raise Refuse("--since wants at least 1h")
        return until - timedelta(hours=int(hours.group(1))), until
    return parse_when(spec, tz), until


def unit_of(since: datetime, until: datetime) -> str:
    span = until - since
    if span <= timedelta(hours=HOUR_MAX):
        return "hour"
    return "week" if span > timedelta(days=WEEK_MIN_DAYS) else "day"


def buckets(since: datetime, until: datetime, unit: str, tz) -> list[dict]:
    """The columns of the per-unit charts: each one's start and end (clipped to the window) and its labels."""
    s = since.astimezone(tz)
    if unit == "hour":
        start, step = s.replace(minute=0, second=0, microsecond=0), timedelta(hours=1)
    elif unit == "day":
        start, step = midnight(s.date(), tz), timedelta(days=1)
    else:
        start, step = midnight(s.date() - timedelta(days=s.weekday()), tz), timedelta(days=7)
    out = []
    while start < until:
        b0, b1 = max(start, since), min(start + step, until)
        a, z = b0.astimezone(tz), b1.astimezone(tz)
        partial = b0 > start or b1 < start + step
        if unit == "hour":
            short = a.strftime("%b %-d") if a.hour == 0 or not out else a.strftime("%H:%M")
            top, mid, long = (
                a.strftime("%a %b %-d"),
                a.strftime("%H:%M"),
                a.strftime("%a %b %-d %H:%M") + z.strftime("–%H:%M"),
            )
        elif unit == "day":
            short, top, mid, long = (
                a.strftime("%b %-d"),
                a.strftime("%a"),
                a.strftime("%b %-d"),
                a.strftime("%a %b %-d"),
            )
            if partial:
                long += f" ({a.strftime('%H:%M')}–{z.strftime('%H:%M') if b1 < start + step else '24:00'})"
        else:
            short, top, mid = start.strftime("%b %-d"), "Week of", start.strftime("%b %-d")
            long = f"{a.strftime('%b %-d')} – {(z - timedelta(microseconds=1)).strftime('%b %-d')}"
        out.append({"start": b0.isoformat(timespec="seconds"), "end": b1.isoformat(timespec="seconds"),
                    "short": short, "top": top, "mid": mid, "long": long + (" (partial)" if partial else ""),
                    "partial": partial})  # fmt: skip
        start += step
    return out


def range_label(since: datetime, until: datetime) -> str:
    span = until - since
    if span <= timedelta(hours=HOUR_MAX):
        h = span.total_seconds() / 3600
        return f"{h:g} hour{'' if h == 1 else 's'}"
    d = round(span.total_seconds() / 86400, 1)
    return f"{d:g} day{'' if d == 1 else 's'}"


def range_text(since: datetime, until: datetime, unit: str, tz) -> str:
    a, z = since.astimezone(tz), until.astimezone(tz)
    if unit == "hour":
        return f"{a.strftime('%b %-d %H:%M')} – {z.strftime('%b %-d %H:%M')}"
    last = (z - timedelta(microseconds=1)) if z == midnight(z.date(), tz) else z
    end = last.strftime("%b %-d, %Y") + ("" if z == midnight(z.date(), tz) else z.strftime(" (to %H:%M)"))
    return f"{a.strftime('%b %-d')} – {end}"


def transcript_floor(now: datetime) -> tuple[datetime, int]:
    """The oldest time this machine still has every transcript for: Claude Code deletes a transcript
    `cleanupPeriodDays` (settings.json; default 30) after its last write."""
    days = 30
    try:
        days = int(json.loads((tx.projects_dir().parent / "settings.json").read_text()).get("cleanupPeriodDays", 30))
    except (OSError, ValueError, TypeError, AttributeError):
        pass
    return now - timedelta(days=max(days, 1)), days


def plan(rows: list[dict], now: datetime) -> list[str]:
    """The window an unattended run uses: since the newest report's end, else the 7 full days before today."""
    out = []
    s7, u7 = window("7d", None, now, None)
    if not rows:
        out.append("DEFAULT|7d|no report yet: the 7 days before today")
    else:
        last = rows[0]
        end = datetime.fromisoformat(last["until"])
        age = (now - end).total_seconds() / 3600
        out.append(f"LAST|{last['id']}|{last['since']}|{last['until']}|{age:.1f}")
        if end >= u7:
            out.append("DEFAULT|7d|the newest report already reaches today: the 7 days before today")
        elif end < u7 - timedelta(days=7):
            out.append("DEFAULT|7d|the newest report ended over 7 days ago: the 7 days before today")
        else:
            out.append(f"DEFAULT|last|since the newest report ended ({last['until']}) to today")
    for r in rows:
        a, z = datetime.fromisoformat(r["since"]), datetime.fromisoformat(r["until"])
        if (a, z) == (s7, u7):
            out.append(f"REPLACE|{r['id']}|it has the same window: the 7 days before today")
        elif a >= s7 and z <= now:
            out.append(f"REPLACE|{r['id']}|its window ({r['since']} to {r['until']}) is inside the last 7 days")
    return out


# ---------------------------------------------------------------- gh


def gh(*args: str, repo: Path) -> str:
    try:
        out = subprocess.run(["gh", *args], cwd=repo, capture_output=True, text=True, timeout=300)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Instrument(f"gh {args[0]}: {e}") from None
    if out.returncode != 0:
        raise Instrument(f"gh {' '.join(args[:2])}: {out.stderr.strip()[:400]}")
    return out.stdout


def graphql(query: str, repo: Path, **vars: str) -> dict:
    args = ["api", "graphql", "-f", f"query={query}"]
    for k, v in vars.items():
        if v is not None:
            args += ["-f", f"{k}={v}"]
    data = json.loads(gh(*args, repo=repo))
    if data.get("errors"):
        raise Instrument(f"gh api graphql: {json.dumps(data['errors'])[:400]}")
    return data["data"]


PR_QUERY = """query($owner:String!,$name:String!,$after:String){repository(owner:$owner,name:$name){
pullRequests(first:50,after:$after,orderBy:{field:UPDATED_AT,direction:DESC}){pageInfo{hasNextPage endCursor}
nodes{number title url state isDraft createdAt updatedAt mergedAt closedAt headRefName
closingIssuesReferences(first:10){nodes{number}}}}}}"""
ISSUE_QUERY = """query($owner:String!,$name:String!,$after:String){repository(owner:$owner,name:$name){
issues(first:100,after:$after,orderBy:{field:UPDATED_AT,direction:DESC}){pageInfo{hasNextPage endCursor}
nodes{number title state createdAt updatedAt closedAt}}}}"""


def paged(query: str, key: str, stop: datetime, owner: str, name: str, repo: Path) -> list[dict]:
    """Rows updated at or after `stop`, newest update first."""
    rows, after = [], None
    while True:
        conn = graphql(query, repo, owner=owner, name=name, after=after)["repository"][key]
        for n in conn["nodes"]:
            if tx.parse_ts(n["updatedAt"]) < stop:
                return rows
            rows.append(n)
        if not conn["pageInfo"]["hasNextPage"]:
            return rows
        after = conn["pageInfo"]["endCursor"]


def open_counts(owner: str, name: str, parked: list[str], repo: Path) -> tuple[int, list[dict]]:
    labels = json.dumps(parked)
    q = f"""query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{
open:issues(states:OPEN){{totalCount}}
parked:issues(states:OPEN,labels:{labels},first:20,orderBy:{{field:CREATED_AT,direction:ASC}}){{
totalCount nodes{{number title createdAt}}}}}}}}"""
    r = graphql(q, repo, owner=owner, name=name)["repository"]
    return r["open"]["totalCount"], (r["parked"]["nodes"] if parked else [])


def review_rounds(part: list[int], owner: str, name: str, repo: Path) -> dict[int, int]:
    """Per PR (up to 15 in one query): the `action=round-start` comments the review owner posted (pr-review-owner,
    "Per round")."""
    body = " ".join(f"p{n}:pullRequest(number:{n}){{comments(first:100){{nodes{{body}}}}}}" for n in part)
    q = f"query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{body}}}}}"
    r = graphql(q, repo, owner=owner, name=name)["repository"]
    out = {}
    for n in part:
        nodes = ((r.get(f"p{n}") or {}).get("comments") or {}).get("nodes") or []
        out[n] = sum(1 for c in nodes if ROUND_START.search(c.get("body") or ""))
    return out


# ---------------------------------------------------------------- transcripts


def msg_cost(model: str, u: dict) -> float:
    i, o, r = PRICES[model_key(model or "")]
    cc = u.get("cache_creation") or {}
    w1 = cc.get("ephemeral_1h_input_tokens") or 0
    w5 = cc.get("ephemeral_5m_input_tokens") or 0
    write = u.get("cache_creation_input_tokens") or 0
    if not (w1 or w5):
        w5 = write
    return ((u.get("input_tokens") or 0) * i + (u.get("output_tokens") or 0) * o
            + (u.get("cache_read_input_tokens") or 0) * r + (w5 * 1.25 + w1 * 2) * i) / 1e6  # fmt: skip


def mentions_in(name: str, inp: dict) -> list[int]:
    """The PR numbers one tool call names (PR_MENTIONS on a Bash command; a pull-request tool's number)."""
    if name == "Bash":
        cmd = str(inp.get("command") or "")
        return [int(n) for rx in PR_MENTIONS for n in rx.findall(cmd)]
    if "pull_request" in name:
        n = inp.get("number") or inp.get("pullNumber") or inp.get("pr")
        return [int(n)] if str(n or "").isdigit() else []
    return []


def scan_file(args: tuple[str, float, float, bool]) -> dict:
    """One transcript: its role; per message in [start, end), (epoch, tokens, cache read, cost, branch, cwd); and,
    with `mentions`, every (epoch, PR number) its tool calls name, in or before the window."""
    path, start, end, mentions = args
    p = Path(path)
    st = tx.Stats(path=path, session=p.stem)
    if p.parent.name == "subagents" or "/subagents/" in path:
        meta = tx.read_meta(p)
        st.agent_type = str(meta.get("agentType") or "subagent")
        st.description = str(meta.get("description") or "")
    seen, msgs, named = set(), [], []
    branch = ""
    with p.open(errors="replace") as f:
        for line in f:
            if '"custom-title"' in line and '"customTitle"' in line:
                try:
                    st.title = json.loads(line).get("customTitle") or st.title
                except ValueError:
                    pass
                continue
            if '"type":"assistant"' not in line:
                continue
            try:
                e = json.loads(line)
            except ValueError:
                continue
            if e.get("type") != "assistant":
                continue
            b = e.get("gitBranch") or ""
            if b and b != "HEAD":
                branch = b
            msg = e.get("message") or {}
            ts = tx.parse_ts(e.get("timestamp"))
            for blk in msg.get("content") or []:
                if not isinstance(blk, dict) or blk.get("type") != "tool_use":
                    continue
                if blk.get("name") == "Skill":
                    st.skills_loaded.append(str((blk.get("input") or {}).get("skill") or "?"))
                elif mentions and ts is not None and ts.timestamp() < end:
                    named += [(ts.timestamp(), n) for n in mentions_in(str(blk.get("name")), blk.get("input") or {})]
            mid = msg.get("id") or e.get("uuid")
            if mid in seen:
                continue
            seen.add(mid)
            u = msg.get("usage") or {}
            skill = e.get("attributionSkill")
            if skill:
                st.skill_usage[skill]["turns"] += 1
                st.skill_usage[skill]["output_tokens"] += u.get("output_tokens") or 0
            if ts is None or not (start <= ts.timestamp() < end):
                continue
            tok = sum(u.get(k) or 0 for k in tx.USAGE)
            if tok:
                msgs.append((ts.timestamp(), tok, u.get("cache_read_input_tokens") or 0,
                             msg_cost(msg.get("model") or "", u), b if b and b != "HEAD" else branch,
                             Path(e.get("cwd") or "").name))  # fmt: skip
    sub = p.parent.name == "subagents"
    return {"path": path, "role": st.role(), "title": st.title, "msgs": msgs, "named": named,
            "session": p.parent.parent.name if sub else p.stem, "subagent": sub}  # fmt: skip


def role_group(role: str) -> int:
    for i, (_, names) in enumerate(ROLES):
        if role in names:
            return i
    return len(ROLES) - 1


def transcript_files(root: Path, cfg: dict[str, str], start: float) -> list[Path]:
    out = []
    for d in tx.repo_project_dirs(root, cfg.get("AOS_WORKTREE_ROOT") or ".claude/worktrees"):
        for f in d.rglob("*.jsonl"):
            try:
                if f.stat().st_mtime >= start:
                    out.append(f)
            except OSError:
                continue
    return out


class Linker:
    """Which PR a message worked on: the head branch, a number in the branch, worktree or session title (a PR, or
    an issue a PR closes)."""

    NUM = re.compile(r"(?<!\d)(\d{2,6})(?!\d)")

    def __init__(self, prs: list[dict]):
        self.head = {}
        self.num = {p["number"]: p["number"] for p in prs}
        self.issue = {}
        for p in sorted(prs, key=lambda p: p["createdAt"]):
            self.head.setdefault(p["headRefName"], p["number"])
            for i in p["closingIssuesReferences"]["nodes"]:
                self.issue[i["number"]] = p["number"]  # the newest PR that closes the issue wins

    def resolve(self, n: int) -> int | None:
        """A PR number as is, an issue number as the PR that closes it."""
        return n if n in self.num else self.issue.get(n)

    def title_number(self, title: str) -> int | None:
        for m in reversed(re.findall(r"(?<!\d)(\d{3,6})(?!\d)", title or "")):
            if pr := self.resolve(int(m)):
                return pr
        return None

    def by_number(self, text: str) -> int | None:
        for m in reversed(self.NUM.findall(text or "")):
            n = int(m)
            if n in self.num:
                return n
            if n in self.issue:
                return self.issue[n]
        return None

    def __call__(self, branch: str, cwd: str, title: str) -> int | None:
        if branch in self.head:
            return self.head[branch]
        return self.by_number(branch) or self.by_number(cwd) or self.by_number(" ".join(re.findall(r"#\d+", title)))


def link_session(res: dict, link: Linker, parent: list[tuple[float, int]] | None, extended: bool) -> list:
    """The PR (or None) of each of a session's messages: the branch rules, then the command rules (COMMAND_LINKING)."""
    out = [link(b, c, res["title"]) for _, _, _, _, b, c in res["msgs"]]
    if not extended or res["role"] in OVERHEAD:
        return out
    by_title = link.title_number(res["title"])
    known = sorted((t, pr) for t, n in res["named"] if (pr := link.resolve(n)))
    times = [t for t, _ in known]
    most = Counter(pr for _, pr in known).most_common(1)
    p_times = [t for t, _ in parent or []]
    for i, m in enumerate(res["msgs"]):
        if out[i]:
            continue
        if by_title:
            out[i] = by_title
        elif known:
            k = bisect_right(times, m[0])
            out[i] = known[k - 1][1] if k else most[0][0]
        elif parent:
            k = bisect_right(p_times, m[0])
            out[i] = parent[k - 1][1] if k else parent[0][1]
    return out


# ---------------------------------------------------------------- build


def bucket_index(ts: datetime | None, since: datetime, until: datetime, starts: list[float]) -> int | None:
    """The column `ts` falls in: -1 before the window, len(starts) at or after its end."""
    if ts is None:
        return None
    if ts < since:
        return -1
    if ts >= until:
        return len(starts)
    return bisect_right(starts, ts.timestamp()) - 1


def machine_name() -> str:
    """The short host name: the `@<machine>` an agent signature names on this box (aos-tag.sh)."""
    return socket.gethostname().split(".")[0] or "this machine"


def build(repo: Path, since: datetime, until: datetime, now: datetime, jobs: int, machine: str,
          extended: bool = COMMAND_LINKING) -> dict:  # fmt: skip
    """Read gh and the transcripts (at once: gh calls in threads, the scan in processes) and count the window."""
    tz = since.tzinfo
    t0 = clock.monotonic()
    root = primary_root(repo)
    cfg = aos_env.config(repo)
    span = until - since
    p_since = since - span
    unit = unit_of(since, until)
    cols = buckets(since, until, unit, tz)
    starts = [datetime.fromisoformat(b["start"]).timestamp() for b in cols]
    n_b = len(cols)
    floor, keep_days = transcript_floor(now)

    def ts(v):
        return tx.parse_ts(v)

    def in_win(t, a=since, b=until):
        return t is not None and a <= t < b

    def col(t):
        return bucket_index(t, since, until, starts)

    def state_at(p):
        m, c = ts(p["mergedAt"]), ts(p["closedAt"])
        if m and m < until:
            return "merged", m
        if c and c < until:
            return "closed", c
        return "open", None

    def keep(p, a, b, toks):
        created = ts(p["createdAt"])
        st, at = state_at(p)
        return created < b and (in_win(created, a, b) or (at and in_win(at, a, b)) or toks.get(p["number"]))

    view = json.loads(gh("repo", "view", "--json", "nameWithOwner,url", repo=repo))
    nwo = view["nameWithOwner"]
    owner, name = nwo.split("/", 1)
    parked_labels = (cfg.get("AOS_PARKED") or "").split()
    start, end = p_since.timestamp(), until.timestamp()
    files = transcript_files(root, cfg, start)
    link_t = rounds_t = 0.0
    with ProcessPoolExecutor(max_workers=max(1, jobs)) as px, ThreadPoolExecutor(GH_THREADS) as tp:
        scanning = px.map(scan_file, [(str(f), start, end, extended) for f in files], chunksize=8)
        f_prs = tp.submit(paged, PR_QUERY, "pullRequests", p_since, owner, name, repo)
        f_iss = tp.submit(paged, ISSUE_QUERY, "issues", p_since, owner, name, repo)
        f_open = tp.submit(open_counts, owner, name, parked_labels, repo)
        prs_all, issues_all, (open_now, parked) = f_prs.result(), f_iss.result(), f_open.result()
        t_gh = clock.monotonic() - t0

        def ask_rounds(nums):
            return [tp.submit(review_rounds, nums[i : i + 15], owner, name, repo) for i in range(0, len(nums), 15)]

        early = [p["number"] for p in prs_all if keep(p, since, until, {})]
        round_futs = ask_rounds(early)  # the PRs the window keeps by date; those it keeps by tokens follow
        results = list(scanning)
        t_scan = clock.monotonic() - t0

        # Tokens.
        t2 = clock.monotonic()
        link = Linker(prs_all)
        tok = [[0.0] * len(ROLES) for _ in range(n_b)]
        cost_b = [0.0] * n_b
        pr_tok: dict[int, list[float]] = defaultdict(lambda: [0.0] * n_b)
        pr_cost: dict[int, float] = defaultdict(float)
        prior = {"tok": 0.0, "cost": 0.0, "pr_tok": defaultdict(float)}
        cache_read = total = linked = overhead = 0.0
        timeline: dict[str, list[tuple[float, int]]] = {}
        for res in sorted(results, key=lambda r: r["subagent"]):  # each parent session before its subagents
            prs_of = link_session(res, link, timeline.get(res["session"]) if res["subagent"] else None, extended)
            if not res["subagent"]:
                timeline[res["session"]] = sorted((m[0], pr) for m, pr in zip(res["msgs"], prs_of) if pr)
            g = role_group(res["role"])
            for (t, n, cr, c, _branch, _cwd), pr in zip(res["msgs"], prs_of):
                if t < since.timestamp():
                    prior["tok"] += n
                    prior["cost"] += c
                    if pr:
                        prior["pr_tok"][pr] += n
                    continue
                i = bisect_right(starts, t) - 1
                tok[i][g] += n
                cost_b[i] += c
                total += n
                cache_read += cr
                if pr:
                    pr_tok[pr][i] += n
                    pr_cost[pr] += c
                    linked += n
                elif res["role"] in OVERHEAD:
                    overhead += n
        link_t = clock.monotonic() - t2

        cur = [p for p in prs_all if keep(p, since, until, pr_tok)]
        t3 = clock.monotonic()
        round_futs += ask_rounds(sorted({p["number"] for p in cur} - set(early)))
        rounds = {}
        for f in round_futs:
            rounds.update(f.result())
        rounds_t = clock.monotonic() - t3

    out_prs = []
    for p in cur:
        created = ts(p["createdAt"])
        st, at = state_at(p)
        ttm = round((at - created).total_seconds() / 3600, 2) if st == "merged" else None
        out_prs.append({
            "n": p["number"], "title": p["title"], "url": p["url"], "state": st, "draft": p["isDraft"],
            "opened": col(created), "openedAt": p["createdAt"],
            "end": col(at) if at and at >= since else None, "ttm": ttm, "rounds": rounds.get(p["number"], 0),
            "issues": len(p["closingIssuesReferences"]["nodes"]),
            "tok": [round(v / 1e6, 4) for v in pr_tok.get(p["number"], [0.0] * n_b)],
            "cost": round(pr_cost.get(p["number"], 0.0), 2),
        })  # fmt: skip

    # Issues: per column, and open at each column's end, counted back from today's total.
    filed = [0] * n_b
    closed = [0] * n_b
    created_after_until = closed_after_until = 0
    for it in issues_all:
        c, x = ts(it["createdAt"]), ts(it["closedAt"])
        if in_win(c):
            filed[col(c)] += 1
        if in_win(x):
            closed[col(x)] += 1
        created_after_until += c >= until
        closed_after_until += bool(x and x >= until and c < until)
    open_end = [0] * n_b
    o = open_now - created_after_until + closed_after_until
    for i in reversed(range(n_b)):
        open_end[i] = o
        o = o - filed[i] + closed[i]
    open_start = o

    # The window before, for the comparisons.
    p_prs = [p for p in prs_all if keep(p, p_since, since, prior["pr_tok"])]
    p_merged = [p for p in p_prs if p["mergedAt"] and in_win(ts(p["mergedAt"]), p_since, since)]
    p_touched = [p for p in p_prs if prior["pr_tok"].get(p["number"])]
    p_ttm = [(ts(p["mergedAt"]) - ts(p["createdAt"])).total_seconds() / 3600 for p in p_merged]
    p_total_pr_tok = sum(prior["pr_tok"].get(p["number"], 0) for p in p_touched)
    prior_out = {
        "opened": sum(1 for p in p_prs if in_win(ts(p["createdAt"]), p_since, since)),
        "merged": len(p_merged),
        "closedNm": sum(1 for p in p_prs if not p["mergedAt"] and p["closedAt"] and in_win(ts(p["closedAt"]), p_since, since)),
        "ttm": round(statistics.median(p_ttm), 2) if p_ttm else None,
        "issuesPerPr": round(sum(len(p["closingIssuesReferences"]["nodes"]) for p in p_merged) / len(p_merged), 3) if p_merged else None,
        "filed": sum(1 for it in issues_all if in_win(ts(it["createdAt"]), p_since, since)),
        "issClosed": sum(1 for it in issues_all if in_win(ts(it["closedAt"]), p_since, since)),
        "tok": round(prior["tok"] / 1e6, 3),
        "cost": round(prior["cost"], 2),
        "tokPerPr": round(p_total_pr_tok / len(p_touched) / 1e6, 3) if p_touched else None,
    }  # fmt: skip

    return {
        "kind": KIND,
        "repo": nwo,
        "repoUrl": view["url"],
        "machine": machine,
        "generated": now.isoformat(timespec="seconds"),
        "since": since.isoformat(timespec="seconds"),
        "until": until.isoformat(timespec="seconds"),
        "tz": str(tz),
        "unit": unit,
        "rangeLabel": range_label(since, until),
        "rangeText": range_text(since, until, unit, tz),
        "buckets": cols,
        "filed": filed, "issClosed": closed, "openEnd": open_end, "openStart": open_start,
        "roles": ROLE_NAMES,
        "tok": [[round(v / 1e6, 4) for v in row] for row in tok],
        "cost": [round(c, 2) for c in cost_b],
        "cacheShare": round(cache_read / total, 3) if total else 0,
        "linkedShare": round(linked / total, 3) if total else 0,
        "overheadShare": round(overhead / total, 3) if total else 0,
        "commandLinking": extended,
        "tokensFrom": floor.isoformat(timespec="seconds"), "keepDays": keep_days,
        "tokPartial": since < floor, "priorTokPartial": p_since < floor,
        "timings": {"gh": round(t_gh, 1), "rounds": round(rounds_t, 1), "scan": round(t_scan, 1),
                    "link": round(link_t, 1), "total": round(clock.monotonic() - t0, 1)},
        "transcripts": len(files),
        "prior": prior_out,
        "parked": [[i["number"], i["title"], (until - ts(i["createdAt"])).days] for i in parked],
        "parkedLabels": parked_labels,
        "prs": sorted(out_prs, key=lambda p: -sum(p["tok"])),
    }  # fmt: skip


def numbers(data: dict) -> dict:
    """The window's headline numbers, as the page's top cards show them."""
    prs = data["prs"]
    merged = [p for p in prs if p["state"] == "merged" and p["end"] is not None]
    tok = sum(sum(r) for r in data["tok"])
    return {
        "since": data["since"], "until": data["until"],
        "prs_opened": sum(1 for p in prs if p["opened"] >= 0),
        "prs_merged": len(merged),
        "prs_closed_unmerged": sum(1 for p in prs if p["state"] == "closed" and p["end"] is not None),
        "median_merge_h": round(statistics.median(p["ttm"] for p in merged), 1) if merged else "-",
        "issues_filed": sum(data["filed"]), "issues_closed": sum(data["issClosed"]),
        "issues_open": data["openEnd"][-1], "unit": data["unit"],
        "machine": data["machine"], "tokens_m": round(tok, 1), "cost_usd": round(sum(data["cost"])),
    }  # fmt: skip


def render(data: dict) -> str:
    return TEMPLATE.read_text().replace("__DATA__", json.dumps(data).replace("</", "<\\/"))


# ---------------------------------------------------------------- commands


def cmd_generate(a, repo: Path, now: datetime) -> int:
    cfg = aos_env.config(repo)
    d = store_dir(repo, cfg, make=True)
    rows = reports(d)
    ids = {r["id"] for r in rows}
    for rid in a.replace:
        if rid not in ids:
            raise Refuse(f"--replace {rid}: no such report in {d}")
    last_until = datetime.fromisoformat(rows[0]["until"]) if rows else None
    since, until = window(a.since, a.until, now, last_until, a.include_today)
    if since >= until:
        raise Refuse(f"empty window: {since.isoformat()} to {until.isoformat()}")
    data = build(repo, since, until, now, a.jobs, a.machine or machine_name(), a.command_linking == "on")
    rid = now.strftime("%Y-%m-%dT%H%M")
    k = 2
    while (d / f"{rid}.json").exists() and rid not in a.replace:
        rid = f"{now.strftime('%Y-%m-%dT%H%M')}-{k}"
        k += 1
    data["id"] = rid
    (d / f"{rid}.json").write_text(json.dumps(data, indent=1))
    (d / f"{rid}.html").write_text(render(data))
    for old in a.replace:
        if old == rid:
            continue
        for ext in (".html", ".json"):
            (d / f"{old}{ext}").unlink(missing_ok=True)
    write_manifest(d)
    print(f"REPORT|{d / (rid + '.html')}")
    print("NUMBERS|" + " ".join(f"{k}={v}" for k, v in numbers(data).items()))
    tm = data["timings"]
    print(f"TIME|total={tm['total']}s gh={tm['gh']}s rounds={tm['rounds']}s scan={tm['scan']}s link={tm['link']}s "
          f"files={data['transcripts']} "
          f"command_linking={'on' if data['commandLinking'] else 'off'} linked={data['linkedShare']}")  # fmt: skip
    for old in a.replace:
        if old != rid:
            print(f"REPLACED|{old}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="pr-report.py", description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("plan", "generate", "list"):
        p = sub.add_parser(name)
        p.add_argument("--repo", default=".", help="any checkout of the repo (default: the cwd)")
        p.add_argument("--now", help=argparse.SUPPRESS)  # tests: a fixed clock
        if name == "generate":
            p.add_argument("--since", default="7d")
            p.add_argument("--until")
            p.add_argument("--include-today", action="store_true", help="end at now (a partial last column)")
            p.add_argument("--replace", action="append", default=[], metavar="ID")
            p.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 2))
            p.add_argument("--command-linking", choices=("on", "off"), default="on" if COMMAND_LINKING else "off",
                           help="override COMMAND_LINKING for this run")  # fmt: skip
            p.add_argument("--machine", help="the name the report gives this machine (default: the short host name)")
    a = ap.parse_args(argv)
    tz = local_tz()
    now = (parse_when(a.now, tz) if a.now else datetime.now(tz)).astimezone(tz)
    repo = Path(a.repo).resolve()
    try:
        if a.cmd == "generate":
            return cmd_generate(a, repo, now)
        d = store_dir(repo, aos_env.config(repo))
        rows = reports(d)
        if a.cmd == "plan":
            print(f"REPORTS|{len(rows)}|{d}")
            print("\n".join(plan(rows, now)))
        else:
            for r in rows:
                print(f"{r['id']}|{r['since']}|{r['until']}|{r['label']}|{d / r['file']}")
        return 0
    except Refuse as e:
        print(f"pr-report: {e}", file=sys.stderr)
        return 1
    except Instrument as e:
        print(f"pr-report: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
