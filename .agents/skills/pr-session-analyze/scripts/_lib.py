"""Shared plumbing for the per-tool-family Bash call dumpers in this
directory (analyze_sed_calls.py, analyze_echo_calls.py,
analyze_aos_calls.py, ...).

Each of those scripts is deliberately standalone and small: they import
`collect_bash_calls` from here, filter it with their own predicate, and
print. Tweak a filter or the print format in its own file without
touching the others.
"""

import json
import os
import re
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

PROJECTS_DIR = Path(os.environ.get("CLAUDE_PROJECTS_DIR") or Path.home() / ".claude" / "projects")


def locate(session: str, project_dir: Path | None) -> tuple[Path, str]:
    """The project dir and full id of a session, from a full id or a prefix.

    `project_dir` (`--dir`) is tried first; then every project dir, since
    a fleet's sessions run in many checkouts (worktrees, T3 trees).
    """
    if project_dir and (project_dir / f"{session}.jsonl").is_file():
        return project_dir, session
    hits = sorted(PROJECTS_DIR.glob(f"*/{session}*.jsonl")) if PROJECTS_DIR.is_dir() else []
    if len(hits) == 1:
        return hits[0].parent, hits[0].stem
    if not hits:
        raise SystemExit(f"no session transcript named {session}* under {PROJECTS_DIR}")
    raise SystemExit(
        f"{session} names {len(hits)} sessions; give more of the id: " + ", ".join(h.stem for h in hits[:5])
    )


def iter_entries(path: Path):
    """(line_no, entry) for every parseable JSON line, 1-indexed."""
    with path.open(errors="replace") as f:
        for line_no, line in enumerate(f, start=1):
            line = line.strip()
            if not line:
                continue
            try:
                yield line_no, json.loads(line)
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


# Wrapper prefixes that carry no information about WHAT ran — a worktree
# `cd`, a `W=<path>` scratch-var assignment — stripped in a loop so a
# filter regex can match the real subcommand. See analyze_bash_tools.py
# for the fuller version this is copied from; kept here too so each
# dumper script has no import outside this one small file.
_STRIP_CD = re.compile(r"^cd\s+\S+\s*(?:&&|;)?\s*")
_STRIP_ASSIGN = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*=\S*[;\s]+)+(?:&&\s*)?")


def strip_wrapper(text: str) -> str:
    prev = None
    while text != prev:
        prev = text
        text = _STRIP_CD.sub("", text)
        text = _STRIP_ASSIGN.sub("", text)
    return text


def core_command(command: str) -> str:
    """The command with any `cd <dir> &&` / `VAR=x` wrapper peeled off,
    first line only — what a filter regex should match against."""
    stripped = command.strip()
    if not stripped:
        return ""
    core = strip_wrapper(stripped).strip() or stripped
    return core.splitlines()[0]


@dataclass
class BashCall:
    source: str  # "top-level session" or "subagent <id> (<type>: <description>)"
    tool_id: str
    call_line: int
    result_line: int | None
    call_ts: datetime | None
    result_ts: datetime | None
    command: str
    output: str
    is_error: bool
    input_tokens: int = field(init=False)
    output_tokens: int = field(init=False)

    def __post_init__(self):
        self.input_tokens = approx_tokens(self.command)
        self.output_tokens = approx_tokens(self.output)

    @property
    def response_seconds(self):
        if self.call_ts and self.result_ts:
            return (self.result_ts - self.call_ts).total_seconds()
        return None


def _bash_calls_in_file(path: Path, source: str):
    pending = {}  # tool_use_id -> BashCall (output/result fields filled below)
    calls = []
    for line_no, entry in iter_entries(path):
        etype = entry.get("type")
        if etype == "assistant":
            for block in entry.get("message", {}).get("content") or []:
                if block.get("type") == "tool_use" and block.get("name") == "Bash":
                    inp = block.get("input") or {}
                    call = BashCall(
                        source=source,
                        tool_id=block.get("id"),
                        call_line=line_no,
                        result_line=None,
                        call_ts=parse_ts(entry),
                        result_ts=None,
                        command=inp.get("command", ""),
                        output="",
                        is_error=False,
                    )
                    pending[call.tool_id] = call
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
                    call.output = result_text(block.get("content"))
                    call.output_tokens = approx_tokens(call.output)
                    call.is_error = bool(block.get("is_error"))
                    call.result_line = line_no
                    call.result_ts = parse_ts(entry)
    return calls


def collect_bash_calls(project_dir: Path, session_id: str) -> list[BashCall]:
    """Every Bash call in one session: its top-level transcript, then
    every subagent it dispatched (recursively — Workflow-spawned agents
    included), in dispatch order."""
    top_path = project_dir / f"{session_id}.jsonl"
    if not top_path.is_file():
        raise SystemExit(f"no such session transcript: {top_path}")

    calls = _bash_calls_in_file(top_path, "top-level session")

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
            agent_calls = _bash_calls_in_file(agent_path, agent_path.stem)
            first_ts = next((c.call_ts for c in agent_calls if c.call_ts), None)
            label = f"subagent {agent_path.stem} ({meta.get('agentType', '?')}: {meta.get('description', '?')})"
            for c in agent_calls:
                c.source = label
            agents.append((first_ts, agent_calls))
        agents.sort(key=lambda a: a[0] or datetime.min.replace(tzinfo=None))
        for _, agent_calls in agents:
            calls.extend(agent_calls)

    return calls


_RULE = "-" * 30  # fixed width so it never wraps, whatever the header says


def print_calls(calls: list[BashCall], *, output_lines: int = 6, file=None) -> None:
    """The shared dump format. `calls` should already be filtered and
    sorted by whoever calls this."""
    total_tokens = 0
    for c in calls:
        rt = f"{c.response_seconds:.1f}s" if c.response_seconds is not None else "?"
        print(_RULE, file=file)
        print(
            f"{c.tool_id}  line={c.call_line}  tok={c.input_tokens:,}->{c.output_tokens:,}"
            + f"  resp={rt}"
            + ("  ERROR" if c.is_error else "")
            + f"  [{c.source}]",
            file=file,
        )
        for cmd_line in c.command.splitlines() or [""]:
            print(f"> {cmd_line}", file=file)
        out_lines = c.output.splitlines()
        for out_line in out_lines[:output_lines]:
            print(f"  {out_line}", file=file)
        if len(out_lines) > output_lines:
            print(f"  ... ({len(out_lines) - output_lines} more line(s), {c.output_tokens:,} tok total)", file=file)
        print(file=file)
        total_tokens += c.input_tokens + c.output_tokens

    print(f"--- {len(calls)} call(s), {total_tokens:,} tok total (input + output, approx) ---", file=file)
