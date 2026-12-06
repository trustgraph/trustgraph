#!/usr/bin/env python3
"""Token usage report over local Claude Code session transcripts.

Reads the JSONL transcripts Claude Code keeps under
``~/.claude/projects/<project-slug>/``:

- ``<session-id>.jsonl`` — the top-level (human-facing) session.
- ``<session-id>/subagents/agent-<agent-id>.jsonl`` (+ a sibling
  ``.meta.json`` with ``agentType``/``description``/``model``/
  ``parentAgentId``/``spawnDepth``) — every dispatched subagent's own
  transcript, including nested forks and Workflow-spawned agents under
  ``subagents/workflows/wf_*/``. These are real, persisted files, not
  ephemeral — a subagent's token cost is fully recoverable from them.

Each assistant turn carries its own ``usage`` block plus (when a skill
was active) ``attributionSkill``, so tool, skill, subagent-type and model
are all first-class attribution dimensions rather than inferred.
"""

import argparse
import json
import subprocess
import sys
from collections import defaultdict
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from analyze_fleet import repo_dirs  # noqa: E402

USAGE_FIELDS = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")


def iter_entries(path: Path):
    with path.open(errors="replace") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                yield json.loads(line)
            except json.JSONDecodeError:
                continue


def parse_ts(entry: dict):
    ts = entry.get("timestamp")
    if not ts:
        return None
    try:
        return datetime.fromisoformat(ts.replace("Z", "+00:00"))
    except ValueError:
        return None


def extract_text(content) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return " ".join(b.get("text", "") for b in content if isinstance(b, dict) and b.get("type") == "text")
    return ""


def tool_label(name: str, inp: dict) -> str:
    if name == "Skill":
        return f"skill:{inp.get('skill', '?')}"
    return name or "tool_result:?"


def add_usage(target: dict, usage: dict) -> None:
    for field in USAGE_FIELDS:
        target[field] += usage.get(field, 0) or 0


class Totals:
    """One accumulator, reused for a session and for the whole run."""

    def __init__(self):
        self.by_tool = defaultdict(lambda: defaultdict(int))
        self.tool_calls = defaultdict(int)
        self.by_skill = defaultdict(lambda: defaultdict(int))
        self.by_model = defaultdict(lambda: defaultdict(int))
        self.subagent_dispatches = 0
        self.subagent_by_type = defaultdict(lambda: defaultdict(int))
        self.subagent_calls_by_type = defaultdict(int)

    def grand_total(self) -> int:
        return sum(sum(f.values()) for f in self.by_tool.values())

    def merge(self, other: "Totals") -> None:
        for k, v in other.by_tool.items():
            for f, n in v.items():
                self.by_tool[k][f] += n
        for k, n in other.tool_calls.items():
            self.tool_calls[k] += n
        for k, v in other.by_skill.items():
            for f, n in v.items():
                self.by_skill[k][f] += n
        for k, v in other.by_model.items():
            for f, n in v.items():
                self.by_model[k][f] += n
        self.subagent_dispatches += other.subagent_dispatches
        for k, v in other.subagent_by_type.items():
            for f, n in v.items():
                self.subagent_by_type[k][f] += n
        for k, n in other.subagent_calls_by_type.items():
            self.subagent_calls_by_type[k] += n


def parse_transcript(path: Path, since: datetime, until: datetime, *, tool_bucket: str, totals: Totals):
    """Walk one transcript (top-level session OR one subagent's file),
    filing every in-range assistant turn's usage under `tool_bucket`
    (unless a skill was active, which takes priority), plus by model.

    Returns (touched, num_prompts, first_ts, last_ts, first_prompt) —
    the prompt-counting fields are meaningful only for a top-level
    session; a subagent transcript's own turns are not separate "tasks".
    """
    tool_by_id = {}
    seen_ids = set()
    parent_label = {}
    touched = False
    num_prompts = 0
    first_ts = last_ts = None
    first_prompt = ""

    for entry in iter_entries(path):
        etype = entry.get("type")
        ts = parse_ts(entry)

        if etype == "assistant":
            msg = entry.get("message", {})
            for block in msg.get("content") or []:
                if block.get("type") == "tool_use":
                    tool_by_id[block.get("id")] = (block.get("name"), block.get("input") or {})

            # One line per content block, each repeating the message's usage:
            # count a message id once, or every sum reads ~1.7x too high.
            usage = msg.get("usage")
            mid = msg.get("id")
            if mid and mid in seen_ids:
                usage = None
            elif mid:
                seen_ids.add(mid)
            if usage and ts and since <= ts <= until:
                touched = True
                bucket = tool_bucket
                parent = parent_label.get(entry.get("parentUuid"))
                if parent:
                    bucket = parent
                skill = entry.get("attributionSkill")
                model = msg.get("model") or "unknown"
                add_usage(totals.by_tool[bucket], usage)
                totals.tool_calls[bucket] += 1
                if skill:
                    add_usage(totals.by_skill[skill], usage)
                add_usage(totals.by_model[model], usage)
                first_ts = ts if first_ts is None else min(first_ts, ts)
                last_ts = ts if last_ts is None else max(last_ts, ts)

        elif etype == "user":
            uuid = entry.get("uuid")
            content = entry.get("message", {}).get("content")
            tool_result = (
                next((b for b in content if isinstance(b, dict) and b.get("type") == "tool_result"), None)
                if isinstance(content, list)
                else None
            )

            if tool_result is not None:
                name, inp = tool_by_id.get(tool_result.get("tool_use_id"), (None, {}))
                parent_label[uuid] = tool_label(name, inp) if name else None
            else:
                parent_label[uuid] = None
                if ts and since <= ts <= until:
                    num_prompts += 1
                    if not first_prompt:
                        first_prompt = extract_text(content)[:120]

    return touched, num_prompts, first_ts, last_ts, first_prompt


