#!/usr/bin/env python3
"""Bash tool-call inventory for one Claude Code session.

Walks a session's top-level transcript plus every subagent transcript it
dispatched (recursively, including Workflow-spawned agents — see
`scripts/analyze_transcripts.py`'s docstring for where those live), pulls
out every `Bash` tool_use + its matching tool_result, and reports:

  1. a compact chronological history, one line per Bash call, grouped by
     the transcript it ran in (top-level session, then each subagent)
  2. a top-N summary grouped by "which command family" — `gh pr`,
     `git diff`, our own aos scripts, etc. — with total input (command
     text) and output (stdout/stderr) size

Sizes are approximated as `len(text) // 4` (the usual chars-per-token
rule of thumb), not exact tokenizer counts. Good enough to compare
command families against each other; not a substitute for the real
`usage` accounting in `analyze_transcripts.py`.

The whole point is to see whether a big session's token spend is going
into verbose tool OUTPUT that the model then has to read and parse —
so `output` sizes are what to stare at, and the summary is sorted by
`output` first.

Grouping is a single ordered rule list, `GROUPS` below — meant to be
edited freely for a different cut (e.g. splitting `gh api` by endpoint,
or pulling out a specific script).
"""

import argparse
import json
import re
import sys
from collections import defaultdict
from datetime import datetime
from pathlib import Path

from _lib import locate

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "pr-protocol" / "scripts"))
import aos_env  # noqa: E402


def _verify_cmd() -> str:
    """The repo's pre-merge verify (`AOS_VERIFY_CMD`): the file AOS_PR_SKILLS_ENV names, else this checkout's
    .aos-pr-skills.env. Empty when neither sets it."""
    return aos_env.config(Path(__file__).resolve().parent).get("AOS_VERIFY_CMD", "").strip()


VERIFY_CMD = _verify_cmd()

# Ordered (pattern, label) rules, first match wins. Patterns match against
# the command's first line, after leading whitespace. Add new rules near
# the top of their family so a more specific pattern is tried first.
GROUPS = [
    (r"^gh pr\b", "gh pr"),
    (r"^gh issue\b", "gh issue"),
    (r"^gh api\b", "gh api"),
    (r"^gh run\b", "gh run"),
    (r"^gh workflow\b", "gh workflow"),
    (r"^gh\b", "gh (other)"),
    (r"^git diff\b", "git diff"),
    (r"^git log\b", "git log"),
    (r"^git show\b", "git show"),
    (r"^git status\b", "git status"),
    (r"^git worktree\b", "git worktree"),
    (r"^git\b", "git (other)"),
    *([(re.escape(VERIFY_CMD) + r"(?![\w-])", VERIFY_CMD)] if VERIFY_CMD else []),
    (r"just test\b", "just test"),
    (r"^just\b", "just (other)"),
    (r"aos-status\b", "aos-status"),
    (r"pr-merge-land\.sh\b", "pr-merge-land.sh"),
    (r"\bpr-[a-z-]+/scripts/|\.(?:agents|claude)/(?:skills/)?scripts/", "aos script (other)"),
    (r"^uv run\b", "uv run"),
    (r"^ruff\b", "ruff"),
    (r"^pytest\b", "pytest"),
    (r"^python3?\b", "python"),
]
COMPILED_GROUPS = [(re.compile(p), label) for p, label in GROUPS]

# Wrapper prefixes that carry no information about WHAT ran — a worktree
# `cd`, a `W=<path>` / `S=<path>` scratch-var assignment, an env override —
# stripped in a loop before classifying so grouping lands on the actual
# subcommand instead of one bucket per worktree path or scratch dir.
# `(?:&&|;)?` is optional on purpose: a wrapper like `W=<path>\ncd $W\n...`
# separates its statements with plain newlines, not `&&`/`;`.
_STRIP_CD = re.compile(r"^cd\s+\S+\s*(?:&&|;)?\s*")
_STRIP_ASSIGN = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*=\S*[;\s]+)+(?:&&\s*)?")


def _strip_wrapper(text: str) -> str:
    prev = None
    while text != prev:
        prev = text
        text = _STRIP_CD.sub("", text)
        text = _STRIP_ASSIGN.sub("", text)
    return text


def classify(command: str) -> str:
    stripped = command.strip()
    if not stripped:
        return "(empty)"
    core = _strip_wrapper(stripped).strip() or stripped
    core_line = core.splitlines()[0]
    for pattern, label in COMPILED_GROUPS:
        if pattern.search(core_line):
            return label
    words = core_line.split()
    return " ".join(words[:2]) if words else "(empty)"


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


def result_text(content) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(b.get("text", "") for b in content if isinstance(b, dict) and b.get("type") == "text")
    return ""


def approx_tokens(text: str) -> int:
    return len(text) // 4


class BashCall:
    __slots__ = ("ts", "command", "description", "is_error", "input_tokens", "output_tokens", "group")

    def __init__(self, ts, command, description, is_error, input_tokens, output_tokens):
        self.ts = ts
        self.command = command
        self.description = description
        self.is_error = is_error
        self.input_tokens = input_tokens
        self.output_tokens = output_tokens
        self.group = classify(command)