class SessionStats:
    def __init__(self, session_id: str):
        self.session_id = session_id
        self.totals = Totals()
        self.num_prompts = 0
        self.first_ts = self.last_ts = None
        self.first_prompt = ""

    def total_tokens(self) -> int:
        return self.totals.grand_total()


def analyze_session(session_file: Path, session_dir: Path, since: datetime, until: datetime):
    stats = SessionStats(session_file.stem)
    touched, num_prompts, first_ts, last_ts, first_prompt = parse_transcript(
        session_file, since, until, tool_bucket="user-turn", totals=stats.totals
    )
    stats.num_prompts, stats.first_ts, stats.last_ts, stats.first_prompt = num_prompts, first_ts, last_ts, first_prompt

    if session_dir.is_dir():
        for agent_path in sorted(session_dir.rglob("agent-*.jsonl")):
            meta_path = agent_path.with_suffix("").with_suffix(".meta.json")
            meta = {}
            if meta_path.is_file():
                try:
                    meta = json.loads(meta_path.read_text())
                except (json.JSONDecodeError, OSError):
                    pass
            agent_type = meta.get("agentType", "unknown")
            sub_bucket = f"subagent:{agent_type}"
            sub_touched, _, s_first, s_last, _ = parse_transcript(
                agent_path, since, until, tool_bucket=sub_bucket, totals=stats.totals
            )
            if sub_touched:
                touched = True
                stats.totals.subagent_dispatches += 1
                stats.totals.subagent_calls_by_type[agent_type] += 1
                agent_totals = defaultdict(int)
                agent_ids = set()
                for entry in iter_entries(agent_path):
                    if entry.get("type") == "assistant":
                        usage = entry.get("message", {}).get("usage")
                        mid = entry.get("message", {}).get("id")
                        if mid in agent_ids:
                            continue
                        agent_ids.add(mid)
                        ts = parse_ts(entry)
                        if usage and ts and since <= ts <= until:
                            add_usage(agent_totals, usage)
                for field, n in agent_totals.items():
                    stats.totals.subagent_by_type[agent_type][field] += n
                if s_first:
                    stats.first_ts = s_first if stats.first_ts is None else min(stats.first_ts, s_first)
                if s_last:
                    stats.last_ts = s_last if stats.last_ts is None else max(stats.last_ts, s_last)

    return stats if touched else None


def collect(project_dirs: list[Path], since: datetime, until: datetime):
    sessions = []
    for path in sorted(p for d in project_dirs for p in d.glob("*.jsonl")):
        session_dir = path.parent / path.stem
        stats = analyze_session(path, session_dir, since, until)
        if stats is not None:
            sessions.append(stats)
    return sessions