def bash_calls_in(path: Path):
    """Every Bash tool_use in one transcript, paired with its result."""
    pending = {}  # tool_use_id -> BashCall (output not yet filled in)
    calls = []
    for entry in iter_entries(path):
        etype = entry.get("type")
        if etype == "assistant":
            for block in entry.get("message", {}).get("content") or []:
                if block.get("type") == "tool_use" and block.get("name") == "Bash":
                    inp = block.get("input") or {}
                    command = inp.get("command", "")
                    call = BashCall(
                        ts=parse_ts(entry),
                        command=command,
                        description=inp.get("description", ""),
                        is_error=False,
                        input_tokens=approx_tokens(command),
                        output_tokens=0,
                    )
                    pending[block.get("id")] = call
                    calls.append(call)
        elif etype == "user":
            content = entry.get("message", {}).get("content")
            if not isinstance(content, list):
                continue
            for block in content:
                if isinstance(block, dict) and block.get("type") == "tool_result":
                    call = pending.get(block.get("tool_use_id"))
                    if call is None:
                        continue
                    text = result_text(block.get("content"))
                    call.output_tokens = approx_tokens(text)
                    call.is_error = bool(block.get("is_error"))
    return calls


def collect_session(project_dir: Path, session_id: str):
    """[(source_label, [BashCall, ...]), ...] — top-level first, then each
    subagent transcript in the order it was dispatched."""
    top_path = project_dir / f"{session_id}.jsonl"
    if not top_path.is_file():
        raise SystemExit(f"no such session transcript: {top_path}")

    sources = [("top-level session", bash_calls_in(top_path))]

    session_dir = project_dir / session_id
    if session_dir.is_dir():
        agents = []
        for agent_path in session_dir.rglob("agent-*.jsonl"):
            meta_path = agent_path.with_suffix("").with_suffix(".meta.json")
            meta = {}
            if meta_path.is_file():
                try:
                    meta = json.loads(meta_path.read_text())
                except (json.JSONDecodeError, OSError):
                    pass
            calls = bash_calls_in(agent_path)
            first_ts = next((c.ts for c in calls if c.ts), None)
            agents.append((first_ts, agent_path.stem, meta, calls))
        agents.sort(key=lambda a: a[0] or datetime.min.replace(tzinfo=None))
        for _, agent_name, meta, calls in agents:
            label = f"subagent {agent_name} ({meta.get('agentType', '?')}: {meta.get('description', '?')})"
            sources.append((label, calls))

    return sources


def render_history(sources) -> str:
    lines = []
    for label, calls in sources:
        if not calls:
            continue
        lines.append(f"\n=== {label} — {len(calls)} bash call(s) ===")
        for c in calls:
            when = c.ts.strftime("%H:%M:%S") if c.ts else "??:??:??"
            err = " ERR" if c.is_error else "    "
            snippet = " ".join(c.command.split())[:90]
            lines.append(f"  {when}{err}  {c.group:<20} in={c.input_tokens:>6} out={c.output_tokens:>7}  {snippet}")
    return "\n".join(lines)


def render_summary(sources, top: int) -> str:
    by_group = defaultdict(lambda: {"calls": 0, "input": 0, "output": 0, "errors": 0, "max_output": 0, "max_cmd": ""})
    total_calls = total_input = total_output = 0

    for _, calls in sources:
        for c in calls:
            g = by_group[c.group]
            g["calls"] += 1
            g["input"] += c.input_tokens
            g["output"] += c.output_tokens
            g["errors"] += int(c.is_error)
            if c.output_tokens > g["max_output"]:
                g["max_output"] = c.output_tokens
                g["max_cmd"] = " ".join(c.command.split())[:90]
            total_calls += 1
            total_input += c.input_tokens
            total_output += c.output_tokens

    lines = []
    lines.append(f"Total Bash calls: {total_calls}")
    lines.append(f"Total input (command text) tokens (approx): {total_input:,}")
    lines.append(f"Total output (stdout/stderr) tokens (approx): {total_output:,}")
    if total_input + total_output:
        lines.append(f"Output share of Bash token volume: {total_output / (total_input + total_output):.0%}")
    lines.append("")
    lines.append(f"Top {top} command families by output tokens:")
    header = f"  {'group':<22} {'calls':>6} {'errs':>5} {'input':>10} {'output':>10} {'avg out':>8}"
    lines.append(header)
    ranked = sorted(by_group.items(), key=lambda kv: kv[1]["output"], reverse=True)
    for group, g in ranked[:top]:
        avg_out = g["output"] // g["calls"] if g["calls"] else 0
        lines.append(
            f"  {group:<22} {g['calls']:>6} {g['errors']:>5} {g['input']:>10,} {g['output']:>10,} {avg_out:>8,}"
        )
        lines.append(f"      biggest output ({g['max_output']:,} tok): {g['max_cmd']}")
    return "\n".join(lines)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("session", help="session id (the .jsonl filename stem)")
    ap.add_argument("--dir", type=Path, help="look for the session in this transcript dir first (default: every dir)")
    ap.add_argument("--top", type=int, default=15)
    ap.add_argument("--no-history", action="store_true", help="print only the summary")
    args = ap.parse_args(argv)

    project_dir, args.session = locate(args.session, args.dir)

    sources = collect_session(project_dir, args.session)

    print(f"analyze_bash_tools: {project_dir} / {args.session}")
    if not args.no_history:
        print(render_history(sources))
        print()
    print(render_summary(sources, args.top))
    return 0


if __name__ == "__main__":
    sys.exit(main())