def render(sessions: list, top: int) -> str:
    if not sessions:
        return "No session activity in this date range.\n"

    run = Totals()
    total_prompts = 0
    for s in sessions:
        run.merge(s.totals)
        total_prompts += s.num_prompts

    grand_total = run.grand_total()
    subagent_total = sum(sum(f.values()) for f in run.subagent_by_type.values())

    lines = []
    lines.append(f"Sessions in range: {len(sessions)}")
    lines.append(f"Total tokens (input + cache_read + cache_creation + output): {grand_total:,}")
    lines.append(
        f"  of which spent inside dispatched subagents: {subagent_total:,} ({subagent_total / grand_total:.0%})"
    )
    lines.append(f"User prompts (top-level tasks) across all sessions: {total_prompts}")
    if total_prompts:
        lines.append(
            f"Tokens per task, subagent cost included (session-level average): {grand_total // total_prompts:,}"
        )
    lines.append("")

    lines.append(f"Token usage by tool / skill / subagent bucket (top {top}):")
    lines.append(
        f"  {'bucket':<34} {'calls':>7} {'total':>14} {'cache_r':>13} {'cache_w':>12} {'output':>11} {'avg/call':>10}"
    )
    ranked = sorted(run.by_tool.items(), key=lambda kv: sum(kv[1].values()), reverse=True)
    for bucket, fields in ranked[:top]:
        total = sum(fields.values())
        calls = run.tool_calls[bucket]
        avg = total // calls if calls else 0
        lines.append(
            f"  {bucket:<34} {calls:>7} {total:>14,} "
            f"{fields.get('cache_read_input_tokens', 0):>13,} {fields.get('cache_creation_input_tokens', 0):>12,} "
            f"{fields.get('output_tokens', 0):>11,} {avg:>10,}"
        )
    lines.append("")

    if run.by_skill:
        lines.append("Token usage by active skill (attributionSkill; any session, top-level or subagent):")
        ranked_skill = sorted(run.by_skill.items(), key=lambda kv: sum(kv[1].values()), reverse=True)
        for skill, fields in ranked_skill[:top]:
            lines.append(f"  {skill:<34} {sum(fields.values()):>14,}")
        lines.append("")

    if run.by_model:
        lines.append("Token usage by model:")
        ranked_model = sorted(run.by_model.items(), key=lambda kv: sum(kv[1].values()), reverse=True)
        for model, fields in ranked_model:
            lines.append(f"  {model:<34} {sum(fields.values()):>14,}")
        lines.append("")

    if run.subagent_by_type:
        lines.append("Subagents: dispatch count and REAL internal token cost, by agent type")
        lines.append("(from each agent's own persisted transcript, not the parent's proxy cost):")
        ranked_sub = sorted(run.subagent_by_type.items(), key=lambda kv: sum(kv[1].values()), reverse=True)
        for agent_type, fields in ranked_sub:
            total = sum(fields.values())
            n = run.subagent_calls_by_type[agent_type]
            avg = total // n if n else 0
            lines.append(f"  {agent_type:<34} {n:>4} dispatch(es)  {total:>14,} tok  {avg:>12,} tok/dispatch")
        lines.append(f"  {'TOTAL':<34} {run.subagent_dispatches:>4} dispatch(es)  {subagent_total:>14,} tok")
        lines.append("")

    lines.append(f"Most expensive sessions, subagent cost included (top {top}):")
    by_session = sorted(sessions, key=lambda s: s.total_tokens(), reverse=True)
    for s in by_session[:top]:
        span = ""
        if s.first_ts and s.last_ts:
            span = f"{s.first_ts.isoformat(timespec='minutes')} .. {s.last_ts.isoformat(timespec='minutes')}"
        sub_n = s.totals.subagent_dispatches
        per_task = s.total_tokens() // s.num_prompts if s.num_prompts else s.total_tokens()
        lines.append(
            f"  {s.session_id}  {s.total_tokens():>13,} tok  {s.num_prompts:>3} task(s)  "
            f"{sub_n:>3} subagent(s)  {per_task:>10,} tok/task  {span}"
        )
        if s.first_prompt:
            lines.append(f"      first prompt: {s.first_prompt}")

    return "\n".join(lines) + "\n"


def parse_date(s: str, end_of_day: bool = False) -> datetime:
    dt = datetime.strptime(s, "%Y-%m-%d").replace(tzinfo=timezone.utc)
    return dt + timedelta(days=1, microseconds=-1) if end_of_day else dt


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--since", help="YYYY-MM-DD, inclusive (default: 7 days ago)")
    ap.add_argument("--until", help="YYYY-MM-DD, inclusive (default: today)")
    ap.add_argument("--dir", type=Path, help="read only this transcript dir (default: every checkout of --repo)")
    ap.add_argument("--repo", type=Path, default=Path.cwd(), help="any checkout of the repo (default: the cwd)")
    ap.add_argument("--top", type=int, default=15)
    args = ap.parse_args(argv)

    now = datetime.now(timezone.utc)
    since = parse_date(args.since) if args.since else now - timedelta(days=7)
    until = parse_date(args.until, end_of_day=True) if args.until else now

    try:
        dirs = [args.dir] if args.dir else repo_dirs(args.repo)[2]
    except subprocess.CalledProcessError:
        print(f"{args.repo} is not inside a git checkout; pass --repo or --dir", file=sys.stderr)
        return 1
    if not dirs or not all(d.is_dir() for d in dirs):
        print(f"no transcript directory found for {args.dir or args.repo}", file=sys.stderr)
        return 1

    sessions = collect(dirs, since, until)
    print(f"analyze_transcripts: {len(dirs)} dir(s) — {since.date()} .. {until.date()}\n")
    print(render(sessions, args.top))
    return 0


if __name__ == "__main__":
    sys.exit(main())
